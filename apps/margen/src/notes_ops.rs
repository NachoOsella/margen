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
use core_vault::{Entry, LocalFs, Storage, TreeOptions, VaultPath, VaultTree};
use core_workspace::watch::{WatchOptions, Watcher};
use core_workspace::{
    Bookmark, Bookmarks, Change, Timestamp, TrashItem, Workspace, WorkspaceError,
};
use rune::{El, TextEdit, Tx, Waker, col, el, row, text, text_input};

use crate::State;
use crate::ai::{cards as ai_cards, shell::Notice as AiNotice, strings::Label as AiLabel};
use crate::commands::Command;
use crate::i18n::{self, Msg};
use crate::theme::{self, Theme};
use crate::vault::{self, TreeIndex};

/// What the operations worker sends back to the window.
pub enum NotesMessage {
    /// The workspace finished loading. `error` is why it could not.
    Ready {
        error: Option<String>,
    },
    /// A failure outside a user command, such as the watcher refusing to start.
    Notice(String),
    /// A user command finished.
    Done(Box<OpResult>),
    /// The watcher reported edits, already folded into the workspace.
    External(Box<ExternalChanges>),
    Bookmarks(Result<Bookmarks, String>),
    Library(LibraryResult),
}

/// The index and explorer tree after a change, built on the worker thread.
pub struct VaultRefresh {
    /// A snapshot of the workspace index. Cloning it shares every note record, so the window
    /// takes it without copying the vault's text.
    pub index: Arc<Index>,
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

/// An index built for this vault and the listing it was read from. The listing is what lets the
/// workspace reconcile a change made while the index was handed over, without reading it all.
type Seed = (Arc<Index>, Vec<Entry>);

/// Whether the tabs an operation touches are safely on disk.
enum Flush {
    Clean,
    Waiting,
    Refused(String),
}

enum Job {
    /// Load bookmarks and start watching the vault. The index the window already built, and the
    /// listing it was read from, seed the workspace, so the vault is read once, not twice.
    Start(Option<Seed>),
    /// Replace the workspace index with one the window just rebuilt from disk, keeping the
    /// listing it was read from so anything the index cannot prove is read again.
    Adopt(Seed),
    Stop,
    Op(Op),
    Library(LibraryJob),
    /// A debounced batch from the file watcher.
    Watch(Vec<Change>),
}

pub enum BookmarkChange {
    Add(Bookmark),
    Remove(Bookmark),
    Toggle(Bookmark),
}

pub enum LibraryJob {
    Bookmark(BookmarkChange),
    ListTemplates {
        session: u64,
        daily_template: String,
    },
    RenderTemplate {
        session: u64,
        template: VaultPath,
        title: String,
        now: Timestamp,
    },
    ListTrash,
    AppendAiFlashcards(ai_cards::CardSections),
    /// Applies an approved AI edit to a note that is not open: replaces the unique occurrence of
    /// `old_text`, and only if the file still holds what was read, so an external edit is never
    /// overwritten.
    ApplyAiEdit {
        path: VaultPath,
        old_text: String,
        new_text: String,
        proposal_id: u64,
    },
    /// Creates an approved AI note. An existing path is refused, never replaced.
    CreateAiNote {
        path: VaultPath,
        content: String,
        proposal_id: u64,
    },
    /// Appends approved flashcards to their source note on disk (adding `#flashcards` if needed).
    AppendAiCardsToNote {
        path: VaultPath,
        cards: Vec<String>,
    },
    RestoreTrash {
        item: TrashItem,
    },
    LinkMention {
        source: String,
        target: String,
        line: usize,
        needle: String,
    },
}

pub enum LibraryResult {
    Bookmarks(Result<Bookmarks, String>),
    Templates(u64, Result<Vec<VaultPath>, String>),
    Rendered(u64, Result<String, String>),
    Trash(Result<Vec<TrashItem>, String>),
    AiFlashcardsSaved(Result<(VaultPath, Option<Box<VaultRefresh>>), ai_cards::SaveError>),
    AiEditApplied {
        path: VaultPath,
        proposal_id: u64,
        result: Result<(), AiWriteError>,
        refresh: Option<Box<VaultRefresh>>,
    },
    AiNoteCreated {
        path: VaultPath,
        proposal_id: u64,
        result: Result<(), AiWriteError>,
        refresh: Option<Box<VaultRefresh>>,
    },
    AiCardsAppended {
        path: VaultPath,
        result: Result<(), AiWriteError>,
        refresh: Option<Box<VaultRefresh>>,
    },
    Restored {
        item: TrashItem,
        result: Result<(VaultPath, Option<Box<VaultRefresh>>), String>,
    },
    MentionLinked {
        source: String,
        result: Result<Option<String>, String>,
        refresh: Option<Box<VaultRefresh>>,
    },
}

/// The outcome of a library job, under the name the AI panel uses.
#[allow(dead_code, reason = "an alias for the AI integration")]
pub type LibraryOutcome = LibraryResult;

/// Why an AI write on the notes worker failed. Localized on the UI thread, since the worker
/// thread does not know the interface language.
#[derive(Debug)]
pub enum AiWriteError {
    /// `old_text` no longer occurs exactly once, or the new path is invalid or taken.
    Diff(crate::ai::diff::DiffError),
    /// The file changed between reading and writing.
    ChangedOnDisk,
    Storage(String),
}

impl AiWriteError {
    pub fn message(&self) -> String {
        match self {
            Self::Diff(error) => crate::ai::shell::diff_error_text(error),
            Self::ChangedOnDisk => crate::ai::shell::changed_on_disk_text(),
            Self::Storage(message) => message.clone(),
        }
    }
}

impl From<WorkspaceError> for AiWriteError {
    fn from(error: WorkspaceError) -> Self {
        match error {
            WorkspaceError::ChangedOnDisk { .. } => Self::ChangedOnDisk,
            error => Self::Storage(error.to_string()),
        }
    }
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

impl Drop for Notes {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Notes {
    fn stop(&mut self) {
        if let Some(jobs) = self.jobs.take() {
            let _ = jobs.send(Job::Stop);
        }
    }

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
    /// no watcher thread observes the folder. `seed` is the index the window already built for
    /// this vault, with the listing it was read from; the workspace reconciles it against a fresh
    /// listing instead of reading and parsing every note again.
    pub fn start(
        &mut self,
        root: PathBuf,
        watching: bool,
        seed: Option<Seed>,
    ) -> Result<(), String> {
        if self.jobs.is_some() && self.root == root && self.watching == watching {
            if let Some((index, listed)) = seed {
                self.adopt(index, listed);
            }
            return Ok(());
        }
        // The watcher holds its own sender, so explicitly terminate the old worker.
        self.stop();
        self.results = None;
        self.inflight = 0;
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
            seed: None,
        };
        rune::task::serve("margen-notes", job_receiver, move |job| ops.handle(job))
            .map_err(|error| format!("{}: {error}", i18n::t(Msg::NotesWorkerFailed)))?;
        // The watcher covers the vault from launch, not only from the first command. Its
        // recursive snapshot is why this is the worker's job and not the window's.
        let _ = job_sender.send(Job::Start(seed));
        self.jobs = Some(job_sender);
        self.results = Some(message_receiver);
        self.root = root;
        self.watching = watching;
        Ok(())
    }

