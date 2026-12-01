//! Atomic note saving with external-change detection.
//!
//! Saving runs on a task thread: the UI hands over the whole file, the exact bytes it last read
//! or wrote, and gets back either the saved content or a conflict. `Storage::replace_if` verifies
//! those bytes atomically, so an external edit, a second pane or a replaced file is never
//! overwritten; the displaced bytes stay either in place or in the vault's trash.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultError, VaultPath};
use rune::Waker;
use rune::task;

use crate::vault::block_on;

/// One note write: the full file content, including the untouched frontmatter.
pub struct SaveJob {
    pub tab_id: u64,
    pub request: u64,
    /// The editor epoch at capture time; a different epoch means the editor was reset and the
    /// result is stale.
    pub epoch: u64,
    pub path: String,
    pub content: String,
    /// The bytes this edit is based on, compared by `replace_if`.
    pub expected: String,
}

pub enum SaveResult {
    Saved { content: String },
    Conflict,
    Failed(String),
}

pub struct SaveMessage {
    pub tab_id: u64,
    pub request: u64,
    pub epoch: u64,
    pub path: String,
    pub result: SaveResult,
}

/// Writes `job` on the calling thread, which is the caller's responsibility to keep off the UI
/// thread. Returns [`SaveResult::Conflict`] when the file no longer holds `expected`; the bytes
/// found there are preserved by `replace_if`.
pub fn save_blocking(root: &Path, job: &SaveJob) -> SaveResult {
    let fs = match LocalFs::open(root) {
        Ok(fs) => fs,
        Err(error) => return SaveResult::Failed(format!("{}: {error}", root.display())),
    };
    let path = match VaultPath::new(&job.path) {
        Ok(path) => path,
        Err(error) => return SaveResult::Failed(error.to_string()),
    };
    match block_on(fs.replace_if(&path, job.expected.as_bytes(), job.content.as_bytes())) {
        Ok(ReplaceOutcome::Replaced) => SaveResult::Saved {
            content: job.content.clone(),
        },
        Ok(ReplaceOutcome::Changed) => SaveResult::Conflict,
        Err(error) => SaveResult::Failed(error.to_string()),
    }
}

/// The longest file name the platforms Margen runs on accept.
const NAME_MAX: usize = 255;

