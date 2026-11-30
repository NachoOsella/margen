//! Test helpers: an in-memory vault and a minimal futures executor.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use core_vault::{Entry, ReplaceOutcome, Result, Storage, TRASH_DIR, VaultError, VaultPath};

/// Polls a future to completion. The in-memory storage and `LocalFs` never return `Pending`.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// A vault path for tests.
pub fn path(value: &str) -> VaultPath {
    VaultPath::new(value).expect("a valid test path")
}

/// A vault held in memory, following the [`Storage`] contract tests rely on.
///
/// Writes are immediate and atomic, deletes move into `.trash/<bucket>/<original path>`, renames
/// refuse to overwrite and hidden entries are never listed. The methods that simulate another
/// editor (`write`, `remove`, `rename_external`) bypass the workspace.
#[derive(Clone, Default)]
pub struct MemoryStorage {
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
    folders: Rc<RefCell<BTreeSet<String>>>,
    /// Paths whose next write fails, to exercise partial-failure reporting.
    fail_writes: Rc<RefCell<BTreeSet<String>>>,
    /// Paths whose next `replace_if` reports `Changed`, to exercise conflict handling.
    force_changed: Rc<RefCell<BTreeSet<String>>>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_file(self, path: &str, contents: &str) -> Self {
        self.write_bytes(path, contents.as_bytes());
        self
    }

    pub fn with_file_bytes(self, path: &str, contents: &[u8]) -> Self {
        self.write_bytes(path, contents);
        self
    }

    pub fn with_folder(self, path: &str) -> Self {
        self.create_folder(path);
        self
    }

    /// Simulates another editor writing a file.
    pub fn write(&self, path: &str, contents: &str) {
        self.write_bytes(path, contents.as_bytes());
    }

    pub fn write_bytes(&self, path: &str, contents: &[u8]) {
        let mut files = self.files.borrow_mut();
        let mut folders = self.folders.borrow_mut();
        add_parents(&mut folders, path);
        files.insert(path.to_owned(), contents.to_vec());
    }

    /// Simulates another editor creating a folder.
    pub fn create_folder(&self, path: &str) {
        let mut folders = self.folders.borrow_mut();
        folders.insert(path.to_owned());
        add_parents(&mut folders, path);
    }

    /// Simulates another editor deleting a file.
    pub fn remove(&self, path: &str) {
        self.files.borrow_mut().remove(path);
    }

    /// Simulates another editor renaming a file.
    pub fn rename_external(&self, from: &str, to: &str) {
        let mut files = self.files.borrow_mut();
        let contents = files.remove(from).expect("the file exists");
        files.insert(to.to_owned(), contents);
    }

    /// Makes the next write to `path` fail with an I/O error.
    pub fn fail_next_write(&self, path: &str) {
        self.fail_writes.borrow_mut().insert(path.to_owned());
    }

    /// Makes the next `replace_if` on `path` report that the file changed.
    pub fn force_next_replace(&self, path: &str) {
        self.force_changed.borrow_mut().insert(path.to_owned());
    }

    pub fn file(&self, path: &str) -> Option<String> {
        let files = self.files.borrow();
        files
            .get(path)
            .map(|contents| String::from_utf8(contents.clone()).expect("UTF-8 test contents"))
    }

    pub fn contains(&self, path: &str) -> bool {
        self.files.borrow().contains_key(path) || self.folders.borrow().contains(path)
    }

    /// Every file and folder, hidden entries included, in path order.
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.files.borrow().keys().cloned().collect();
        paths.extend(self.folders.borrow().iter().cloned());
        paths.sort();
        paths
    }

    /// Paths of the entries moved into the trash.
    pub fn trashed(&self) -> Vec<String> {
        self.files
            .borrow()
            .keys()
            .filter(|path| path.starts_with(TRASH_DIR))
            .cloned()
            .collect()
    }
}

impl Storage for MemoryStorage {
    async fn list(&self) -> Result<Vec<Entry>> {
        let files = self.files.borrow();
        let folders = self.folders.borrow();
        let mut entries = Vec::new();
        for folder in folders.iter().filter(|path| is_visible(path)) {
            entries.push(Entry::directory(path(folder), None));
        }
        for (entry, contents) in files.iter().filter(|(path, _)| is_visible(path)) {
            entries.push(Entry::file(path(entry), contents.len() as u64, None));
        }
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(entries)
    }

    async fn read(&self, path: &VaultPath) -> Result<Vec<u8>> {
        match self.files.borrow().get(path.as_str()) {
            Some(contents) => Ok(contents.clone()),
            None => Err(VaultError::NotFound { path: path.clone() }),
        }
    }

    async fn write_atomic(&self, path: &VaultPath, contents: &[u8]) -> Result<()> {
        if self.fail_writes.borrow_mut().remove(path.as_str()) {
            return Err(VaultError::Io(io::Error::other("injected write failure")));
        }
        self.write_bytes(path.as_str(), contents);
        Ok(())
    }

