use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Entry, Result, Storage, VaultError, VaultPath};

/// A vault stored in a folder on disk.
///
/// The trait methods are asynchronous, but every call performs blocking `std::fs` work on the
/// polling thread. Callers run `LocalFs` on a worker thread or a blocking executor so the UI
/// thread never waits for disk, and the future does no work before its first poll.
///
/// Listing skips entries that would confuse a vault: symlinks (they can escape the root or
/// loop), dot-prefixed names such as `.trash/`, non-UTF-8 names, and names a [`VaultPath`]
/// cannot represent, such as ones containing `\` on Unix.
#[derive(Clone, Debug)]
pub struct LocalFs {
    root: PathBuf,
}

impl LocalFs {
    /// Opens an existing folder as a vault.
    ///
    /// # Errors
    ///
    /// Fails when the path is missing, unreadable, or not a folder.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", root.display()),
            ));
        }
        Ok(Self { root })
    }

    /// The folder that holds the vault.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn resolve(&self, path: &VaultPath) -> PathBuf {
        // `VaultPath` rejects `..` and absolute paths, so the join cannot leave the root.
        self.root.join(path.as_str())
    }
}

impl Storage for LocalFs {
    async fn list(&self) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        walk(&self.root, "", &mut entries).map_err(VaultError::Io)?;
        entries.sort_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
        Ok(entries)
    }

    async fn read(&self, path: &VaultPath) -> Result<Vec<u8>> {
        fs::read(self.resolve(path)).map_err(|error| VaultError::io(path, error))
    }

    async fn write_atomic(&self, path: &VaultPath, contents: &[u8]) -> Result<()> {
        let target = self.resolve(path);
        let parent = target.parent().expect("a vault path has a file name");
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;

        let temporary = temporary_path(&target);
        let result = (|| -> io::Result<()> {
            let mut file = File::create(&temporary)?;
            file.write_all(contents)?;
            // The rename only makes the new contents visible once they are on disk.
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &target)?;
            #[cfg(unix)]
            if let Ok(directory) = File::open(parent) {
                // Best effort: persists the rename itself where the filesystem supports it.
                let _ = directory.sync_all();
            }
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|error| VaultError::io(path, error))
    }

    async fn create_dir(&self, path: &VaultPath) -> Result<()> {
        fs::create_dir_all(self.resolve(path)).map_err(|error| VaultError::io(path, error))
    }

    async fn rename(&self, from: &VaultPath, to: &VaultPath) -> Result<()> {
        let target = self.resolve(to);
        if target
            .try_exists()
            .map_err(|error| VaultError::io(to, error))?
        {
            return Err(VaultError::AlreadyExists { path: to.clone() });
        }
        let parent = target.parent().expect("a vault path has a file name");
        fs::create_dir_all(parent).map_err(|error| VaultError::io(to, error))?;
        fs::rename(self.resolve(from), &target).map_err(|error| VaultError::io(from, error))
    }

    async fn delete(&self, path: &VaultPath) -> Result<()> {
        let source = self.resolve(path);
        if !source
            .try_exists()
            .map_err(|error| VaultError::io(path, error))?
        {
            return Err(VaultError::NotFound { path: path.clone() });
        }

        let mut target = self.resolve(&path.in_trash());
        if target.exists() {
            target = unique_trash_path(&target);
        }
        let parent = target.parent().expect("a trash path has a parent");
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;
        fs::rename(&source, &target).map_err(|error| VaultError::io(path, error))
    }
}

fn walk(directory: &Path, prefix: &str, entries: &mut Vec<Entry>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !(file_type.is_dir() || file_type.is_file()) {
            continue;
        }

        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }

        let raw = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(path) = VaultPath::new(&raw) else {
            continue;
        };

        let metadata = entry.metadata()?;
        let modified = metadata.modified().ok();
        if file_type.is_dir() {
            entries.push(Entry::directory(path.clone(), modified));
            walk(&entry.path(), path.as_str(), entries)?;
        } else {
            entries.push(Entry::file(path, metadata.len(), modified));
        }
    }
    Ok(())
}

static TEMPORARY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A hidden sibling of `target`, so the final rename never crosses a filesystem. The name is
/// short and does not repeat the note's name, which could already sit at the length limit.
fn temporary_path(target: &Path) -> PathBuf {
    let counter = TEMPORARY_COUNTER.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".margen-{}-{counter}.tmp", std::process::id()))
}

/// Adds a number before the extension until a free name inside `.trash/` is found.
fn unique_trash_path(target: &Path) -> PathBuf {
    let parent = target.parent().expect("a trash path has a parent");
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    let extension = target
        .extension()
        .map(|extension| extension.to_string_lossy());

    (1..)
        .map(|number| match &extension {
            Some(extension) => parent.join(format!("{stem} ({number}).{extension}")),
            None => parent.join(format!("{stem} ({number})")),
        })
        .find(|candidate| !candidate.exists())
        .expect("the filesystem has free names")
}
