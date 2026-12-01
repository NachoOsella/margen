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
        let candidate = if folder.is_empty() {
            format!("{name} (conflict {attempt}).md")
        } else {
            format!("{folder}/{name} (conflict {attempt}).md")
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

/// Keeps `content` when the note cannot be written in place: a conflict copy next to it, and
/// when that directory refuses writes too, a copy in the system temp directory. Returns where
/// the copy went.
pub fn save_draft_copy(root: &Path, path: &str, content: &str) -> Result<String, String> {
    save_conflict_copy(root, path, content).or_else(|first| {
        let name = path.replace('/', "_");
        let dir = std::env::temp_dir().join("margen-drafts");
        std::fs::create_dir_all(&dir).map_err(|error| format!("{first}; {error}"))?;
        for attempt in 1..=999 {
            let file = dir.join(format!("{}-{name} ({attempt})", std::process::id()));
            let created = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file);
            match created {
                Ok(mut handle) => {
                    use std::io::Write;
                    handle
                        .write_all(content.as_bytes())
                        .map_err(|error| error.to_string())?;
                    return Ok(file.display().to_string());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("{first}; {error}")),
            }
        }
        Err(first)
    })
}

#[derive(Clone, Default)]
pub struct Saver {
    inner: Arc<Mutex<SaverInner>>,
}

#[derive(Default)]
struct SaverInner {
    waker: Option<Waker>,
    messages: Vec<SaveMessage>,
    /// Index records parsed on the worker after a successful save, tagged with request and vault.
    notes: Vec<(u64, PathBuf, core_index::Note)>,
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
        let saver = self.clone();
        let (tab_id, request, epoch) = (job.tab_id, job.request, job.epoch);
        let path = job.path.clone();
        let error_path = path.clone();
        let result = task::spawn("margen-save", move || {
            let result = save_blocking(&root, &job);
            let parsed = if let SaveResult::Saved { content } = &result
                && let Ok(vault_path) = VaultPath::new(&path)
            {
                Some(core_index::Note::build(vault_path, content))
            } else {
                None
            };
            if let Some(note) = parsed {
                saver.deliver_note(request, root, note);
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

    /// The notes built since the last call, one per `(root, path)`: the one from the newest request.
    pub fn take_notes(&self) -> Vec<(u64, PathBuf, core_index::Note)> {
        let notes = std::mem::take(&mut self.inner.lock().unwrap().notes);
        let mut latest: Vec<(u64, PathBuf, core_index::Note)> = Vec::new();
        for (request, root, note) in notes {
            match latest
                .iter_mut()
                .find(|(_, other_root, other)| *other_root == root && other.path == note.path)
            {
                Some(slot) if slot.0 <= request => *slot = (request, root, note),
                Some(_) => {}
                None => latest.push((request, root, note)),
            }
        }
        latest
    }

    fn deliver_note(&self, request: u64, root: PathBuf, note: core_index::Note) {
        self.inner.lock().unwrap().notes.push((request, root, note));
    }

    pub fn take(&self) -> Vec<SaveMessage> {
        std::mem::take(&mut self.inner.lock().unwrap().messages)
    }

    fn deliver(&self, message: SaveMessage) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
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
