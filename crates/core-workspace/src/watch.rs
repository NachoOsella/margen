//! The native file watcher for the vault, built on [`notify`].
//!
//! The watcher is desktop-only and lives behind `cfg(not(target_arch = "wasm32"))`. It watches the
//! vault folder recursively, ignores hidden entries (`.app/`, `.trash/`, `.git/` and every other
//! dot-prefixed name, which [`core_vault::Storage`] never lists) and temporary save files, and
//! reports debounced batches of [`Change`]s.
//!
//! Atomic saves write a temporary file and rename it over the note. The temporary file never
//! reaches a batch, so a save becomes a single [`Change::Modified`], or [`Change::Created`] for a
//! new note. A rename is paired with its source through the backend's tracker, so unrelated moves
//! never pair up; folder renames are included. A backend error or a lost-event notification asks
//! the workspace for a full rescan. A new folder is walked so a populated directory moved into
//! the vault reports every file inside it.
//!
//! A batch waits for the vault to go quiet, but never longer than
//! [`WatchOptions::max_batch_latency`], so continuous writes still reach the index.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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
    /// The longest a batch waits while events keep arriving.
    ///
    /// A continuous stream of writes would otherwise postpone the batch until the vault is quiet.
    pub max_batch_latency: Duration,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(300),
            max_batch_latency: Duration::from_millis(500),
        }
    }
}

