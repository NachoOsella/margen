//! The native file watcher for the vault, built on [`notify`].
//!
//! The watcher is desktop-only and lives behind `cfg(not(target_arch = "wasm32"))`. It watches the
//! vault folder recursively, ignores hidden entries (`.app/`, `.trash/`, `.git/` and every other
//! dot-prefixed name, which [`core_vault::Storage`] never lists) and temporary save files, and
//! reports one debounced batch of [`Change`]s.
//!
//! Atomic saves write a temporary file and rename it over the note. The temporary file never
//! reaches a batch, so a save becomes a single [`Change::Modified`], or [`Change::Created`] for a
//! new note. A rename is paired with its source and reported as [`Change::Renamed`], folder renames
//! included; the workspace applies the whole batch in one call. New folders are tracked but not
//! reported: their files arrive as creation events, and an empty folder needs no index work.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use core_vault::VaultPath;
use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{Event, RecursiveMode, Watcher as NotifyWatcher};

use crate::Change;

/// Suffix of temporary files editors and atomic saves write before renaming them into place.
const TEMP_SUFFIX: &str = ".tmp";

/// How the watcher groups filesystem events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchOptions {
    /// How long the vault must stay quiet before the pending changes are reported.
    ///
    /// Editors write a note in several steps; a longer window folds them into one batch.
    pub debounce: Duration,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(300),
        }
    }
}

/// A running vault watcher.
///
/// Dropping it stops the background thread. The thread stops within one debounce window.
pub struct Watcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching `root` recursively.
    ///
    /// The returned channel receives non-empty batches of changes. The receiver can be polled with
    /// [`Receiver::recv_timeout`] or moved to the UI thread. Backend errors from `notify` are
    /// dropped; a caller that needs to recover rebuilds the workspace from the storage.
    ///
    /// # Errors
    ///
    /// Fails when the folder cannot be resolved, is not a folder, or the platform watcher cannot
    /// watch it.
    pub fn spawn(
        root: &Path,
        options: WatchOptions,
    ) -> notify::Result<(Self, Receiver<Vec<Change>>)> {
        let root = root.canonicalize().map_err(notify::Error::io)?;
        if !root.is_dir() {
            return Err(notify::Error::generic(
                "the watched vault root is not a folder",
            ));
        }

        let (event_sender, event_receiver) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = event_sender.send(event);
        })?;
        watcher.watch(&root, RecursiveMode::Recursive)?;

        let known = snapshot(&root);
        let (change_sender, change_receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("margen-watch".to_owned())
            .spawn(move || {
                // The platform watcher stops delivering events once dropped, so the thread owns it.
                let _watcher = watcher;
                let mut pending = Pending::default();
                let mut known = known;
                loop {
                    match event_receiver.recv_timeout(options.debounce) {
                        Ok(Ok(event)) => pending.record(event, &root),
                        Ok(Err(_)) => {}
                        Err(RecvTimeoutError::Timeout) => {
                            if flush(&mut pending, &mut known, &root, &change_sender).is_err() {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            let _ = flush(&mut pending, &mut known, &root, &change_sender);
                            break;
                        }
                    }
                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                }
            })
            .map_err(notify::Error::io)?;

        Ok((
            Self {
                stop,
                thread: Some(thread),
            },
            change_receiver,
        ))
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Events collected since the last quiet period.
#[derive(Default)]
struct Pending {
    /// Paths whose final state decides between created, modified and deleted.
    touched: BTreeSet<PathBuf>,
    /// Rename sources waiting for a destination, for backends without a rename tracker.
    sources: VecDeque<PathBuf>,
    /// Rename sources keyed by the backend's tracker, so unrelated moves never pair up.
    tracked_sources: BTreeMap<usize, VecDeque<PathBuf>>,
    /// Paired rename source and destination.
    pairs: Vec<(PathBuf, PathBuf)>,
}

impl Pending {
    fn record(&mut self, event: Event, root: &Path) {
        let tracker = event.tracker();
        let paths: Vec<PathBuf> = event
            .paths
            .into_iter()
            .filter(|path| is_relevant(path, root))
            .collect();
        if paths.is_empty() {
            return;
        }

        match event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if let [from, to] = paths.as_slice() {
                    self.pairs.push((from.clone(), to.clone()));
                } else {
                    self.touched.extend(paths);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                for path in paths {
                    match tracker {
                        Some(tracker) => self
                            .tracked_sources
                            .entry(tracker)
                            .or_default()
                            .push_back(path),
                        None => self.sources.push_back(path),
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                for path in paths {
                    let source = match tracker {
                        Some(tracker) => self
                            .tracked_sources
                            .get_mut(&tracker)
                            .and_then(VecDeque::pop_front),
                        None => self.sources.pop_front(),
                    };
                    match source {
                        Some(source) => self.pairs.push((source, path)),
                        None => {
                            self.touched.insert(path);
                        }
                    }
                }
            }
            EventKind::Create(_)
            | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Any | ModifyKind::Other)
            | EventKind::Modify(ModifyKind::Data(_))
            | EventKind::Modify(ModifyKind::Name(_))
            | EventKind::Any
            | EventKind::Other => self.touched.extend(paths),
            // Permissions and timestamps do not change what a note says; access events are noise.
            EventKind::Modify(ModifyKind::Metadata(_)) | EventKind::Access(_) => {}
        }
    }
}

/// Reports the pending changes, then clears the batch.
fn flush(
    pending: &mut Pending,
    known: &mut BTreeSet<PathBuf>,
    root: &Path,
    sender: &Sender<Vec<Change>>,
) -> Result<(), ()> {
    let mut changes = Vec::new();
    let mut endpoints = BTreeSet::new();

    for (from, to) in std::mem::take(&mut pending.pairs) {
        // A move is a source that is gone and a destination that exists. Anything else (a
        // replace or a copy) is decided by the paths themselves below.
        let moved = fs::symlink_metadata(&from).is_err() && fs::symlink_metadata(&to).is_ok();
        match (moved, to_vault_path(&from, root), to_vault_path(&to, root)) {
            (true, Some(from_path), Some(to_path)) => {
                move_known(known, &from, &to);
                changes.push(Change::Renamed {
                    from: from_path,
                    to: to_path,
                });
                endpoints.insert(from);
                endpoints.insert(to);
            }
            _ => {
                pending.touched.insert(from);
                pending.touched.insert(to);
            }
        }
    }
    pending.touched.extend(std::mem::take(&mut pending.sources));
    for (_, sources) in std::mem::take(&mut pending.tracked_sources) {
        pending.touched.extend(sources);
    }

    for path in std::mem::take(&mut pending.touched) {
        if endpoints.contains(&path) {
            continue;
        }
        let Some(vault_path) = to_vault_path(&path, root) else {
            continue;
        };
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                known.insert(path.clone());
            }
            Ok(metadata) if metadata.is_file() => {
                let created = known.insert(path.clone());
                changes.push(if created {
                    Change::Created(vault_path)
                } else {
                    Change::Modified(vault_path)
                });
            }
            _ => {
                if known.remove(&path) {
                    forget_known(known, &path);
                    changes.push(Change::Deleted(vault_path));
                }
            }
        }
    }

    if changes.is_empty() {
        return Ok(());
    }
    sender.send(changes).map_err(|_| ())
}

