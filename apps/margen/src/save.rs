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

/// A folder for recovery copies: `relative` below `base`. `base` must exist and belong to the
/// current user; every folder from there down is created or opened without following a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftDir {
    pub base: PathBuf,
    pub relative: PathBuf,
}

impl DraftDir {
    pub fn new(base: impl Into<PathBuf>, relative: impl Into<PathBuf>) -> Self {
        Self {
            base: base.into(),
            relative: relative.into(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.base.join(&self.relative)
    }
}

/// Where draft copies go when the vault refuses them: the per-user state folder first
/// (`$XDG_STATE_HOME` or `~/.local/state`), then the vault's own `.app/local`. A base that is
/// shared (`/tmp`, anything writable by others or owned by someone else) is refused when the
/// copy is written. Off Unix the private state folder cannot be verified and is skipped; the
/// vault copy has the same access as the note itself.
pub fn default_draft_dirs(root: &Path) -> Vec<DraftDir> {
    let mut dirs = Vec::new();
    #[cfg(unix)]
    {
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        if let Some(state) = absolute("XDG_STATE_HOME") {
            dirs.push(DraftDir::new(state, "margen/drafts"));
        } else if let Some(home) = absolute("HOME") {
            dirs.push(DraftDir::new(home, ".local/state/margen/drafts"));
        }
    }
    dirs.push(DraftDir::new(root, ".app/local/drafts"));
    dirs
}

/// Keeps `content` when the note cannot be written in place: a conflict copy next to it, and
/// when that directory refuses writes too, a private copy in the first of `dirs` that accepts
/// one. Returns where the copy went.
pub fn save_draft_copy(
    root: &Path,
    path: &str,
    content: &str,
    dirs: &[DraftDir],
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

/// Writes `content` to a new file in `dir` that only the current user can read: the folder is
/// 0700 and the file 0600, created exclusively under a unique name. Both the file and its folder
/// entry are synced before this returns, so the copy survives a crash.
pub(crate) fn write_private_copy(
    dir: &DraftDir,
    path: &str,
    content: &str,
) -> Result<String, String> {
    let folder =
        private::Folder::open(dir).map_err(|error| format!("{}: {error}", dir.path().display()))?;
    let stem = fit(&path.replace(['/', '\\'], "_"), 120).to_owned();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    for attempt in 1..=999 {
        let name = format!("{stem}-{}-{nanos}-{attempt}.md", std::process::id());
        let file = dir.path().join(&name);
        let describe = |error: std::io::Error| format!("{}: {error}", file.display());
        match folder.write_new(&name, content.as_bytes()) {
            Ok(()) => {
                folder.sync().map_err(describe)?;
                return Ok(file.display().to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(describe(error)),
        }
    }
    Err("no free draft name".to_owned())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod private {
    use std::fs::File;
    use std::io::{self, Write};
    use std::os::fd::OwnedFd;
    use std::path::Component;

    use rustix::fs::{CWD, Mode, OFlags, fchmod, fstat, fsync, mkdirat, openat};

    use super::DraftDir;

    const FOLDER: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    /// A recovery folder held open, so no component can be swapped for a link after the check.
    pub(super) struct Folder {
        fd: OwnedFd,
    }

    impl Folder {
        pub(super) fn open(dir: &DraftDir) -> io::Result<Self> {
            // The base is resolved once (macOS keeps home folders behind `/var` links, for
            // example); everything below it is opened without following links.
            let base = dir.base.canonicalize()?;
            let mut fd = openat(CWD, &base, FOLDER, Mode::empty())?;
            check_private(&fd)?;
            for component in dir.relative.components() {
                let Component::Normal(name) = component else {
                    return Err(io::ErrorKind::InvalidInput.into());
                };
                match mkdirat(&fd, name, Mode::from_bits_truncate(0o700)) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(errno) => return Err(errno.into()),
                }
                fd = openat(&fd, name, FOLDER, Mode::empty()).map_err(|errno| {
                    if errno == rustix::io::Errno::LOOP || errno == rustix::io::Errno::NOTDIR {
                        io::Error::other("not a plain folder")
                    } else {
                        errno.into()
                    }
                })?;
                check_private(&fd)?;
            }
            fchmod(&fd, Mode::from_bits_truncate(0o700))?;
            Ok(Self { fd })
        }

        pub(super) fn write_new(&self, name: &str, contents: &[u8]) -> io::Result<()> {
            let fd = openat(
                &self.fd,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_bits_truncate(0o600),
            )?;
            let mut file = File::from(fd);
            file.write_all(contents)?;
            file.sync_all()
        }

        pub(super) fn sync(&self) -> io::Result<()> {
            Ok(fsync(&self.fd)?)
        }
    }

    /// Owned by the current user and writable by no one else, so nobody else can rename or
    /// replace what is inside.
    fn check_private(fd: &OwnedFd) -> io::Result<()> {
        let stat = fstat(fd)?;
        if stat.st_uid != rustix::process::geteuid().as_raw() {
            return Err(io::Error::other("the folder belongs to another user"));
        }
        if stat.st_mode as u32 & 0o1022 != 0 {
            return Err(io::Error::other("the folder is shared with other users"));
        }
        Ok(())
    }
}

/// Without no-follow folder handles: each component is checked before use, which narrows but
/// does not close a swap race, and access control is the folder's own (the vault's, for the
/// only folder offered here).
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod private {
    use std::fs::{self, OpenOptions};
    use std::io::{self, Write};
    use std::path::{Component, PathBuf};

    use super::DraftDir;

    pub(super) struct Folder {
        path: PathBuf,
    }

    impl Folder {
        pub(super) fn open(dir: &DraftDir) -> io::Result<Self> {
            let mut path = dir.base.canonicalize()?;
            for component in dir.relative.components() {
                let Component::Normal(name) = component else {
                    return Err(io::ErrorKind::InvalidInput.into());
                };
                path.push(name);
                match fs::create_dir(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
                if !fs::symlink_metadata(&path)?.is_dir() {
                    return Err(io::Error::other("not a plain folder"));
                }
            }
            Ok(Self { path })
        }

        pub(super) fn write_new(&self, name: &str, contents: &[u8]) -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))?;
            file.write_all(contents)?;
            file.sync_all()
        }

        pub(super) fn sync(&self) -> io::Result<()> {
            Ok(())
        }
    }
}

/// An index record a save worker parsed, tagged with what wrote it so the UI can tell a stale
/// record from a current one.
pub struct BuiltNote {
    /// The save request; requests are numbered in the order they start.
    pub request: u64,
    /// The index rebuild the window had installed when the save started.
    pub index_epoch: u64,
    /// The bytes the save replaced.
    pub replaced: String,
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

    /// Starts `job` on a worker. `index_epoch` names the index rebuild installed now, so a
    /// rebuild that lands before the parsed note is delivered can tell which one is newer.
    pub fn start(&self, root: PathBuf, job: SaveJob, index_epoch: u64) {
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
                    index_epoch,
                    replaced: job.expected.clone(),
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
