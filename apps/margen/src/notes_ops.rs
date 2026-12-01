//! Note operations for the shell: creating, renaming, trashing and opening notes, plus the vault
//! watcher.
//!
//! The rules live in `core-workspace`: unique names, link rewriting with its content checks, the
//! vault trash, daily notes and templates. This module connects them to the window. One worker
//! thread owns a [`Workspace`] per vault and runs every command as a job, so no listing, reading,
//! rewriting or indexing happens on the UI thread. The worker answers with a fresh index, tree and
//! the paths the tabs should follow; `poll` folds that in.
//!
//! The native watcher feeds the same queue. Events for paths this app just wrote are absorbed, so
//! the app never mistakes its own create or rename for an external edit. An external edit to an
//! unmodified open note reloads it; a note with local edits keeps its buffer and gets a notice
//! instead. Deleting a note from disk never clears a buffer.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_config::{NewNoteLocation, commands as ids};
use core_index::Index;
use core_vault::{LocalFs, Storage, TreeOptions, VaultPath, VaultTree};
use core_workspace::watch::{WatchOptions, Watcher};
use core_workspace::{Change, Timestamp, Workspace, WorkspaceError};
use rune::{Color, El, Shadow, TextEdit, Tx, Waker, col, el, row, text, text_input};

use crate::State;
use crate::commands::Command;
use crate::i18n::{self, Msg};
use crate::theme::{self, Theme};
use crate::vault::{self, TreeIndex};

/// What the operations worker sends back to the window.
pub enum NotesMessage {
    /// The workspace finished loading. `error` is why it could not.
    Ready { error: Option<String> },
    /// A failure outside a user command, such as the watcher refusing to start.
    Notice(String),
    /// A user command finished.
    Done(Box<OpResult>),
    /// The watcher reported edits, already folded into the workspace.
    External(Box<ExternalChanges>),
}

/// The index and explorer tree after a change, built on the worker thread.
pub struct VaultRefresh {
    pub index: Index,
    pub tree: VaultTree,
    pub tree_index: TreeIndex,
}

/// What a user command did, and what it could not do.
pub struct OpResult {
    pub kind: OpKind,
    /// Why the command failed as a whole. A rename that only skipped link rewrites succeeds and
    /// reports those in `report`.
    pub error: Option<String>,
    pub refresh: Option<VaultRefresh>,
    pub report: Option<RenameSummary>,
}

/// The command a result answers.
pub enum OpKind {
    Note { path: Option<String> },
    Folder { path: Option<String> },
    Rename { from: String, to: String },
    Delete { path: String },
    Daily { path: Option<String>, created: bool },
}

/// What a rename changed, as text the window can show.
#[derive(Default)]
pub struct RenameSummary {
    pub moved: usize,
    pub rewritten: Vec<String>,
    pub conflicts: Vec<String>,
    pub failed: Vec<String>,
}

/// External edits and the index they produced.
pub struct ExternalChanges {
    pub changes: Vec<Change>,
    pub refresh: VaultRefresh,
}

/// A command for the worker.
enum Op {
    CreateNote { folder: Option<String> },
    CreateFolder { parent: Option<String> },
    Rename { from: String, to: String },
    Delete { path: String },
    DailyNote { now: Timestamp },
}

/// Whether the tabs an operation touches are safely on disk.
enum Flush {
    Clean,
    Waiting,
    Refused(String),
}

enum Job {
    /// The worker starts watching the vault, before any command needs the workspace.
    Start,
    Op(Op),
    /// A debounced batch from the file watcher.
    Watch(Vec<Change>),
}

/// The prompt the notes module shows over the shell.
pub enum Dialog {
    /// A note or folder name in a text field.
    Rename { target: String, is_dir: bool },
    /// A destructive confirmation.
    Delete { target: String, is_dir: bool },
}

/// The explorer's context menu, placed where the pointer opened it.
pub struct Menu {
    pub path: String,
    pub is_dir: bool,
    pub x: f32,
    pub y: f32,
}

/// The notes module's state: the worker, its dialogs and the explorer menu.
#[derive(Default)]
pub struct Notes {
    jobs: Option<Sender<Job>>,
    results: Option<Receiver<NotesMessage>>,
    waker: Arc<Mutex<Option<Waker>>>,
    root: PathBuf,
    watching: bool,
    pub dialog: Option<Dialog>,
    pub menu: Option<Menu>,
    /// The rename prompt's field, kept outside [`Dialog`] so the field has one stable owner.
    pub(crate) rename_text: TextEdit,
    rename_error: Option<String>,
    /// A rename or delete waiting for the affected tabs to finish saving.
    queued: Option<Op>,
    /// Tabs whose autosave is paused while a rename or delete runs on the worker, so no save can
    /// write to the path that is being moved or trashed.
    held: Vec<u64>,
    /// Commands sent to the worker whose answer has not been applied yet.
    inflight: usize,
}

impl Notes {
    /// Hands the worker a way to ask for the next frame, so a finished command is painted
    /// without waiting for another input event.
    pub fn set_waker(&mut self, waker: Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// Whether autosave must leave tab `id` alone.
    pub(crate) fn holds(&self, id: u64) -> bool {
        self.held.contains(&id)
    }

    /// Starts the operations worker for `root`, replacing one that watched another vault.
    ///
    /// `watching` is false for headless runs and tests: the workspace still answers commands, but
    /// no watcher thread observes the folder.
    pub fn start(&mut self, root: PathBuf, watching: bool) -> Result<(), String> {
        if self.jobs.is_some() && self.root == root && self.watching == watching {
            return Ok(());
        }
        // Dropping the old sender ends the old worker once it finishes the job in hand.
        self.jobs = None;
        self.results = None;
        let (job_sender, job_receiver) = mpsc::channel();
        let (message_sender, message_receiver) = mpsc::channel();
        let mut ops = Ops {
            root: root.clone(),
            jobs: job_sender.clone(),
            out: message_sender,
            waker: Arc::clone(&self.waker),
            watching,
            workspace: None,
            watcher: None,
            own: HashMap::new(),
        };
        rune::task::serve("margen-notes", job_receiver, move |job| {
            ops.handle(job);
            ControlFlow::Continue(())
        })
        .map_err(|error| format!("{}: {error}", i18n::t(Msg::NotesWorkerFailed)))?;
        // The watcher covers the vault from launch, not only from the first command. Its
        // recursive snapshot is why this is the worker's job and not the window's.
        let _ = job_sender.send(Job::Start);
        self.jobs = Some(job_sender);
        self.results = Some(message_receiver);
        self.root = root;
        self.watching = watching;
        Ok(())
    }

    fn send(&mut self, op: Op) -> bool {
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(Job::Op(op)).is_ok());
        if sent {
            self.inflight += 1;
        }
        sent
    }