    fn send(&mut self, op: Op) -> bool {
        self.send_job(Job::Op(op))
    }

    /// Hands the worker an index the window just rebuilt, with the listing it was read from. It
    /// carries no answer, so it does not count as an in-flight command.
    pub(crate) fn adopt(&self, index: Arc<Index>, listed: Vec<Entry>) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Adopt((index, listed)));
        }
    }

    fn send_job(&mut self, job: Job) -> bool {
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok());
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
    /// The window's index, and the listing it was read from, waiting for the workspace to load.
    seed: Option<Seed>,
    /// Kept only to keep the watcher's thread alive; dropping it stops the watcher.
    watcher: Option<Watcher>,
    /// Paths this app wrote, with how many pending watcher events they still explain.
    own: HashMap<VaultPath, u32>,
}

impl Ops {
    fn handle(&mut self, job: Job) -> ControlFlow<()> {
        match job {
            Job::Start(seed) => {
                self.watch_vault();
                self.seed = seed;
                let result = self
                    .ensure()
                    .and_then(|workspace| vault::block_on(workspace.load_bookmarks()));
                self.send(NotesMessage::Bookmarks(
                    result.map_err(|error| error.to_string()),
                ));
            }
            Job::Adopt((index, listed)) => {
                let result = self
                    .ensure()
                    .and_then(|workspace| vault::block_on(workspace.adopt_index(index, &listed)));
                if let Err(error) = result {
                    self.send(NotesMessage::Notice(format!(
                        "{}: {error}",
                        i18n::t(Msg::VaultNotReread)
                    )));
                }
            }
            Job::Stop => return ControlFlow::Break(()),
            Job::Op(op) => self.run(op),
            Job::Library(job) => self.library(job),
            Job::Watch(changes) => self.watch(changes),
        }
        ControlFlow::Continue(())
    }