/// `name` cut to at most `max` bytes on a character boundary.
fn fit(name: &str, max: usize) -> &str {
    let mut end = name.len().min(max);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

/// Writes a conflict copy next to the note, so a buffer that cannot be saved over an external
/// edit is still preserved. Returns the copy's vault path.
pub fn save_conflict_copy(root: &Path, path: &str, content: &str) -> Result<String, String> {
    let fs = LocalFs::open(root).map_err(|error| error.to_string())?;
    let original = VaultPath::new(path).map_err(|error| error.to_string())?;
    let folder = original.parent().unwrap_or("").to_owned();
    let name = original
        .file_name()
        .strip_suffix(".md")
        .unwrap_or(original.file_name())
        .to_owned();
    for attempt in 1..=999 {
        let suffix = format!(" (conflict {attempt}).md");
        let name = format!("{}{suffix}", fit(&name, NAME_MAX - suffix.len()));
        let candidate = if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
        let candidate = VaultPath::new(&candidate).map_err(|error| error.to_string())?;
        match block_on(fs.create_new(&candidate, content.as_bytes())) {
            Ok(()) => return Ok(candidate.as_str().to_owned()),
            Err(VaultError::AlreadyExists { .. }) => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("no free conflict name".to_owned())
}

/// Where draft copies go when the vault refuses them: a per-user state directory first
/// (`$XDG_STATE_HOME` or `~/.local/state`), then the vault's own `.app/local`. Never a shared
/// directory such as `/tmp`.
pub fn default_draft_dirs(root: &Path) -> Vec<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut dirs = Vec::new();
    if let Some(state) = absolute("XDG_STATE_HOME") {
        dirs.push(state.join("margen/drafts"));
    } else if let Some(home) = absolute("HOME") {
        dirs.push(home.join(".local/state/margen/drafts"));
    }
    dirs.push(root.join(".app/local/drafts"));
    dirs
}

/// Keeps `content` when the note cannot be written in place: a conflict copy next to it, and
/// when that directory refuses writes too, a private copy in the first of `dirs` that accepts
/// one. Returns where the copy went.
pub fn save_draft_copy(
    root: &Path,
    path: &str,
    content: &str,
    dirs: &[PathBuf],
) -> Result<String, String> {
    let mut errors = match save_conflict_copy(root, path, content) {
        Ok(copy) => return Ok(copy),
        Err(error) => vec![error],
    };
    for dir in dirs {
        match write_private_copy(dir, path, content) {
            Ok(copy) => return Ok(copy),
            Err(error) => errors.push(error),
        }
    }
    Err(errors.join("; "))
}

/// Writes `content` to a new file in `dir`, which only the current user can read: the directory
/// is 0700 and the file 0600 and created exclusively under a unique name.
pub(crate) fn write_private_copy(dir: &Path, path: &str, content: &str) -> Result<String, String> {
    use std::io::Write;
    create_private_dir(dir)?;
    let stem = fit(&path.replace(['/', '\\'], "_"), 120).to_owned();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    for attempt in 1..=999 {
        let file = dir.join(format!(
            "{stem}-{}-{nanos}-{attempt}.md",
            std::process::id()
        ));
        match open_private(&file) {
            Ok(mut handle) => {
                handle
                    .write_all(content.as_bytes())
                    .and_then(|()| handle.sync_all())
                    .map_err(|error| format!("{}: {error}", file.display()))?;
                return Ok(file.display().to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(format!("{}: {error}", file.display())),
        }
    }
    Err("no free draft name".to_owned())
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let describe = |error: std::io::Error| format!("{}: {error}", dir.display());
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(describe)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(describe)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))
}

#[cfg(unix)]
fn open_private(file: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
}

#[cfg(not(unix))]
fn open_private(file: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(file)
}

/// An index record a save worker parsed, tagged with what wrote it so the UI can tell a stale
/// record from a current one.
pub struct BuiltNote {
    /// The save request; requests are numbered in the order they start.
    pub request: u64,
    /// The vault the note was written to.
    pub root: PathBuf,
    pub note: core_index::Note,
}

#[derive(Clone, Default)]
pub struct Saver {
    inner: Arc<Mutex<SaverInner>>,
}

#[derive(Default)]
struct SaverInner {
    waker: Option<Waker>,
    messages: Vec<SaveMessage>,
    /// Index records parsed on the worker after a successful save.
    notes: Vec<BuiltNote>,
    /// Requests whose worker has not answered yet, with their note path. An entry stays until
    /// the worker delivers, however long that takes, so nothing starts a competing write and a
    /// quit knows to wait for it.
    running: Vec<(u64, String)>,
}

impl Saver {
    pub fn set_waker(&self, waker: Waker) {
        let pending = {
            let mut inner = self.inner.lock().unwrap();
            inner.waker = Some(waker);
            !inner.messages.is_empty()
        };
        if pending {
            self.wake();
        }
    }

    pub fn start(&self, root: PathBuf, job: SaveJob) {
        self.inner
            .lock()
            .unwrap()
            .running
            .push((job.request, job.path.clone()));
        let saver = self.clone();
        let (tab_id, request, epoch) = (job.tab_id, job.request, job.epoch);
        let path = job.path.clone();
        let error_path = path.clone();
        let result = task::spawn("margen-save", move || {
            let result = save_blocking(&root, &job);
            if let SaveResult::Saved { content } = &result
                && let Ok(vault_path) = VaultPath::new(&path)
            {
                saver.deliver_note(BuiltNote {
                    request,
                    root,
                    note: core_index::Note::build(vault_path, content),
                });
            }
            saver.deliver(SaveMessage {
                tab_id,
                request,
                epoch,
                path,
                result,
            });
        });
        if let Err(error) = result {
            self.deliver(SaveMessage {
                tab_id,
                request,
                epoch,
                path: error_path,
                result: SaveResult::Failed(error.to_string()),
            });
        }
    }

    /// The notes built since the last call, one per vault and path: the one from the newest
    /// request, whatever order the workers finished in.
    pub fn take_notes(&self) -> Vec<BuiltNote> {
        let notes = std::mem::take(&mut self.inner.lock().unwrap().notes);
        let mut latest: Vec<BuiltNote> = Vec::new();
        for built in notes {
            let slot = latest
                .iter_mut()
                .find(|other| other.root == built.root && other.note.path == built.note.path);
            match slot {
                Some(slot) if slot.request <= built.request => *slot = built,
                Some(_) => {}
                None => latest.push(built),
            }
        }
        latest
    }

    pub(crate) fn deliver_note(&self, built: BuiltNote) {
        self.inner.lock().unwrap().notes.push(built);
    }

    pub fn take(&self) -> Vec<SaveMessage> {
        std::mem::take(&mut self.inner.lock().unwrap().messages)
    }

    /// Takes only the messages `wanted` accepts and leaves the rest for the next poll.
    pub fn take_where(&self, wanted: impl Fn(&SaveMessage) -> bool) -> Vec<SaveMessage> {
        let mut inner = self.inner.lock().unwrap();
        let (taken, kept) = std::mem::take(&mut inner.messages)
            .into_iter()
            .partition(|message| wanted(message));
        inner.messages = kept;
        taken
    }

    /// Whether a worker for `path` is still running.
    pub fn busy(&self, path: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .running
            .iter()
            .any(|(_, running)| running == path)
    }

    /// Registers a worker that is still running, as `start` does, without spawning one.
    #[cfg(test)]
    pub(crate) fn track(&self, request: u64, path: &str) {
        self.inner
            .lock()
            .unwrap()
            .running
            .push((request, path.to_owned()));
    }

    /// Whether a worker for any note in `paths` is still running.
    pub fn running_any(&self, paths: &[String]) -> bool {
        self.inner
            .lock()
            .unwrap()
            .running
            .iter()
            .any(|(_, path)| paths.contains(path))
    }

    pub(crate) fn deliver(&self, message: SaveMessage) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            inner
                .running
                .retain(|(request, _)| *request != message.request);
            inner.messages.push(message);
            inner.waker.clone()
        };
        if let Some(waker) = waker {
            waker();
        }
    }

    fn wake(&self) {
        let waker = self.inner.lock().unwrap().waker.clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}