/// A running vault watcher.
///
/// Dropping it stops the background thread. The thread stops within one batch wait.
pub struct Watcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching `root` recursively.
    ///
    /// The returned channel receives non-empty batches of changes. The receiver can be polled with
    /// [`Receiver::recv_timeout`] or moved to the UI thread. Backend errors are reported as
    /// [`Change::Rescan`] in the next batch, because events may have been lost.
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
                let mut deadline: Option<Instant> = None;

                loop {
                    let wait = deadline.map_or(options.debounce, |deadline| {
                        deadline
                            .saturating_duration_since(Instant::now())
                            .min(options.debounce)
                    });
                    match event_receiver.recv_timeout(wait) {
                        Ok(Ok(event)) => {
                            pending.record(event, &root);
                            if deadline.is_none() {
                                deadline = Some(Instant::now() + options.max_batch_latency);
                            }
                        }
                        Ok(Err(_)) => {
                            // Events may have been lost; the next batch asks for a full rescan.
                            pending.rescan = true;
                            if deadline.is_none() {
                                deadline = Some(Instant::now() + options.max_batch_latency);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if flush(&mut pending, &mut known, &root, &change_sender).is_err() {
                                break;
                            }
                            deadline = None;
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            // The backend stopped delivering events; the last batch asks for a
                            // full rescan so the workspace does not stay stale.
                            pending.rescan = true;
                            let _ = flush(&mut pending, &mut known, &root, &change_sender);
                            break;
                        }
                    }

                    if thread_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                        if flush(&mut pending, &mut known, &root, &change_sender).is_err() {
                            break;
                        }
                        deadline = None;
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

/// Events collected since the last batch.
#[derive(Default)]
struct Pending {
    /// Paths whose final state decides between created, modified and deleted.
    touched: BTreeSet<PathBuf>,
    /// Rename sources keyed by the backend's tracker, so unrelated moves never pair up.
    tracked_sources: BTreeMap<usize, VecDeque<PathBuf>>,
    /// Paired rename source and destination, deduplicated.
    pairs: BTreeSet<(PathBuf, PathBuf)>,
    /// A backend error means events may be missing; ask the workspace to relist.
    rescan: bool,
}

impl Pending {
    fn record(&mut self, event: Event, root: &Path) {
        // Some backends flag the event itself when events may have been lost, even without an
        // error or a path.
        if event.need_rescan() {
            self.rescan = true;
        }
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
                    self.pairs.insert((from.clone(), to.clone()));
                } else {
                    self.touched.extend(paths);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => match tracker {
                Some(tracker) => {
                    self.tracked_sources
                        .entry(tracker)
                        .or_default()
                        .extend(paths);
                }
                // Without a tracker there is no honest way to pair the halves; let the final
                // state of the path decide between deleted and created.
                None => self.touched.extend(paths),
            },
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                for path in paths {
                    let source = tracker.and_then(|tracker| {
                        self.tracked_sources
                            .get_mut(&tracker)
                            .and_then(VecDeque::pop_front)
                    });
                    match source {
                        Some(source) => {
                            self.pairs.insert((source, path));
                        }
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
    for (_, sources) in std::mem::take(&mut pending.tracked_sources) {
        pending.touched.extend(sources);
    }

    let mut walked = BTreeSet::new();
    for path in std::mem::take(&mut pending.touched) {
        if endpoints.contains(&path) || walked.contains(&path) {
            continue;
        }
        let Some(vault_path) = to_vault_path(&path, root) else {
            continue;
        };
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                if known.insert(path.clone()) {
                    walk_created(&path, root, known, &mut changes, &mut walked);
                }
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

    if pending.rescan {
        pending.rescan = false;
        changes.push(Change::Rescan);
    }

    if changes.is_empty() {
        return Ok(());
    }
    sender.send(changes).map_err(|_| ())
}

/// Reports the files below a folder that appeared with contents already inside it.
fn walk_created(
    folder: &Path,
    root: &Path,
    known: &mut BTreeSet<PathBuf>,
    changes: &mut Vec<Change>,
    walked: &mut BTreeSet<PathBuf>,
) {
    let mut folders = vec![folder.to_path_buf()];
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
                known.insert(path.clone());
                folders.push(path);
            } else if kind.is_file() && known.insert(path.clone()) {
                if let Some(vault_path) = to_vault_path(&path, root) {
                    changes.push(Change::Created(vault_path));
                }
                walked.insert(path);
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use tempfile::TempDir;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    #[test]
    fn duplicate_rename_pairs_are_reported_once() {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        fs::write(root.join("New.md"), "x").unwrap();
        let mut known = snapshot(root);
        let mut pending = Pending::default();
        let from = root.join("Old.md");
        let to = root.join("New.md");
        pending.pairs.insert((from.clone(), to.clone()));
        pending.pairs.insert((from, to));

        let (sender, receiver) = mpsc::channel();
        flush(&mut pending, &mut known, root, &sender).unwrap();

        assert_eq!(
            receiver.try_recv().unwrap(),
            vec![Change::Renamed {
                from: path("Old.md"),
                to: path("New.md")
            }]
        );
    }

    #[test]
    fn a_rescan_flag_event_asks_for_a_rescan() {
        let directory = TempDir::new().unwrap();
        let mut pending = Pending::default();
        pending.record(
            Event::new(EventKind::Any).set_flag(notify::event::Flag::Rescan),
            directory.path(),
        );

        let mut known = BTreeSet::new();
        let (sender, receiver) = mpsc::channel();
        flush(&mut pending, &mut known, directory.path(), &sender).unwrap();

        assert_eq!(receiver.try_recv().unwrap(), vec![Change::Rescan]);
    }

    #[test]
    fn a_backend_error_asks_for_a_rescan() {
        let directory = TempDir::new().unwrap();
        let mut known = BTreeSet::new();
        let mut pending = Pending {
            rescan: true,
            ..Default::default()
        };

        let (sender, receiver) = mpsc::channel();
        flush(&mut pending, &mut known, directory.path(), &sender).unwrap();

        assert_eq!(receiver.try_recv().unwrap(), vec![Change::Rescan]);
    }

    #[test]
    fn a_new_folder_with_contents_reports_each_file() {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        let imported = root.join("Imported");
        fs::create_dir_all(imported.join("Sub")).unwrap();
        fs::write(imported.join("One.md"), "one").unwrap();
        fs::write(imported.join("Sub/Two.md"), "two").unwrap();
        fs::write(imported.join(".hidden"), "hidden").unwrap();
        let mut known = BTreeSet::new();
        let mut pending = Pending {
            touched: BTreeSet::from([imported.clone()]),
            ..Default::default()
        };

        let (sender, receiver) = mpsc::channel();
        flush(&mut pending, &mut known, root, &sender).unwrap();

        let mut created: Vec<String> = receiver
            .try_recv()
            .unwrap()
            .into_iter()
            .map(|change| match change {
                Change::Created(path) => path.as_str().to_owned(),
                other => panic!("unexpected change: {other:?}"),
            })
            .collect();
        created.sort();
        assert_eq!(created, ["Imported/One.md", "Imported/Sub/Two.md"]);
    }
}