    /// Sends a watcher batch as if the file watcher had reported it. For headless tests, which
    /// cannot rely on filesystem event timing.
    #[cfg(test)]
    pub(crate) fn feed(&self, changes: Vec<Change>) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(Job::Watch(changes)).is_ok())
    }

    fn take(&mut self) -> Vec<NotesMessage> {
        let Some(results) = &self.results else {
            return Vec::new();
        };
        let mut messages = Vec::new();
        while let Ok(message) = results.try_recv() {
            messages.push(message);
        }
        messages
    }

    /// Waits for one message, for tests and headless scripts.
    #[cfg(test)]
    pub(crate) fn receive(&self, timeout: Duration) -> Option<NotesMessage> {
        self.results.as_ref()?.recv_timeout(timeout).ok()
    }
}

/// The commands the palette lists and the hotkeys dispatch to.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(ids::NEW_NOTE, "Create new note", |state, tx| {
            state.new_note(tx);
        }),
        Command::new(ids::NEW_FOLDER, "Create new folder", |state, tx| {
            state.new_folder(tx);
        }),
        Command::new(ids::RENAME, "Rename file", |state, tx| {
            state.begin_rename(tx);
        }),
        Command::new(ids::DELETE, "Delete file", |state, tx| {
            state.begin_delete(tx);
        }),
        Command::new(
            ids::OPEN_DAILY_NOTE,
            "Open today's daily note",
            |state, tx| {
                state.open_daily_note(tx);
            },
        ),
    ]
}

/// The worker: one vault, one workspace and the watcher that feeds it.
struct Ops {
    root: PathBuf,
    /// A clone of the job sender, so watcher batches land in the same queue as commands.
    jobs: Sender<Job>,
    out: Sender<NotesMessage>,
    waker: Arc<Mutex<Option<Waker>>>,
    watching: bool,
    workspace: Option<Workspace<LocalFs>>,
    /// Kept only to keep the watcher's thread alive; dropping it stops the watcher.
    watcher: Option<Watcher>,
    /// Paths this app wrote, with how many pending watcher events they still explain.
    own: HashMap<VaultPath, u32>,
}

impl Ops {
    fn handle(&mut self, job: Job) {
        match job {
            Job::Start => self.watch_vault(),
            Job::Op(op) => self.run(op),
            Job::Watch(changes) => self.watch(changes),
        }
    }

    /// Loads the workspace and starts the watcher, once.
    fn ensure(&mut self) -> Result<&mut Workspace<LocalFs>, WorkspaceError> {
        if self.workspace.is_none() {
            let storage = LocalFs::open(&self.root)
                .map_err(|error| WorkspaceError::Vault(core_vault::VaultError::Io(error)))?;
            let workspace = vault::block_on(Workspace::load(storage))?;
            self.workspace = Some(workspace);
            self.watch_vault();
            self.send(NotesMessage::Ready { error: None });
        }
        Ok(self.workspace.as_mut().expect("the workspace is loaded"))
    }