    async fn replace_if(
        &self,
        path: &VaultPath,
        expected: &[u8],
        contents: &[u8],
    ) -> Result<ReplaceOutcome> {
        if self.fail_writes.borrow_mut().remove(path.as_str()) {
            return Err(VaultError::Io(io::Error::other("injected write failure")));
        }
        if self.force_changed.borrow_mut().remove(path.as_str()) {
            return Ok(ReplaceOutcome::Changed);
        }
        let mut files = self.files.borrow_mut();
        match files.get(path.as_str()) {
            Some(current) if current == expected => {}
            _ => return Ok(ReplaceOutcome::Changed),
        }
        files.insert(path.as_str().to_owned(), contents.to_vec());
        Ok(ReplaceOutcome::Replaced)
    }

    async fn create_new(&self, path: &VaultPath, contents: &[u8]) -> Result<()> {
        let mut files = self.files.borrow_mut();
        let mut folders = self.folders.borrow_mut();
        if files.contains_key(path.as_str()) || folders.contains(path.as_str()) {
            return Err(VaultError::AlreadyExists { path: path.clone() });
        }
        add_parents(&mut folders, path.as_str());
        files.insert(path.as_str().to_owned(), contents.to_vec());
        Ok(())
    }

    async fn create_dir(&self, path: &VaultPath) -> Result<()> {
        self.create_folder(path.as_str());
        Ok(())
    }

    async fn rename(&self, from: &VaultPath, to: &VaultPath) -> Result<()> {
        let mut files = self.files.borrow_mut();
        let mut folders = self.folders.borrow_mut();
        let is_file = files.contains_key(from.as_str());
        let is_folder = folders.contains(from.as_str());
        if !is_file && !is_folder {
            return Err(VaultError::NotFound { path: from.clone() });
        }
        if files.contains_key(to.as_str()) || folders.contains(to.as_str()) {
            return Err(VaultError::AlreadyExists { path: to.clone() });
        }
        add_parents(&mut folders, to.as_str());

        let prefix = format!("{}/", from.as_str());
        let moved_files: Vec<(String, Vec<u8>)> = files
            .iter()
            .filter(|(path, _)| *path == from.as_str() || path.starts_with(&prefix))
            .map(|(path, contents)| (path.clone(), contents.clone()))
            .collect();
        for (path, _) in &moved_files {
            files.remove(path);
        }
        for (path, contents) in moved_files {
            let destination = rebase_path(&path, from.as_str(), to.as_str());
            files.insert(destination, contents);
        }

        let moved_folders: Vec<String> = folders
            .iter()
            .filter(|path| *path == from.as_str() || path.starts_with(&prefix))
            .cloned()
            .collect();
        for path in moved_folders {
            folders.remove(&path);
            let destination = rebase_path(&path, from.as_str(), to.as_str());
            add_parents(&mut folders, &destination);
            folders.insert(destination);
        }
        Ok(())
    }

    async fn delete(&self, path: &VaultPath) -> Result<()> {
        let mut files = self.files.borrow_mut();
        let mut folders = self.folders.borrow_mut();
        let prefix = format!("{}/", path.as_str());
        let covers = |entry: &str| entry == path.as_str() || entry.starts_with(&prefix);
        if !files.keys().any(|entry| covers(entry)) && !folders.iter().any(|entry| covers(entry)) {
            return Err(VaultError::NotFound { path: path.clone() });
        }

        let mut bucket = 0;
        let bucket = loop {
            let candidate = format!("{TRASH_DIR}/delete-{bucket}");
            if !files.contains_key(&candidate) && !folders.contains(&candidate) {
                break candidate;
            }
            bucket += 1;
        };
        folders.insert(bucket.clone());

        let moved_files: Vec<(String, Vec<u8>)> = files
            .iter()
            .filter(|(entry, _)| covers(entry))
            .map(|(entry, contents)| (entry.clone(), contents.clone()))
            .collect();
        for (entry, _) in &moved_files {
            files.remove(entry);
        }
        for (entry, contents) in moved_files {
            let destination = format!("{bucket}/{entry}");
            add_parents(&mut folders, &destination);
            files.insert(destination, contents);
        }

        let moved_folders: Vec<String> = folders
            .iter()
            .filter(|entry| covers(entry))
            .cloned()
            .collect();
        for entry in moved_folders {
            folders.remove(&entry);
            let destination = format!("{bucket}/{entry}");
            add_parents(&mut folders, &destination);
            folders.insert(destination);
        }
        Ok(())
    }
}

/// A path is visible when no component starts with a dot, matching the storage contract.
fn is_visible(path: &str) -> bool {
    !path.split('/').any(|segment| segment.starts_with('.'))
}

/// Records every folder above `path`.
fn add_parents(folders: &mut BTreeSet<String>, path: &str) {
    for (index, _) in path.match_indices('/') {
        folders.insert(path[..index].to_owned());
    }
}

/// Replaces the moved prefix of `path`.
fn rebase_path(path: &str, from: &str, to: &str) -> String {
    if path == from {
        to.to_owned()
    } else {
        format!("{to}/{}", &path[from.len() + 1..])
    }
}