    fn library(&mut self, job: LibraryJob) {
        let message = match job {
            LibraryJob::Bookmark(change) => LibraryResult::Bookmarks(
                self.change_bookmarks(change)
                    .map_err(|error| error.to_string()),
            ),
            LibraryJob::ListTemplates {
                session,
                daily_template,
            } => LibraryResult::Templates(
                session,
                self.list_templates(&daily_template)
                    .map_err(|error| error.to_string()),
            ),
            LibraryJob::RenderTemplate {
                session,
                template,
                title,
                now,
            } => {
                let result = self.ensure().and_then(|workspace| {
                    vault::block_on(workspace.render_template_file(&template, &title, now))
                });
                LibraryResult::Rendered(session, result.map_err(|error| error.to_string()))
            }
            LibraryJob::ListTrash => {
                let result = self
                    .ensure()
                    .and_then(|workspace| vault::block_on(workspace.list_trash()));
                LibraryResult::Trash(result.map_err(|error| error.to_string()))
            }
            LibraryJob::AppendAiFlashcards(sections) => {
                let result = self
                    .ensure()
                    .map_err(|error| ai_cards::SaveError::Storage(error.to_string()))
                    .and_then(|workspace| vault::block_on(ai_cards::append(workspace, sections)))
                    .map(|path| {
                        self.record_own(&path);
                        (path, self.refresh().map(Box::new))
                    });
                LibraryResult::AiFlashcardsSaved(result)
            }
            LibraryJob::ApplyAiEdit {
                path,
                old_text,
                new_text,
                proposal_id,
            } => {
                let result = self.apply_ai_edit(&path, &old_text, &new_text);
                let refresh = result
                    .is_ok()
                    .then(|| self.refresh().map(Box::new))
                    .flatten();
                LibraryResult::AiEditApplied {
                    path,
                    proposal_id,
                    result,
                    refresh,
                }
            }
            LibraryJob::CreateAiNote {
                path,
                content,
                proposal_id,
            } => {
                let result = self.create_ai_note(&path, &content);
                let refresh = result
                    .is_ok()
                    .then(|| self.refresh().map(Box::new))
                    .flatten();
                LibraryResult::AiNoteCreated {
                    path,
                    proposal_id,
                    result,
                    refresh,
                }
            }
            LibraryJob::AppendAiCardsToNote { path, cards } => {
                let result = self
                    .ensure()
                    .map_err(AiWriteError::from)
                    .and_then(|workspace| {
                        vault::block_on(ai_cards::append_to_note_file(workspace, &path, &cards))
                            .map_err(AiWriteError::Storage)
                    });
                if result.is_ok() {
                    self.record_own(&path);
                }
                let refresh = result
                    .is_ok()
                    .then(|| self.refresh().map(Box::new))
                    .flatten();
                LibraryResult::AiCardsAppended {
                    path,
                    result,
                    refresh,
                }
            }
            LibraryJob::RestoreTrash { item } => {
                let result = self
                    .ensure()
                    .and_then(|workspace| {
                        vault::block_on(workspace.restore_trashed(&item, item.original()))
                    })
                    .map_err(|error| error.to_string());
                let result = result.map(|path| {
                    self.record_own(&path);
                    (path, self.refresh().map(Box::new))
                });
                LibraryResult::Restored { item, result }
            }
            LibraryJob::LinkMention {
                source,
                target,
                line,
                needle,
            } => {
                let outcome =
                    (|| -> Result<(Option<String>, Option<Box<VaultRefresh>>), String> {
                        let workspace = self.ensure().map_err(|error| error.to_string())?;
                        let source_path =
                            VaultPath::new(&source).map_err(|error| error.to_string())?;
                        let target_path =
                            VaultPath::new(&target).map_err(|error| error.to_string())?;
                        let updated = vault::block_on(workspace.link_unlinked_mention(
                            &source_path,
                            &target_path,
                            line,
                            &needle,
                        ))
                        .map_err(|error| error.to_string())?;
                        if updated.is_some() {
                            self.record_own(&source_path);
                        }
                        let refresh = updated.as_ref().and_then(|_| self.refresh().map(Box::new));
                        Ok((updated, refresh))
                    })();
                match outcome {
                    Ok((updated, refresh)) => LibraryResult::MentionLinked {
                        source,
                        result: Ok(updated),
                        refresh,
                    },
                    Err(error) => LibraryResult::MentionLinked {
                        source,
                        result: Err(error),
                        refresh: None,
                    },
                }
            }
        };
        self.send(NotesMessage::Library(message));
    }

    /// Reads the note, applies the edit to what is on disk and writes it back only if the file
    /// did not change in between.
    fn apply_ai_edit(
        &mut self,
        path: &VaultPath,
        old_text: &str,
        new_text: &str,
    ) -> Result<(), AiWriteError> {
        let workspace = self.ensure()?;
        let previous = vault::block_on(workspace.storage().read_to_string(path))
            .map_err(|error| AiWriteError::Storage(error.to_string()))?;
        let (updated, _) = crate::ai::diff::apply_edit_text(&previous, old_text, new_text)
            .map_err(AiWriteError::Diff)?;
        vault::block_on(workspace.write_note_if(path, Some(&previous), &updated))?;
        self.record_own(path);
        Ok(())
    }