    /// Starts the watcher once. A vault whose folder is gone reports it as a notice.
    fn watch_vault(&mut self) {
        if !self.watching || self.watcher.is_some() {
            return;
        }
        let started = Watcher::spawn(&self.root, WatchOptions::default());
        let (watcher, batches) = match started {
            Ok(started) => started,
            Err(error) => {
                self.send(NotesMessage::Notice(format!(
                    "{}: {error}",
                    i18n::t(Msg::WatcherNotStarted)
                )));
                return;
            }
        };
        self.watcher = Some(watcher);
        let jobs = self.jobs.clone();
        let served = rune::task::serve("margen-watch", batches, move |batch| {
            if jobs.send(Job::Watch(batch)).is_ok() {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        if let Err(error) = served {
            self.send(NotesMessage::Notice(format!(
                "{}: {error}",
                i18n::t(Msg::WatcherStopped)
            )));
        }
    }

    fn run(&mut self, op: Op) {
        match op {
            Op::CreateNote { folder } => self.create_note(folder),
            Op::CreateFolder { parent } => self.create_folder(parent),
            Op::Rename { from, to } => self.rename(from, to),
            Op::Delete { path } => self.delete(path),
            Op::DailyNote { now } => self.daily_note(now),
        }
    }

    fn create_note(&mut self, folder: Option<String>) {
        let folder = match folder.as_deref().map(VaultPath::new).transpose() {
            Ok(folder) => folder,
            Err(error) => {
                self.finish(OpKind::Note { path: None }, Some(error.to_string()));
                return;
            }
        };
        let outcome = self
            .ensure()
            .and_then(|workspace| vault::block_on(workspace.create_note(folder.as_ref())));
        match outcome {
            Ok(path) => {
                self.record_own(&path);
                self.finish(
                    OpKind::Note {
                        path: Some(path.as_str().to_owned()),
                    },
                    None,
                );
            }
            Err(error) => self.finish(OpKind::Note { path: None }, Some(error.to_string())),
        }
    }

    fn create_folder(&mut self, parent: Option<String>) {
        let parent = match parent.as_deref().map(VaultPath::new).transpose() {
            Ok(parent) => parent,
            Err(error) => {
                self.finish(OpKind::Folder { path: None }, Some(error.to_string()));
                return;
            }
        };
        let outcome = self
            .ensure()
            .and_then(|workspace| vault::block_on(workspace.create_folder(parent.as_ref())));
        match outcome {
            Ok(path) => {
                self.record_own(&path);
                self.finish(
                    OpKind::Folder {
                        path: Some(path.as_str().to_owned()),
                    },
                    None,
                );
            }
            Err(error) => self.finish(OpKind::Folder { path: None }, Some(error.to_string())),
        }
    }

    fn rename(&mut self, from: String, to: String) {
        let kind = || OpKind::Rename {
            from: from.clone(),
            to: to.clone(),
        };
        let paths = VaultPath::new(&from).and_then(|source| Ok((source, VaultPath::new(&to)?)));
        let (source, destination) = match paths {
            Ok(paths) => paths,
            Err(error) => {
                self.finish(kind(), Some(error.to_string()));
                return;
            }
        };
        let outcome = self.ensure().and_then(|workspace| {
            let report = vault::block_on(workspace.rename(&source, &destination))?;
            let mut summary = summarize(&report);
            if !report.retry.is_empty() {
                // One retry of the link rewrites the storage refused; a second failure is
                // reported rather than retried again.
                let retried = vault::block_on(workspace.apply_rewrites(report.retry));
                summary.rewritten.extend(
                    retried
                        .rewritten
                        .iter()
                        .map(|path| path.as_str().to_owned()),
                );
                summary.conflicts.extend(
                    retried
                        .conflicts
                        .iter()
                        .map(|path| path.as_str().to_owned()),
                );
                summary.failed.extend(
                    retried
                        .failed
                        .iter()
                        .map(|(path, _)| path.as_str().to_owned()),
                );
                let settled: Vec<String> = summary
                    .rewritten
                    .iter()
                    .filter(|path| {
                        !summary.conflicts.contains(*path) && !summary.failed.contains(*path)
                    })
                    .cloned()
                    .collect();
                summary.rewritten = settled;
            }
            Ok((report.moved, summary))
        });
        match outcome {
            Ok((moved, summary)) => {
                for (old, new) in &moved {
                    self.record_own(old);
                    self.record_own(new);
                }
                self.finish_with(kind(), None, Some(summary));
            }
            Err(error) => self.finish(kind(), Some(error.to_string())),
        }
    }

    fn delete(&mut self, path: String) {
        let kind = OpKind::Delete { path: path.clone() };
        let Ok(target) = VaultPath::new(&path) else {
            self.finish(kind, Some(format!("`{path}` is not a vault path")));
            return;
        };
        let outcome = self
            .ensure()
            .and_then(|workspace| vault::block_on(workspace.delete(&target)));
        match outcome {
            Ok(()) => {
                self.record_own(&target);
                self.finish(kind, None);
            }
            Err(error) => self.finish(kind, Some(error.to_string())),
        }
    }

    fn daily_note(&mut self, now: Timestamp) {
        let outcome = self
            .ensure()
            .and_then(|workspace| vault::block_on(workspace.daily_note(now)));
        match outcome {
            Ok(daily) => {
                if daily.created {
                    self.record_own(&daily.path);
                }
                self.finish(
                    OpKind::Daily {
                        path: Some(daily.path.as_str().to_owned()),
                        created: daily.created,
                    },
                    None,
                );
            }
            Err(error) => self.finish(
                OpKind::Daily {
                    path: None,
                    created: false,
                },
                Some(error.to_string()),
            ),
        }
    }

    /// Folds a watcher batch into the workspace and reports the edits that came from outside.
    fn watch(&mut self, changes: Vec<Change>) {
        let changes = self.absorb(changes);
        if changes.is_empty() {
            return;
        }
        if let Err(error) = self.ensure() {
            self.send(NotesMessage::Notice(format!(
                "{}: {error}",
                i18n::t(Msg::VaultNotReread)
            )));
            return;
        }
        let applied = {
            let workspace = self.workspace.as_mut().expect("the workspace is loaded");
            vault::block_on(workspace.apply(&changes))
        };
        if let Err(error) = applied {
            self.send(NotesMessage::Notice(format!(
                "{}: {error}",
                i18n::t(Msg::VaultNotReread)
            )));
            return;
        }
        if let Some(refresh) = self.refresh() {
            self.send(NotesMessage::External(Box::new(ExternalChanges {
                changes,
                refresh,
            })));
        }
    }

    /// Drops the changes this app itself caused, so its own writes never look external.
    fn absorb(&mut self, changes: Vec<Change>) -> Vec<Change> {
        let mut kept = Vec::new();
        for change in changes {
            let own = match &change {
                Change::Created(path) | Change::Modified(path) | Change::Deleted(path) => {
                    self.take_own(path)
                }
                Change::Renamed { from, to } => {
                    // Both ends are counted even when only one matches: a move the app made
                    // reports both paths, and leaving a count behind would swallow a later,
                    // genuinely external event for that path.
                    let from_own = self.take_own(from);
                    let to_own = self.take_own(to);
                    from_own || to_own
                }
                // A rescan means events were lost; it is never the app's own echo.
                Change::Rescan => false,
            };
            if !own {
                kept.push(change);
            }
        }
        kept
    }

    fn take_own(&mut self, path: &VaultPath) -> bool {
        let Some(count) = self.own.get_mut(path) else {
            return false;
        };
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.own.remove(path);
        }
        true
    }

    fn record_own(&mut self, path: &VaultPath) {
        *self.own.entry(path.clone()).or_insert(0) += 1;
    }

    fn finish(&mut self, kind: OpKind, error: Option<String>) {
        self.finish_with(kind, error, None);
    }

    fn finish_with(&mut self, kind: OpKind, error: Option<String>, report: Option<RenameSummary>) {
        let refresh = error.is_none().then(|| self.refresh()).flatten();
        self.send(NotesMessage::Done(Box::new(OpResult {
            kind,
            error,
            refresh,
            report,
        })));
    }

    /// The index and tree as they stand after the change. Both are built here, on the worker
    /// thread: the window only swaps them in.
    fn refresh(&self) -> Option<VaultRefresh> {
        let workspace = self.workspace.as_ref()?;
        let entries = vault::block_on(workspace.storage().list()).ok()?;
        let tree = VaultTree::build_with(
            &entries,
            TreeOptions {
                include_attachments: true,
            },
        );
        let tree_index = vault::build_tree_index(&tree);
        Some(VaultRefresh {
            index: workspace.index().clone(),
            tree,
            tree_index,
        })
    }

    fn send(&self, message: NotesMessage) {
        let _ = self.out.send(message);
        let waker = self.waker.lock().unwrap().clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}

fn summarize(report: &core_workspace::RenameReport) -> RenameSummary {
    RenameSummary {
        moved: report.moved.len(),
        rewritten: report
            .rewritten
            .iter()
            .map(|path| path.as_str().to_owned())
            .collect(),
        conflicts: report
            .conflicts
            .iter()
            .map(|path| path.as_str().to_owned())
            .collect(),
        failed: report
            .failed
            .iter()
            .map(|(path, _)| path.as_str().to_owned())
            .collect(),
    }
}

impl State {
    /// Starts the operations worker now that the vault root is known. Called from `apply_vault`.
    pub(crate) fn start_notes(&mut self) {
        if self.root.as_os_str().is_empty() {
            return;
        }
        if let Err(error) = self.notes.start(self.root.clone(), !self.sync) {
            self.notice = Some(error);
        }
    }

    /// Applies what the worker reported. Returns whether anything changed on screen.
    pub fn poll_notes(&mut self, tx: &mut Tx) -> bool {
        let messages = self.notes.take();
        let queued = self.notes.queued.is_some();
        if queued {
            self.release_queued(tx);
        }
        if messages.is_empty() {
            return queued;
        }
        for message in messages {
            self.apply_notes_message(message, tx);
        }
        true
    }

    fn apply_notes_message(&mut self, message: NotesMessage, tx: &mut Tx) {
        match message {
            NotesMessage::Ready { error } => {
                if let Some(error) = error {
                    self.notice = Some(error);
                }
            }
            NotesMessage::Notice(notice) => self.notice = Some(notice),
            NotesMessage::Done(result) => {
                self.notes.inflight = self.notes.inflight.saturating_sub(1);
                self.apply_op(*result, tx);
            }
            NotesMessage::External(external) => {
                self.adopt_refresh(external.refresh);
                self.drop_pending_index_edits(|path| {
                    external
                        .changes
                        .iter()
                        .any(|change| change_touches(change, path.as_str()))
                });
                self.apply_external(&external.changes);
            }
        }
    }

    fn adopt_refresh(&mut self, refresh: VaultRefresh) {
        self.install_index(refresh.index);
        self.tree = refresh.tree;
        self.tree_index = refresh.tree_index;
        self.revision += 1;
        if self.palette.is_open() {
            self.refresh_palette();
        }
    }

    fn apply_op(&mut self, result: OpResult, tx: &mut Tx) {
        let OpResult {
            kind,
            error,
            refresh,
            report,
        } = result;
        if matches!(kind, OpKind::Rename { .. } | OpKind::Delete { .. }) {
            self.notes.held.clear();
        }
        if let Some(refresh) = refresh {
            self.adopt_refresh(refresh);
            match &kind {
                OpKind::Rename { from, to } => {
                    self.drop_pending_index_edits(|path| {
                        let text = path.as_str();
                        is_within(text, from)
                            || is_within(text, to)
                            || report
                                .as_ref()
                                .is_some_and(|summary| summary.rewritten.iter().any(|p| p == text))
                    });
                }
                OpKind::Delete { path } => {
                    self.drop_pending_index_edits(|edit_path| is_within(edit_path.as_str(), path));
                }
                OpKind::Note { .. } | OpKind::Folder { .. } | OpKind::Daily { .. } => {}
            }
        }
        if let Some(error) = error {
            match &kind {
                OpKind::Rename { from, to } if !from.is_empty() && !to.is_empty() => {
                    self.reopen_rename(from, to, error);
                }
                _ => self.notice = Some(error),
            }
            return;
        }
        match kind {
            OpKind::Note { path: Some(path) } => {
                self.expand_ancestors(&path);
                self.open_path(&path, false, tx);
            }
            OpKind::Folder { path: Some(path) } => {
                self.expand_ancestors(&path);
                self.expanded.insert(path.clone());
                tx.focus(format!("tree:{path}"), true);
            }
            OpKind::Rename { from, to } => {
                // Tabs follow the moved note, and an open note whose links were rewritten is
                // reloaded like an external edit would reload it.
                let mut changes = Vec::new();
                if let (Ok(from), Ok(to)) = (VaultPath::new(&from), VaultPath::new(&to)) {
                    changes.push(Change::Renamed { from, to });
                }
                if let Some(report) = &report {
                    changes.extend(
                        report
                            .rewritten
                            .iter()
                            .filter_map(|path| VaultPath::new(path).ok())
                            .map(Change::Modified),
                    );
                }
                self.apply_external(&changes);
                if let Some(report) = report {
                    self.notice = Some(rename_notice(&to, &report));
                }
            }
            OpKind::Delete { path } => {
                self.close_tabs_under(&path, tx);
                self.recent.retain(|seen| !is_within(seen, &path));
                self.expanded.retain(|folder| !is_within(folder, &path));
                self.notice = Some(i18n::fill(Msg::MovedToTrash, &path));
            }
            OpKind::Daily {
                path: Some(path),
                created,
            } => {
                self.expand_ancestors(&path);
                self.open_path(&path, false, tx);
                if created {
                    self.notice = Some(i18n::fill(Msg::CreatedNote, &path));
                }
            }
            OpKind::Note { path: None }
            | OpKind::Folder { path: None }
            | OpKind::Daily { path: None, .. } => {}
        }
    }

    /// Folds external edits into the open tabs: an unmodified note reloads, a note with local
    /// edits keeps its buffer.
    fn apply_external(&mut self, changes: &[Change]) {
        for change in changes {
            if let Change::Renamed { from, to } = change {
                self.remap_open_paths(from, to);
            }
        }
        let rescan = changes
            .iter()
            .any(|change| matches!(change, Change::Rescan));
        let affected = self.tabs_touched(changes, rescan);
        for (pane, tab) in affected {
            self.sync_tab_with_disk(pane, tab);
        }
    }

    /// The open tabs a batch may have changed, as `(pane, tab)` pairs.
    fn tabs_touched(&self, changes: &[Change], rescan: bool) -> Vec<(usize, usize)> {
        let mut touched = Vec::new();
        for (pane_index, pane) in self.panes.iter().enumerate() {
            for (tab_index, tab) in pane.tabs.iter().enumerate() {
                let Some(note) = &tab.note else {
                    continue;
                };
                let hit = rescan
                    || changes
                        .iter()
                        .any(|change| change_touches(change, &note.path));
                if hit {
                    touched.push((pane_index, tab_index));
                }
            }
        }
        touched
    }

    /// Reloads one tab from the index, or reports why it kept its buffer. The editor owns
    /// "this tab has local edits": a tab reloads only while it is clean with no save in flight.
    fn sync_tab_with_disk(&mut self, pane: usize, tab: usize) -> bool {
        let Some(open) = self.panes.get(pane).and_then(|pane| pane.tabs.get(tab)) else {
            return false;
        };
        let Some(note) = &open.note else {
            return false;
        };
        let path = note.path.clone();
        // The bytes this tab last read or wrote. `note.source` can lag behind after saves.
        let baseline = if open.editor.path == path {
            open.editor.saved.clone()
        } else {
            note.source.clone()
        };
        let clean = !open.editor.dirty && !open.editor.conflict && open.editor.in_flight == 0;
        let Ok(vault_path) = VaultPath::new(&path) else {
            return false;
        };
        let indexed = self
            .index
            .note(&vault_path)
            .map(|note| note.source().to_owned());
        match indexed {
            Some(indexed) if indexed == baseline => false,
            Some(indexed) => {
                if clean {
                    self.reload_tab(pane, tab, &indexed);
                } else {
                    self.notice = Some(i18n::fill(Msg::ChangedOnDiskKept, &path));
                }
                true
            }
            None => {
                // Gone from disk: the buffer stays, and its next save reports a conflict instead
                // of recreating the note.
                self.notice = Some(i18n::fill(Msg::DeletedOnDiskKept, &path));
                true
            }
        }
    }

    /// Replaces a clean tab's note and editor with `source`, keeping history and scroll.
    fn reload_tab(&mut self, pane: usize, tab: usize, source: &str) {
        let document = core_markdown::parse(source);
        let Some(tab) = self
            .panes
            .get_mut(pane)
            .and_then(|pane| pane.tabs.get_mut(tab))
        else {
            return;
        };
        let Some(note) = tab.note.as_mut() else {
            return;
        };
        note.source = source.to_owned();
        note.document = document;
        tab.editor.load(note);
    }

    /// Moves open tab paths, history entries and expanded folders with an external rename.
    fn remap_open_paths(&mut self, from: &VaultPath, to: &VaultPath) {
        for pane in &mut self.panes {
            for tab in &mut pane.tabs {
                if let Some(note) = tab.note.as_mut()
                    && let Some(path) = rebase(&note.path, from, to)
                {
                    note.path = path;
                }
                // The editor keeps its buffer and its expected bytes; only its identity moves.
                if let Some(path) = rebase(&tab.editor.path, from, to) {
                    tab.editor.path = path;
                }
                for entry in &mut tab.history {
                    if let Some(path) = rebase(&entry.path, from, to) {
                        entry.path = path;
                    }
                }
            }
        }
        for path in &mut self.recent {
            if let Some(moved) = rebase(path, from, to) {
                *path = moved;
            }
        }
        let expanded: Vec<String> = self
            .expanded
            .iter()
            .filter_map(|folder| rebase(folder, from, to))
            .collect();
        if !expanded.is_empty() {
            self.expanded
                .retain(|folder| rebase(folder, from, to).is_none());
            self.expanded.extend(expanded);
        }
    }

    /// Closes every tab showing `path` or a note below it.
    fn close_tabs_under(&mut self, path: &str, tx: &mut Tx) {
        let ids: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .filter(|tab| {
                tab.note
                    .as_ref()
                    .is_some_and(|note| is_within(&note.path, path))
            })
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            if let Some((pane, tab)) = self.find_tab(id) {
                self.close_tab(pane, tab, tx);
            }
        }
    }

    fn find_tab(&self, id: u64) -> Option<(usize, usize)> {
        self.panes.iter().enumerate().find_map(|(pane, state)| {
            state
                .tabs
                .iter()
                .position(|tab| tab.id == id)
                .map(|tab| (pane, tab))
        })
    }

    /// Creates a note where the configured new-note location says.
    pub fn new_note(&mut self, tx: &mut Tx) {
        let folder = self.new_note_folder();
        self.request(Op::CreateNote { folder }, tx);
    }

    /// Creates a folder in the focused explorer folder, else beside the open note.
    pub fn new_folder(&mut self, tx: &mut Tx) {
        let parent = self.explorer_folder(tx);
        self.request(Op::CreateFolder { parent }, tx);
    }

    /// The folder new notes go to: the vault root, the active note's folder or the configured
    /// folder, per the vault settings.
    fn new_note_folder(&self) -> Option<String> {
        let files = &self.settings.config.files;
        match files.new_note_location {
            NewNoteLocation::Root => None,
            NewNoteLocation::Current => self.active_path().and_then(parent_of),
            NewNoteLocation::Folder => {
                let folder = files.new_note_folder.trim();
                (!folder.is_empty()).then(|| folder.to_owned())
            }
        }
    }

    /// The folder a new child belongs in: the focused explorer folder, else the open note's.
    fn explorer_folder(&self, tx: &Tx) -> Option<String> {
        if let Some(path) = tx.focused().and_then(|key| key.strip_prefix("tree:")) {
            if self.is_folder(path) {
                return Some(path.to_owned());
            }
            return parent_of(path);
        }
        self.active_path().and_then(parent_of)
    }

    fn request(&mut self, op: Op, tx: &mut Tx) {
        let target = match &op {
            Op::Rename { from, .. } => Some(from.clone()),
            Op::Delete { path } => Some(path.clone()),
            _ => None,
        };
        let Some(target) = target else {
            self.dispatch(op);
            return;
        };
        // Rename and delete act on bytes on disk, so the editor's buffer goes first. A pending
        // request replaces an older one; the user asked for the newest.
        match self.flush_tabs_under(&target, tx) {
            Flush::Refused(path) => {
                self.notes.queued = None;
                self.notice = Some(i18n::fill(Msg::UnsavedChangesKept, &path));
            }
            Flush::Waiting => self.notes.queued = Some(op),
            Flush::Clean => {
                self.notes.queued = None;
                self.dispatch(op);
            }
        }
    }

    fn dispatch(&mut self, op: Op) {
        let target = match &op {
            Op::Rename { from, .. } => Some(from.clone()),
            Op::Delete { path } => Some(path.clone()),
            _ => None,
        };
        let held: Vec<u64> = target.map_or_else(Vec::new, |target| self.tabs_under(&target));
        if self.notes.send(op) {
            self.notes.held = held;
        } else {
            self.notice = Some(i18n::t(Msg::VaultStillLoading).to_owned());
        }
    }

    /// Ids of the tabs showing `target` or a note below it.
    fn tabs_under(&self, target: &str) -> Vec<u64> {
        self.panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .filter(|tab| {
                tab.note
                    .as_ref()
                    .is_some_and(|note| is_within(&note.path, target))
            })
            .map(|tab| tab.id)
            .collect()
    }

    /// Starts saving every dirty tab under `target` and says whether the operation may go now.
    fn flush_tabs_under(&mut self, target: &str, tx: &mut Tx) -> Flush {
        let now = tx.clock();
        let mut waiting = false;
        for id in self.tabs_under(target) {
            let Some(tab) = self.tab_with_id(id) else {
                continue;
            };
            if tab.editor.conflict {
                return Flush::Refused(tab.editor.path.clone());
            }
            if tab.editor.dirty {
                let _ = self.save_tab(id, now);
            }
            let Some(tab) = self.tab_with_id(id) else {
                continue;
            };
            if tab.editor.conflict {
                return Flush::Refused(tab.editor.path.clone());
            }
            waiting |= tab.editor.dirty || tab.editor.in_flight != 0;
        }
        if waiting {
            Flush::Waiting
        } else {
            Flush::Clean
        }
    }

    /// Sends the queued rename or delete once its tabs are saved, or drops it when a save hit a
    /// conflict. Called from every poll.
    fn release_queued(&mut self, tx: &mut Tx) {
        let target = match &self.notes.queued {
            Some(Op::Rename { from, .. }) => from.clone(),
            Some(Op::Delete { path }) => path.clone(),
            _ => return,
        };
        match self.flush_tabs_under(&target, tx) {
            Flush::Waiting => {}
            Flush::Refused(path) => {
                self.notes.queued = None;
                self.notice = Some(i18n::fill(Msg::UnsavedChangesKept, &path));
            }
            Flush::Clean => {
                if let Some(op) = self.notes.queued.take() {
                    self.dispatch(op);
                }
            }
        }
    }

    /// Opens the rename prompt for the focused explorer row, else the open note.
    pub fn begin_rename(&mut self, tx: &mut Tx) {
        let Some(target) = self.operation_target(tx) else {
            self.notice = Some(i18n::t(Msg::SelectToRename).to_owned());
            return;
        };
        let Ok(path) = VaultPath::new(&target) else {
            return;
        };
        let is_dir = self.is_folder(&target);
        let name = prompt_name(&path, is_dir);
        self.notes.rename_text = TextEdit::new(name.clone());
        self.notes.rename_text.set_selection(0, name.len());
        self.notes.rename_error = None;
        self.notes.dialog = Some(Dialog::Rename { target, is_dir });
    }

    /// Opens the delete confirmation for the focused explorer row, else the open note.
    pub fn begin_delete(&mut self, tx: &mut Tx) {
        let Some(target) = self.operation_target(tx) else {
            self.notice = Some(i18n::t(Msg::SelectToDelete).to_owned());
            return;
        };
        let is_dir = self.is_folder(&target);
        self.notes.dialog = Some(Dialog::Delete { target, is_dir });
        tx.focus_when_shown("notes-dialog:cancel", true);
    }

    fn operation_target(&self, tx: &Tx) -> Option<String> {
        if let Some(path) = tx.focused().and_then(|key| key.strip_prefix("tree:")) {
            return Some(path.to_owned());
        }
        self.active_path().map(str::to_owned)
    }

    fn is_folder(&self, path: &str) -> bool {
        self.tree_index.node(path).is_some_and(|meta| meta.is_dir)
    }

    /// Applies the rename prompt's field.
    pub fn submit_rename(&mut self, tx: &mut Tx) {
        let Some(Dialog::Rename { target, is_dir }) = &self.notes.dialog else {
            return;
        };
        let target = target.clone();
        let is_dir = *is_dir;
        let name = self.notes.rename_text.text.trim().to_owned();
        if name.is_empty() {
            self.notes.rename_error = Some(i18n::t(Msg::NameEmpty).to_owned());
            return;
        }
        let to = match renamed_path(&target, &name, is_dir) {
            Ok(to) => to,
            Err(error) => {
                self.notes.rename_error = Some(error);
                return;
            }
        };
        self.notes.dialog = None;
        self.notes.rename_error = None;
        if to == target {
            return;
        }
        self.request(Op::Rename { from: target, to }, tx);
    }

    /// Confirms the pending delete, moving the entry to the vault's trash.
    pub fn confirm_delete(&mut self, tx: &mut Tx) {
        let Some(Dialog::Delete { target, .. }) = &self.notes.dialog else {
            return;
        };
        let target = target.clone();
        self.notes.dialog = None;
        self.request(Op::Delete { path: target }, tx);
    }

    pub fn cancel_dialog(&mut self, _tx: &mut Tx) {
        self.notes.dialog = None;
        self.notes.rename_error = None;
    }

    /// Puts a failed rename back in front of the user, with the reason.
    fn reopen_rename(&mut self, from: &str, to: &str, error: String) {
        let Ok(path) = VaultPath::new(to) else {
            self.notice = Some(error);
            return;
        };
        let is_dir = self.is_folder(from);
        let name = prompt_name(&path, is_dir);
        self.notes.rename_text = TextEdit::new(name.clone());
        self.notes.rename_text.set_selection(0, name.len());
        self.notes.rename_error = Some(error);
        self.notes.dialog = Some(Dialog::Rename {
            target: from.to_owned(),
            is_dir,
        });
    }

    /// Opens today's note, creating it from the configured template.
    pub fn open_daily_note(&mut self, tx: &mut Tx) {
        self.request(
            Op::DailyNote {
                now: now_timestamp(),
            },
            tx,
        );
    }

    /// Opens the explorer's context menu where the pointer asked for it.
    pub fn open_note_menu(
        &mut self,
        path: String,
        is_dir: bool,
        press: rune::PointerPress,
        tx: &mut Tx,
    ) {
        self.notes.menu = Some(Menu {
            path,
            is_dir,
            x: press.x,
            y: press.y,
        });
        tx.focus_when_shown("notes-menu:new-note", true);
    }

    pub(crate) fn close_note_menu(&mut self) -> bool {
        self.notes.menu.take().is_some()
    }
}

#[cfg(test)]
impl State {
    /// Sends a watcher batch and applies its result, as the file watcher would.
    pub(crate) fn notes_external(&mut self, changes: Vec<Change>, tx: &mut Tx) {
        assert!(self.notes.feed(changes), "the notes worker runs");
        let before = self.revision;
        self.await_notes(tx, |state| state.revision != before);
    }

    /// Opens the delete confirmation for `path`, as the explorer menu does.
    pub(crate) fn notes_prompt_delete_for_test(&mut self, path: &str) {
        self.notes.dialog = Some(Dialog::Delete {
            target: path.to_owned(),
            is_dir: self.is_folder(path),
        });
    }

    /// Applies notes messages until the next finished command.
    pub(crate) fn notes_settle(&mut self, tx: &mut Tx) {
        // A poll may already have applied the answer; wait only for commands still out.
        self.await_notes(tx, |state| {
            state.notes.inflight == 0 && state.notes.queued.is_none()
        });
    }

    fn await_notes(&mut self, tx: &mut Tx, done: impl Fn(&State) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            if self.notes.queued.is_some() {
                self.release_queued(tx);
            }
            if done(self) {
                return;
            }
            match self.notes.receive(Duration::from_millis(50)) {
                Some(message) => self.apply_notes_message(message, tx),
                None => assert!(
                    std::time::Instant::now() < deadline,
                    "the notes worker answers within thirty seconds"
                ),
            }
        }
    }
}

/// The name the rename prompt starts with: a note's title, a folder's name, or an attachment's
/// whole file name so its extension stays visible and is not dropped by accident.
fn prompt_name(path: &VaultPath, is_dir: bool) -> String {
    if is_dir || !path.is_markdown() {
        path.file_name().to_owned()
    } else {
        vault::note_title(path.file_name())
    }
}

/// A path as a prompt shows it: notes without their `.md`, so it reads as a title.
fn display_path(path: &str) -> String {
    if path.to_lowercase().ends_with(".md") {
        path[..path.len() - 3].to_owned()
    } else {
        path.to_owned()
    }
}

/// The name the rename prompt proposes, as a vault path in the same folder.
fn renamed_path(from: &str, name: &str, is_dir: bool) -> Result<String, String> {
    if name.contains(['/', '\\']) {
        return Err(i18n::t(Msg::NameHasSlash).to_owned());
    }
    let file =
        if !is_dir && from.to_lowercase().ends_with(".md") && !name.to_lowercase().ends_with(".md")
        {
            format!("{name}.md")
        } else {
            name.to_owned()
        };
    let path = match parent_of(from) {
        Some(folder) => VaultPath::new(&folder)
            .and_then(|folder| folder.join(&file))
            .map_err(|error| error.to_string())?,
        None => VaultPath::new(&file).map_err(|error| error.to_string())?,
    };
    Ok(path.as_str().to_owned())
}

fn rename_notice(to: &str, report: &RenameSummary) -> String {
    let to = display_path(to);
    let mut notice = if report.moved > 1 {
        format!(
            "{}, {}",
            i18n::fill(Msg::MovedEntries, &report.moved.to_string()),
            i18n::fill(Msg::RenamedTo, &to)
        )
    } else {
        i18n::fill(Msg::RenamedTo, &to)
    };
    for (count, message) in [
        (report.rewritten.len(), Msg::LinksRewritten),
        (report.conflicts.len(), Msg::LinksLeftChanged),
        (report.failed.len(), Msg::NotesNotUpdated),
    ] {
        if count > 0 {
            notice.push_str(". ");
            notice.push_str(&i18n::fill(message, &count.to_string()));
        }
    }
    notice.push('.');
    notice
}

fn parent_of(path: &str) -> Option<String> {
    path.rsplit_once('/').map(|(folder, _)| folder.to_owned())
}

fn is_within(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// `path` rebased from `from` to `to`, when it lies at or below `from`.
fn rebase(path: &str, from: &VaultPath, to: &VaultPath) -> Option<String> {
    if path == from.as_str() {
        return Some(to.as_str().to_owned());
    }
    let rest = path.strip_prefix(from.as_str())?.strip_prefix('/')?;
    Some(format!("{}{rest}", to.as_str()))
}

/// Whether a watcher change may have touched `path`.
fn change_touches(change: &Change, path: &str) -> bool {
    match change {
        Change::Created(changed) | Change::Modified(changed) => path == changed.as_str(),
        // A deleted folder is reported once, for the folder; every note below it went with it.
        Change::Deleted(changed) => is_within(path, changed.as_str()),
        Change::Renamed { from, to } => {
            is_within(path, from.as_str()) || is_within(path, to.as_str())
        }
        Change::Rescan => true,
    }
}

/// Today on the user's wall clock, as the workspace's daily notes expect it.
fn now_timestamp() -> Timestamp {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO);
    let seconds = elapsed.as_secs() as i64;
    // The platform owns the time zone; the core crate only formats what it is given.
    let offset = rune::LocalTime::at(elapsed.as_millis() as i64).offset;
    Timestamp::from_unix_seconds(seconds).with_utc_offset_seconds(offset)
}

pub fn view(theme: &Theme, state: &State) -> Option<El> {
    if let Some(dialog) = state.notes.dialog.as_ref() {
        return Some(dialog_view(theme, state, dialog));
    }
    state.notes.menu.as_ref().map(|menu| menu_view(theme, menu))
}

fn dialog_view(theme: &Theme, state: &State, dialog: &Dialog) -> El {
    let (title, body) = match dialog {
        Dialog::Rename { target, is_dir } => (
            if *is_dir {
                i18n::t(Msg::RenameFolder)
            } else {
                i18n::t(Msg::RenameNote)
            },
            rename_body(theme, state, target),
        ),
        Dialog::Delete { target, is_dir } => (
            if *is_dir {
                i18n::t(Msg::DeleteFolder)
            } else {
                i18n::t(Msg::DeleteNote)
            },
            delete_body(theme, target, *is_dir),
        ),
    };
    let dialog = col()
        .key("notes-dialog")
        .role("dialog")
        .label(title)
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            state.cancel_dialog(tx);
        })
        .w(theme::DIALOG_WIDTH)
        .px(theme::DIALOG_PAD)
        .py(theme::DIALOG_PAD)
        .radius(theme::DIALOG_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .box_shadow(Shadow {
            x: 0.0,
            y: 16.0,
            blur: 48.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.55),
            inset: false,
        })
        .child(
            text(title)
                .font(theme.ui(600.0))
                .color(theme.text_normal)
                .mb(14.0),
        )
        .child(body);
    col()
        .key("notes-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(dialog)
}