/// Whether an event path belongs to something the watcher reports.
fn is_relevant(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(is_visible)
}

/// Whether a vault-relative path is a visible, non-temporary entry.
fn is_visible(relative: &Path) -> bool {
    for component in relative.components() {
        match component {
            Component::Normal(name) if !name.to_string_lossy().starts_with('.') => {}
            _ => return false,
        }
    }
    !relative
        .file_name()
        .is_some_and(|name| name.to_string_lossy().to_lowercase().ends_with(TEMP_SUFFIX))
}

/// Converts an absolute event path into a vault path.
fn to_vault_path(path: &Path, root: &Path) -> Option<VaultPath> {
    let relative = path.strip_prefix(root).ok()?;
    let mut name = String::new();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        if !name.is_empty() {
            name.push('/');
        }
        name.push_str(part.to_str()?);
    }
    VaultPath::new(&name).ok()
}

/// The entries that existed, or were reported, before the current batch.
fn snapshot(root: &Path) -> BTreeSet<PathBuf> {
    let mut known = BTreeSet::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.strip_prefix(root).is_ok_and(is_visible) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                folders.push(path.clone());
                known.insert(path);
            } else if kind.is_file() {
                known.insert(path);
            }
        }
    }
    known
}

/// Re-bases the known paths below a moved folder.
fn move_known(known: &mut BTreeSet<PathBuf>, from: &Path, to: &Path) {
    let moved: Vec<PathBuf> = known
        .iter()
        .filter(|path| path.starts_with(from))
        .cloned()
        .collect();
    for path in moved {
        known.remove(&path);
        if let Ok(rest) = path.strip_prefix(from) {
            known.insert(to.join(rest));
        }
    }
}

/// Forgets the known paths below a removed folder.
fn forget_known(known: &mut BTreeSet<PathBuf>, path: &Path) {
    let removed: Vec<PathBuf> = known
        .iter()
        .filter(|known| known.as_path() != path && known.starts_with(path))
        .cloned()
        .collect();
    for entry in removed {
        known.remove(&entry);
    }
}