    /// Creates a new note, refusing any path that exists on disk or in the index.
    fn create_ai_note(&mut self, path: &VaultPath, content: &str) -> Result<(), AiWriteError> {
        let workspace = self.ensure()?;
        let known: std::collections::BTreeSet<String> = workspace
            .index()
            .paths()
            .map(|path| path.as_str().to_owned())
            .collect();
        let path = crate::ai::diff::validate_new_note_path(path.as_str(), &known)
            .map_err(AiWriteError::Diff)?;
        vault::block_on(workspace.write_note_if(&path, None, content)).map_err(
            |error| match error {
                WorkspaceError::Vault(core_vault::VaultError::AlreadyExists { .. }) => {
                    AiWriteError::Diff(crate::ai::diff::DiffError::AlreadyExists(
                        path.as_str().to_owned(),
                    ))
                }
                error => AiWriteError::from(error),
            },
        )?;
        self.record_own(&path);
        Ok(())
    }

    fn list_templates(&mut self, daily_template: &str) -> Result<Vec<VaultPath>, WorkspaceError> {
        let workspace = self.ensure()?;
        let standard = VaultPath::new("Templates").expect("valid templates path");
        let daily = VaultPath::new(daily_template).ok();
        let parent = daily
            .as_ref()
            .and_then(VaultPath::parent)
            .and_then(|path| VaultPath::new(path).ok());
        let folder = [Some(standard), parent]
            .into_iter()
            .flatten()
            .find(|path| workspace.is_dir(path) == Some(true));
        vault::block_on(workspace.list_templates(folder.as_ref()))
    }

    fn change_bookmarks(&mut self, change: BookmarkChange) -> Result<Bookmarks, WorkspaceError> {
        let workspace = self.ensure()?;
        let mut bookmarks = vault::block_on(workspace.load_bookmarks())?;
        let changed = match change {
            BookmarkChange::Add(item) => bookmarks.add(item),
            BookmarkChange::Remove(item) => bookmarks.remove(&item),
            BookmarkChange::Toggle(item) => bookmarks.remove(&item) || bookmarks.add(item),
        };
        if changed {
            vault::block_on(workspace.save_bookmarks(&bookmarks))?;
        }
        Ok(bookmarks)
    }

    fn retarget_bookmarks(&self, renames: impl IntoIterator<Item = (VaultPath, VaultPath)>) {
        let Some(workspace) = self.workspace.as_ref() else {
            return;
        };
        let result = (|| {
            let mut bookmarks = vault::block_on(workspace.load_bookmarks())?;
            let mut changed = false;
            for (from, to) in renames {
                changed |= bookmarks.retarget_rename(&from, &to) != 0;
            }
            if changed {
                vault::block_on(workspace.save_bookmarks(&bookmarks))?;
            }
            Ok::<_, WorkspaceError>(bookmarks)
        })();
        self.send(NotesMessage::Bookmarks(
            result.map_err(|error| error.to_string()),
        ));
    }