fn rename_body(theme: &Theme, state: &State, _target: &str) -> El {
    let mut body = col().w_full().child(
        text_input(&state.notes.rename_text, theme.ui(400.0))
            .key("notes-dialog-field")
            .label(i18n::t(Msg::NewName))
            .single_line()
            .autofocus()
            .h(theme::CONTROL_HEIGHT)
            .w_full()
            .px(9.0)
            .py(5.0)
            .radius(theme::CONTROL_RADIUS)
            .fill(theme.code_bg)
            .border(1.0, theme.border)
            .color(theme.text_normal)
            .caret(theme.accent, theme.accent.alpha(0.24))
            .on_edit(|state: &mut State| &mut state.notes.rename_text)
            .on_submit(|state: &mut State, tx: &mut Tx| state.submit_rename(tx)),
    );
    if let Some(error) = &state.notes.rename_error {
        body = body.child(
            text(error)
                .key("notes-dialog-error")
                .font(theme::palette_meta())
                .color(theme.warning)
                .w_full()
                .wrap()
                .mt(10.0),
        );
    }
    body.child(
        row()
            .w_full()
            .gap(8.0)
            .justify_end()
            .mt(16.0)
            .child(dialog_button(
                theme,
                "notes-dialog:cancel",
                i18n::t(Msg::Cancel),
                false,
                |state, tx| state.cancel_dialog(tx),
            ))
            .child(dialog_button(
                theme,
                "notes-dialog:confirm",
                i18n::t(Msg::Rename),
                true,
                |state, tx| state.submit_rename(tx),
            )),
    )
}

