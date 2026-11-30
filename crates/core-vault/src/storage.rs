use std::time::SystemTime;

use crate::{Result, VaultError, VaultPath};

/// One file or folder reported by [`Storage::list`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Path relative to the vault root.
    pub path: VaultPath,
    /// Whether the entry is a folder.
    pub is_dir: bool,
    /// Size in bytes. Folders report `0` so every platform agrees.
    pub size: u64,
    /// Last modification time when the storage can report one.
    pub modified: Option<SystemTime>,
}

impl Entry {
    /// A folder entry.
    pub fn directory(path: VaultPath, modified: Option<SystemTime>) -> Self {
        Self {
            path,
            is_dir: true,
            size: 0,
            modified,
        }
    }

    /// A file entry.
    pub fn file(path: VaultPath, size: u64, modified: Option<SystemTime>) -> Self {
        Self {
            path,
            is_dir: false,
            size,
            modified,
        }
    }

    /// Whether the entry is a file.
    pub fn is_file(&self) -> bool {
        !self.is_dir
    }
}

/// Read and write a vault through one interface.
///
/// Implementations exist for a local folder ([`LocalFs`](crate::LocalFs)) and, later, for
/// GitHub. Callers use the trait so the same code runs on desktop and in the browser.
///
/// # Contract
///
/// - Paths are relative to the vault root; [`VaultPath`] rules out absolute paths and `..`.
/// - `list` reports every file and folder recursively and sorts entries by path. Hidden
///   entries (dot-prefixed names such as `.app/`, `.trash/`, `.git/` and `.obsidian/`) are
///   internal state and never reported.
/// - `write_atomic` either leaves the previous contents or the complete new contents; a crash
///   never leaves a partially written note under the note's path. Existing permissions are
///   preserved.
/// - `create_new` writes a complete file only when nothing exists at the path, so a caller that
///   lost a name race never replaces another window's note.
/// - `delete` moves the entry into a uniquely named folder inside the vault's `.trash/` folder
///   instead of destroying it, with the original path preserved inside that folder.
/// - `rename` refuses to overwrite an existing entry, including a dangling symlink.
///
/// The futures are not declared `Send`, so a caller that spawns them on a multithreaded
/// runtime adds its own bounds or runs the storage on a dedicated thread. Implementations do
/// not spawn work either.
#[allow(async_fn_in_trait)]
pub trait Storage {
    /// Lists every file and folder in the vault.
    async fn list(&self) -> Result<Vec<Entry>>;

    /// Reads the raw contents of a file.
    async fn read(&self, path: &VaultPath) -> Result<Vec<u8>>;

    /// Replaces a file's contents so readers never see a partial write.
    ///
    /// Missing parent folders are created and existing permissions are preserved.
    async fn write_atomic(&self, path: &VaultPath, contents: &[u8]) -> Result<()>;

    /// Creates a file with `contents`, failing when anything already exists at `path`.
    ///
    /// Missing parent folders are created. The file appears with its complete contents or not at
    /// all, and an existing file, folder or symlink at `path` is never replaced:
    /// [`VaultError::AlreadyExists`] is returned instead.
    async fn create_new(&self, path: &VaultPath, contents: &[u8]) -> Result<()>;

    /// Creates a folder and any missing parents. Succeeds when it already exists.
    async fn create_dir(&self, path: &VaultPath) -> Result<()>;

    /// Moves a file or folder. Fails if the destination already exists.
    async fn rename(&self, from: &VaultPath, to: &VaultPath) -> Result<()>;

    /// Moves a file or folder into `.trash/`, keeping its contents.
    async fn delete(&self, path: &VaultPath) -> Result<()>;

    /// Reads a file as UTF-8 text.
    async fn read_to_string(&self, path: &VaultPath) -> Result<String> {
        let bytes = self.read(path).await?;
        String::from_utf8(bytes).map_err(|_| VaultError::NotUtf8 { path: path.clone() })
    }
}
