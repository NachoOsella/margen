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

#[derive(Clone, Default)]
pub struct Saver {
    inner: Arc<Mutex<SaverInner>>,
}

#[derive(Default)]
struct SaverInner {
    waker: Option<Waker>,
    messages: Vec<SaveMessage>,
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