fn delete_body(theme: &Theme, target: &str, is_dir: bool) -> El {
    let target = display_path(target);
    col()
        .w_full()
        .child(
            text(if is_dir {
                i18n::fill(Msg::TrashFolderPrompt, &target)
            } else {
                i18n::fill(Msg::TrashNotePrompt, &target)
            })
            .font(theme.ui(400.0))
            .color(theme.text_muted)
            .w_full()
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .mt(18.0)
                .child(dialog_button(
                    theme,
                    "notes-dialog:cancel",
                    i18n::t(Msg::Cancel),
                    false,
                    |state, tx| state.cancel_dialog(tx),
                ))
                .child(dialog_button(
                    theme,
                    "notes-dialog:confirm",
                    i18n::t(Msg::MoveToTrash),
                    true,
                    |state, tx| state.confirm_delete(tx),
                )),
        )
}

fn dialog_button(
    theme: &Theme,
    key: &str,
    label: &str,
    primary: bool,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(theme::CONTROL_HEIGHT)
        .px(12.0)
        .radius(theme::CONTROL_RADIUS)
        .items_center()
        .fill(if primary {
            theme.accent
        } else {
            theme.item_hover
        })
        .hover_fill(if primary {
            theme.accent
        } else {
            theme.item_active
        })
        .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, tx))
        .child(text(label).font(theme.ui(500.0)).color(if primary {
            Color::WHITE
        } else {
            theme.text_normal
        }))
}

