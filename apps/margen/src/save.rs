//! Atomic note saving with external-change detection.
//!
//! Saving runs on a task thread: the UI hands over the whole file, the hash of the content it
//! last read or wrote, and gets back either the saved hash or a conflict. A file that changed on
//! disk since the app loaded it is never overwritten.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_vault::{LocalFs, Storage, VaultError, VaultPath};
use rune::Waker;
use rune::task;

use crate::vault::block_on;

/// A stable 64-bit fingerprint of note bytes, for the conflict check.
pub fn content_hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.as_bytes().hash(&mut hasher);
    hasher.finish()
}

/// One note write: the full file content, including the untouched frontmatter.
pub struct SaveJob {
    pub tab_id: u64,
    pub request: u64,
    /// Editor revision at capture time; a newer revision keeps the tab dirty.
    pub revision: u64,
    pub path: String,
    pub content: String,
    pub expected: u64,
}

pub enum SaveResult {
    Saved { hash: u64, content: String },
    Conflict,
    Failed(String),
}

pub struct SaveMessage {
    pub tab_id: u64,
    pub request: u64,
    pub revision: u64,
    pub path: String,
    pub result: SaveResult,
}

/// Writes `job` on the calling thread, which is the caller's responsibility to keep off the UI
/// thread. Returns [`SaveResult::Conflict`] when the file on disk no longer has `expected`.
pub fn save_blocking(root: &Path, job: &SaveJob) -> SaveResult {
    let fs = match LocalFs::open(root) {
        Ok(fs) => fs,
        Err(error) => return SaveResult::Failed(format!("{}: {error}", root.display())),
    };
    let path = match VaultPath::new(&job.path) {
        Ok(path) => path,
        Err(error) => return SaveResult::Failed(error.to_string()),
    };
    let current = match block_on(fs.read_to_string(&path)) {
        Ok(source) => Some(source),
        Err(VaultError::NotFound { .. }) => None,
        Err(error) => return SaveResult::Failed(error.to_string()),
    };
    match current {
        Some(source) if content_hash(&source) == job.expected => {}
        Some(_) | None => return SaveResult::Conflict,
    }
    match block_on(fs.write_atomic(&path, job.content.as_bytes())) {
        Ok(()) => SaveResult::Saved {
            hash: content_hash(&job.content),
            content: job.content.clone(),
        },
        Err(error) => SaveResult::Failed(error.to_string()),
    }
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
        let (tab_id, request, revision) = (job.tab_id, job.request, job.revision);
        let path = job.path.clone();
        let error_path = path.clone();
        let result = task::spawn("margen-save", move || {
            let result = save_blocking(&root, &job);
            saver.deliver(SaveMessage {
                tab_id,
                request,
                revision,
                path,
                result,
            });
        });
        if let Err(error) = result {
            self.deliver(SaveMessage {
                tab_id,
                request,
                revision,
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