    /// Loads the workspace and starts the watcher, once.
    fn ensure(&mut self) -> Result<&mut Workspace<LocalFs>, WorkspaceError> {
        if self.workspace.is_none() {
            let storage = LocalFs::open(&self.root)
                .map_err(|error| WorkspaceError::Vault(core_vault::VaultError::Io(error)))?;
            let loaded = match self.seed.take() {
                Some((index, listed)) => {
                    vault::block_on(Workspace::load_seeded(storage, index, listed))
                }
                None => vault::block_on(Workspace::load(storage)),
            };
            let workspace = loaded?;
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
                self.retarget_bookmarks([(source, destination)]);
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
        let renames: Vec<_> = changes
            .iter()
            .filter_map(|change| match change {
                Change::Renamed { from, to } => Some((from.clone(), to.clone())),
                _ => None,
            })
            .collect();
        if !renames.is_empty() {
            self.retarget_bookmarks(renames);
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
                ..TreeOptions::default()
            },
        );
        let tree_index = vault::build_tree_index(&tree);
        Some(VaultRefresh {
            index: workspace.index_snapshot(),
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
    /// Starts the operations worker now that the vault root is known. Called from `apply_vault`,
    /// right after the loaded index was installed. `listed` is the listing that index was read
    /// from, so the worker reconciles instead of reading and parsing the vault again.
    pub(crate) fn start_notes(&mut self, listed: Vec<Entry>) {
        if self.root.as_os_str().is_empty() {
            return;
        }
        if self.notes.root != self.root {
            self.bookmarks = Bookmarks::default();
            self.template_picker = Default::default();
            self.trash_dialog = None;
        }
        // The index the window just built seeds the worker: the vault is read once at startup.
        let seed = Arc::clone(&self.index);
        if let Err(error) = self
            .notes
            .start(self.root.clone(), !self.sync, Some((seed, listed)))
        {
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

    pub(crate) fn request_library(&mut self, job: LibraryJob) -> bool {
        self.notes.send_job(Job::Library(job))
    }

    /// Converts an unlinked mention in `source` at 1-based `line` into a link to the active note.
    ///
    /// Runs atomically on the notes worker so disk I/O never touches the UI thread and concurrent
    /// edits in an open dirty tab are never overwritten.
    #[allow(
        dead_code,
        reason = "called by the unlinked-mentions row in rightpanel"
    )]
    pub fn link_unlinked_mention(&mut self, source: String, line: usize, needle: String) {
        let Some(target) = self.active_path().map(str::to_owned) else {
            return;
        };
        let blocked = self.panes.iter().flat_map(|pane| &pane.tabs).any(|tab| {
            tab.note.as_ref().is_some_and(|note| note.path == source)
                && (tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight > 0)
        });
        if blocked {
            self.notice = Some(i18n::fill(Msg::UnsavedChangesKept, &source));
            return;
        }
        if !self.request_library(LibraryJob::LinkMention {
            source,
            target,
            line,
            needle,
        }) {
            self.notice = Some(
                localized(
                    "Note operations are unavailable",
                    "Las operaciones de notas no están disponibles",
                )
                .to_owned(),
            );
        }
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
                self.apply_external(&external.changes);
            }
            NotesMessage::Bookmarks(result) => crate::bookmarks::apply(self, result),
            NotesMessage::Library(result) => {
                self.notes.inflight = self.notes.inflight.saturating_sub(1);
                match result {
                    LibraryResult::Bookmarks(result) => crate::bookmarks::apply(self, result),
                    LibraryResult::Templates(session, result) => {
                        crate::templates::listed(self, session, result)
                    }
                    LibraryResult::Rendered(session, result) => {
                        crate::templates::rendered(self, session, result, tx)
                    }
                    LibraryResult::Trash(result) => crate::trash_ui::listed(self, result),
                    LibraryResult::AiFlashcardsSaved(result) => {
                        if !std::mem::take(&mut self.ai.saving_cards) {
                            return;
                        }
                        self.ai.notice = Some(match result {
                            Ok((path, refresh)) => {
                                if let Some(refresh) = refresh {
                                    self.adopt_refresh(*refresh);
                                }
                                self.apply_external(&[Change::Modified(path)]);
                                self.note_vault_written();
                                self.ai_remove_saved_proposals();
                                AiNotice::Info(AiLabel::CardsNoteSaved.text().to_owned())
                            }
                            Err(error) => AiNotice::Error(error.message()),
                        });
                    }
                    LibraryResult::AiEditApplied {
                        path,
                        proposal_id,
                        result,
                        refresh,
                    } => {
                        if let Some(refresh) = refresh {
                            self.adopt_refresh(*refresh);
                        }
                        if result.is_ok() {
                            self.apply_external(&[Change::Modified(path.clone())]);
                            self.note_vault_written();
                        }
                        let result = result.map_err(|error| error.message());
                        self.ai_edit_applied(&path, proposal_id, result);
                    }
                    LibraryResult::AiNoteCreated {
                        path,
                        proposal_id,
                        result,
                        refresh,
                    } => {
                        if let Some(refresh) = refresh {
                            self.adopt_refresh(*refresh);
                        }
                        if result.is_ok() {
                            self.note_vault_written();
                        }
                        let result = result.map_err(|error| error.message());
                        self.ai_note_created(&path, proposal_id, result, tx);
                    }
                    LibraryResult::AiCardsAppended {
                        path,
                        result,
                        refresh,
                    } => {
                        if let Some(refresh) = refresh {
                            self.adopt_refresh(*refresh);
                        }
                        if result.is_ok() {
                            self.apply_external(&[Change::Modified(path.clone())]);
                            self.note_vault_written();
                        }
                        let result = result.map_err(|error| error.message());
                        self.ai_cards_appended(&path, result);
                    }
                    LibraryResult::Restored { item, result } => {
                        let ok = result.is_ok();
                        let result = result.map(|(path, refresh)| {
                            if let Some(refresh) = refresh {
                                self.adopt_refresh(*refresh);
                            }
                            path
                        });
                        crate::trash_ui::restored(self, &item, result);
                        if ok {
                            self.note_vault_written();
                        }
                    }
                    LibraryResult::MentionLinked {
                        source,
                        result,
                        refresh,
                    } => {
                        if let Some(refresh) = refresh {
                            self.adopt_refresh(*refresh);
                        }
                        match result {
                            Ok(Some(_)) => {
                                let touched: Vec<(usize, usize)> = self
                                    .panes
                                    .iter()
                                    .enumerate()
                                    .flat_map(|(pane_index, pane)| {
                                        let target_path = &source;
                                        pane.tabs.iter().enumerate().filter_map(
                                            move |(tab_index, tab)| {
                                                tab.note
                                                    .as_ref()
                                                    .is_some_and(|note| note.path == *target_path)
                                                    .then_some((pane_index, tab_index))
                                            },
                                        )
                                    })
                                    .collect();
                                for (pane_index, tab_index) in touched {
                                    self.sync_tab_with_disk(pane_index, tab_index);
                                }
                                self.note_vault_written();
                            }
                            Ok(None) => {}
                            Err(error) => self.notice = Some(error),
                        }
                    }
                }
            }
        }
    }

    fn adopt_refresh(&mut self, refresh: VaultRefresh) {
        self.install_snapshot(refresh.index);
        self.replace_explorer_tree(refresh.tree, refresh.tree_index);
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
                self.note_vault_written();
            }
            OpKind::Folder { path: Some(path) } => {
                self.expand_ancestors(&path);
                self.expanded.insert(path.clone());
                tx.focus(format!("tree:{path}"), true);
                self.note_vault_written();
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
                self.note_vault_written();
            }
            OpKind::Delete { path } => {
                self.close_tabs_under(&path, tx);
                self.recent.retain(|seen| !is_within(seen, &path));
                self.expanded.retain(|folder| !is_within(folder, &path));
                self.notice = Some(i18n::fill(Msg::MovedToTrash, &path));
                self.note_vault_written();
            }
            OpKind::Daily {
                path: Some(path),
                created,
            } => {
                self.expand_ancestors(&path);
                self.open_path(&path, false, tx);
                if created {
                    self.notice = Some(i18n::fill(Msg::CreatedNote, &path));
                    self.note_vault_written();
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

    pub(crate) fn append_ai_flashcards(&mut self, sections: ai_cards::CardSections) -> bool {
        if self.panes.iter().flat_map(|pane| &pane.tabs).any(|tab| {
            tab.editor.path == ai_cards::PATH
                && (tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight > 0)
        }) {
            self.ai.notice = Some(AiNotice::Error(AiLabel::CardsUnsaved.text().to_owned()));
            return false;
        }
        let sent = self.request_library(LibraryJob::AppendAiFlashcards(sections));
        if !sent {
            self.ai.notice = Some(AiNotice::Error(i18n::t(Msg::VaultStillLoading).to_owned()));
        }
        sent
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
    pub(crate) fn explorer_folder(&self, tx: &Tx) -> Option<String> {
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

    pub(crate) fn is_folder(&self, path: &str) -> bool {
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
pub(crate) fn localized(en: &'static str, es: &'static str) -> &'static str {
    match i18n::active() {
        i18n::Lang::En => en,
        i18n::Lang::Es => es,
    }
}

pub(crate) fn now_timestamp() -> Timestamp {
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
    state
        .notes
        .menu
        .as_ref()
        .map(|menu| menu_view(theme, state, menu))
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
        .radius(theme::DIALOG_RADIUS)
        .clip_rounded(theme::DIALOG_RADIUS)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(dialog_header(theme, title, None))
        .child(body.padding(theme::DIALOG_PAD));
    col()
        .key("notes-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(dialog)
}

/// The title row every Margen dialog opens with, ruled off from its body by a hairline.
pub(crate) fn dialog_header(theme: &Theme, title: &str, close: Option<El>) -> El {
    let mut header = row()
        .w_full()
        .h(48.0)
        .px(theme::DIALOG_PAD)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(title)
                .font(theme.ui_at(theme.ui_size + 1.0, 600.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if let Some(close) = close {
        header = header.child(close.mr(-6.0));
    }
    header
}

pub(crate) fn library_dialog(
    theme: &Theme,
    key: &str,
    title: &str,
    close: fn(&mut State, &mut Tx),
    body: El,
) -> El {
    col()
        .key(format!("{key}:overlay"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(
            col()
                .key(key)
                .role("dialog")
                .label(title)
                .modal_tx(true, close)
                .w(theme::DIALOG_WIDTH)
                .radius(theme::DIALOG_RADIUS)
                .clip_rounded(theme::DIALOG_RADIUS)
                .fill(theme.bg_elevated)
                .border(1.0, theme.modal_border)
                .box_shadow(theme.modal_shadow())
                .child(dialog_header(
                    theme,
                    title,
                    Some(
                        crate::widgets::icon_button(
                            theme,
                            &format!("{key}:close"),
                            localized("Close", "Cerrar"),
                            &crate::icons::CLOSE,
                        )
                        .on_press_tx(close),
                    ),
                ))
                .child(
                    col()
                        .w_full()
                        .padding(theme::DIALOG_PAD)
                        .gap(10.0)
                        .child(body),
                ),
        )
}

fn rename_body(theme: &Theme, state: &State, _target: &str) -> El {
    let mut body = col().w_full().child(
        text_input(&state.notes.rename_text, theme.ui(400.0))
            .key("notes-dialog-field")
            .label(i18n::t(Msg::NewName))
            .single_line()
            .autofocus()
            .h(theme::CONTROL_HEIGHT + 2.0)
            .w_full()
            .px(10.0)
            .py(6.0)
            .radius(theme::CONTROL_RADIUS)
            .fill(theme.input_bg)
            .border(1.0, theme.border)
            .hover_border(theme.text_faint)
            .focus_border(theme.text_faint)
            .color(theme.text_normal)
            .caret(theme.accent, theme.accent.alpha(0.24))
            .on_edit(|state: &mut State| &mut state.notes.rename_text)
            .on_submit(|state: &mut State, tx: &mut Tx| state.submit_rename(tx)),
    );
    if let Some(error) = &state.notes.rename_error {
        body = body.child(
            text(error)
                .key("notes-dialog-error")
                .font(theme.palette_meta())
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
            .mt(20.0)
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
                .mt(20.0)
                .child(dialog_button(
                    theme,
                    "notes-dialog:cancel",
                    i18n::t(Msg::Cancel),
                    false,
                    |state, tx| state.cancel_dialog(tx),
                ))
                // Trashing a note is destructive: soft danger at rest, clear emphasis on hover.
                .child(
                    crate::widgets::button(
                        theme,
                        "notes-dialog:confirm",
                        i18n::t(Msg::MoveToTrash),
                        crate::widgets::Tier::Danger,
                    )
                    .on_press_tx(|state: &mut State, tx: &mut Tx| state.confirm_delete(tx)),
                ),
        )
}

fn dialog_button(
    theme: &Theme,
    key: &str,
    label: &str,
    primary: bool,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let tier = if primary {
        crate::widgets::Tier::Primary
    } else {
        crate::widgets::Tier::Secondary
    };
    crate::widgets::button(theme, key, label, tier)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, tx))
}

fn menu_view(theme: &Theme, state: &State, menu: &Menu) -> El {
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
    let bookmark = crate::bookmarks::path_bookmark(&menu.path, menu.is_dir).map(|item| {
        let pinned = crate::bookmarks::contains(state, &item);
        let label = if pinned {
            localized("Remove bookmark", "Quitar marcador")
        } else {
            localized("Bookmark", "Añadir marcador")
        };
        menu_row(
            theme,
            "notes-menu:bookmark",
            label,
            &crate::icons::BOOKMARK,
            move |state, tx| {
                state.notes.menu = None;
                if let Some(path) = item.path() {
                    tx.focus_when_shown(format!("tree:{path}"), true);
                }
                let change = if pinned {
                    BookmarkChange::Remove(item.clone())
                } else {
                    BookmarkChange::Add(item.clone())
                };
                crate::bookmarks::change(state, change);
            },
        )
    });

    let ai_actions = crate::sidebar::ai_menu_actions(state, &menu.path, menu.is_dir);
    let menu_rows = 5.0 + f32::from(bookmark.is_some()) + ai_actions.len() as f32;
    let padding = 4.0;
    let divider_margin = 4.0;
    let extra_divider = if ai_actions.is_empty() {
        0.0
    } else {
        2.0 * divider_margin + 1.0
    };
    let menu_height = menu_rows * theme.menu_row_height()
        + 2.0 * (padding + divider_margin)
        + 1.0
        + extra_divider;
    let y = if state.window_height > 0.0 {
        menu.y.min((state.window_height - menu_height).max(0.0))
    } else {
        menu.y
    };
    // As wide as its longest action in the current language and UI font, and kept inside the
    // window on the right.
    let longest = [
        i18n::t(Msg::NewNoteHere),
        i18n::t(Msg::NewFolderHere),
        i18n::t(Msg::OpenDailyNote),
        i18n::t(Msg::Rename),
        i18n::t(Msg::Delete),
        localized("Remove bookmark", "Quitar marcador"),
    ]
    .into_iter()
    .chain(ai_actions.iter().map(|action| action.label))
    .map(|label| rune::text::measure(label, &[], theme.ui(400.0), None).0)
    .fold(0.0_f32, f32::max);
    // Glyph, gap, the row's padding, the menu's padding and border.
    let width = (longest + 15.0 + 10.0 + 16.0 + 2.0 * padding + 2.0)
        .ceil()
        .clamp(theme::MENU_WIDTH, MENU_MAX_WIDTH);
    let x = if state.window_width > 0.0 {
        menu.x.min((state.window_width - width - 4.0).max(0.0))
    } else {
        menu.x
    };
    let mut menu_view = col()
        .key("notes-menu")
        .role("menu")
        .label(i18n::t(Msg::FileActions))
        .absolute(x, y)
        .w(width)
        .padding(padding)
        .radius(8.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, |state: &mut State, _: &mut Tx| {
            state.notes.menu = None;
        })
        .child(menu_row(
            theme,
            "notes-menu:new-note",
            i18n::t(Msg::NewNoteHere),
            &crate::icons::NEW_NOTE,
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
            &crate::icons::NEW_FOLDER,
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
            &crate::icons::CALENDAR,
            |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.open_daily_note(tx);
            },
        ))
        .child(el().h(1.0).w_full().my(divider_margin).fill(theme.border))
        .child(menu_row(
            theme,
            "notes-menu:rename",
            i18n::t(Msg::Rename),
            &crate::icons::PENCIL,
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
            &crate::icons::TRASH,
            move |state: &mut State, tx: &mut Tx| {
                state.notes.menu = None;
                state.notes.dialog = Some(Dialog::Delete {
                    target: delete_target.clone(),
                    is_dir: delete_is_dir,
                });
                tx.focus_when_shown("notes-dialog:cancel", true);
            },
        ));
    if let Some(bookmark) = bookmark {
        menu_view = menu_view.child(bookmark);
    }
    if !ai_actions.is_empty() {
        menu_view = menu_view.child(
            el().w_full()
                .h(1.0)
                .my(divider_margin)
                .fill(theme.border_subtle),
        );
        for action in ai_actions {
            let run = action.run;
            menu_view = menu_view.child(menu_row(
                theme,
                action.key,
                action.label,
                action.glyph,
                move |state, tx| (run)(state, tx),
            ));
        }
    }
    menu_view
}

/// The widest the file menu grows for a long label.
const MENU_MAX_WIDTH: f32 = 320.0;

fn menu_row(
    theme: &Theme,
    key: &str,
    label: &str,
    glyph: &'static rune::Icon,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let danger = key == "notes-menu:delete";
    let ink = if danger {
        theme.danger
    } else {
        theme.text_normal
    };
    row()
        .key(key)
        .role("menuitem")
        .label(label)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .w_full()
        .h(theme.menu_row_height())
        .px(8.0)
        .gap(10.0)
        .radius(theme::CONTROL_RADIUS)
        .items_center()
        .hover_fill(if danger {
            theme.danger.alpha(0.12)
        } else {
            theme.menu_hover()
        })
        .focus_fill(if danger {
            theme.danger.alpha(0.12)
        } else {
            theme.menu_hover()
        })
        .no_focus_ring()
        .press_fill(theme.item_active)
        .press_scale(0.98)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, tx))
        .child(
            rune::icon(glyph, 15.0)
                .color(if danger {
                    theme.danger
                } else {
                    theme.text_faint
                })
                .group_color(ink),
        )
        .child(
            text(label)
                .font(theme.ui(400.0))
                .color(ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help_when_truncated(label.to_owned()),
        )
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use crate::{State, commands, on_key, poll, view};

    pub struct TestVault(PathBuf);

    impl TestVault {
        pub fn new(files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "margen-library-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            for (name, source) in files {
                let file = path.join(name);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, source).unwrap();
            }
            Self(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }

        pub fn open(&self, path: &str) -> Runtime<State> {
            let mut state = State::open(vec![self.0.clone()], true);
            state.open_sync(path).unwrap();
            let mut rt = Runtime::new(state, view, (900.0, 700.0), Env::new(true, 1.0));
            rt.on_key = Some(on_key);
            rt.poll = Some(poll);
            rt.frame(0.0);
            rt
        }
    }

    impl Drop for TestVault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    pub fn press(rt: &mut Runtime<State>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }

    pub fn command(rt: &mut Runtime<State>, id: &str) {
        rt.update(|state, tx| {
            commands::run(state, id, tx);
        });
        rt.frame(0.0);
    }

    pub fn settle(rt: &mut Runtime<State>) {
        rt.update(|state, tx| state.notes_settle(tx));
        rt.frame(0.0);
    }

    pub fn await_bookmarks(rt: &mut Runtime<State>, count: usize) {
        rt.update(|state, tx| state.await_notes(tx, |state| state.bookmarks.len() == count));
        rt.frame(0.0);
    }
}

#[cfg(test)]
mod mention_tests {
    use super::test_support::{TestVault, settle};

    #[test]
    fn linking_unlinked_mention_rewrites_disk_updates_index_and_protects_dirty_tab() {
        let vault = TestVault::new(&[
            ("Rust.md", "# Rust\n"),
            ("Source.md", "Learning Rust every day.\n"),
        ]);
        let mut rt = vault.open("Source.md");
        settle(&mut rt);

        // Dirty buffer in an open Source.md tab must refuse the disk link mutation cleanly.
        rt.update(|state, tx| {
            let id = state.panes[0].tabs[0].id;
            state.panes[0].tabs[0].editor.text.insert(" draft");
            state.editor_changed(id, tx);
            state.open_path("Rust.md", true, tx);
            state.link_unlinked_mention("Source.md".to_owned(), 1, "Rust".to_owned());
        });
        assert!(rt.state.notice.is_some(), "dirty tab triggers notice");
        assert_eq!(
            std::fs::read_to_string(vault.path().join("Source.md")).unwrap(),
            "Learning Rust every day.\n"
        );

        let mut rt2 = vault.open("Rust.md");
        settle(&mut rt2);
        rt2.update(|state, tx| {
            state.link_unlinked_mention("Source.md".to_owned(), 1, "Rust".to_owned());
            state.notes_settle(tx);
        });
        rt2.frame(0.0);

        let disk = std::fs::read_to_string(vault.path().join("Source.md")).unwrap();
        assert_eq!(disk, "Learning [[Rust]] every day.\n");
        let rust_path = core_vault::VaultPath::new("Rust.md").unwrap();
        assert_eq!(rt2.state.index().backlinks(&rust_path).len(), 1);
    }
}