fn menu_view(theme: &Theme, menu: &Menu) -> El {
    let folder = if menu.is_dir {
        Some(menu.path.clone())
    } else {
        parent_of(&menu.path)
    };
    let new_note_folder = folder.clone();
    let new_folder_parent = folder.clone();
    let rename_target = menu.path.clone();
    let delete_target = menu.path.clone();
    let rename_is_dir = menu.is_dir;
    let delete_is_dir = menu.is_dir;

    col()
        .key("notes-menu")
        .role("menu")
        .label(i18n::t(Msg::FileActions))
        .absolute(menu.x, menu.y)
        .w(theme::MENU_WIDTH)
        .py(4.0)
        .radius(6.0)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .box_shadow(Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: Color::BLACK.alpha(if theme.dark { 0.5 } else { 0.2 }),
            inset: false,
        })
        .modal_tx(true, |state: &mut State, _: &mut Tx| {
            state.notes.menu = None;
        })
        .child(menu_row(
            theme,
            "notes-menu:new-note",
            i18n::t(Msg::NewNoteHere),
            move |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.request(
                    Op::CreateNote {
                        folder: new_note_folder.clone(),
                    },
                    tx,
                );
            },
        ))
        .child(menu_row(
            theme,
            "notes-menu:new-folder",
            i18n::t(Msg::NewFolderHere),
            move |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.request(
                    Op::CreateFolder {
                        parent: new_folder_parent.clone(),
                    },
                    tx,
                );
            },
        ))
        .child(menu_row(
            theme,
            "notes-menu:daily",
            i18n::t(Msg::OpenDailyNote),
            |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.open_daily_note(tx);
            },
        ))
        .child(el().h(1.0).w_full().my(4.0).fill(theme.border))
        .child(menu_row(
            theme,
            "notes-menu:rename",
            i18n::t(Msg::Rename),
            move |state: &mut State, _: &mut Tx| {
                state.notes.menu = None;
                let name = match VaultPath::new(&rename_target) {
                    Ok(path) => prompt_name(&path, rename_is_dir),
                    Err(_) => rename_target.clone(),
                };
                state.notes.rename_text = TextEdit::new(name.clone());
                state.notes.rename_text.set_selection(0, name.len());
                state.notes.rename_error = None;
                state.notes.dialog = Some(Dialog::Rename {
                    target: rename_target.clone(),
                    is_dir: rename_is_dir,
                });
            },
        ))
        .child(menu_row(
            theme,
            "notes-menu:delete",
            i18n::t(Msg::Delete),
            move |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.notes.dialog = Some(Dialog::Delete {
                    target: delete_target.clone(),
                    is_dir: delete_is_dir,
                });
                tx.focus_when_shown("notes-dialog:cancel", true);
            },
        ))
}

fn menu_row(
    theme: &Theme,
    key: &str,
    label: &str,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("menuitem")
        .label(label)
        .focusable(true)
        .w_full()
        .h(theme::MENU_ROW_HEIGHT)
        .px(10.0)
        .radius(4.0)
        .items_center()
        .hover_fill(theme.item_hover)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, tx))
        .child(text(label).font(theme.ui(400.0)).color(theme.text_normal))
}
