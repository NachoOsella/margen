use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Entry, ReplaceOutcome, Result, Storage, TRASH_DIR, VaultError, VaultPath};

/// A vault stored in a folder on disk.
///
/// The trait methods are asynchronous, but every call performs blocking `std::fs` work on the
/// polling thread. Callers run `LocalFs` on a blocking worker thread so the UI thread never
/// waits for disk. The futures do no work before their first poll and are not `Send`, matching
/// the [`Storage`] trait.
///
/// Paths with a symlinked component are refused instead of followed, so an explicit operation
/// cannot leave the vault through a link. Listing likewise skips symlinks, non-UTF-8 names and
/// names a [`VaultPath`] cannot represent, such as ones containing `\` on Unix.
///
/// The root is canonicalized when the vault is opened, so later changes to the process working
/// directory do not move the vault. Each operation checks its path component by component
/// first; a component swapped for a symlink between that check and the operation is still a
/// race. Closing it needs handle-relative traversal (`openat` with `O_NOFOLLOW`), which is an
/// accepted MVP limitation.
///
/// Deletions move into `.trash/`. Each deletion gets its own timestamped folder there, with the
/// original path preserved inside it, so a previously trashed file named like a folder cannot
/// block a later deletion.
///
/// On Unix a new note is created owner-only (`0600`); replacing a note keeps its mode.
#[derive(Clone, Debug)]
pub struct LocalFs {
    root: PathBuf,
}

impl LocalFs {
    /// Opens an existing folder as a vault.
    ///
    /// The stored root is absolute and canonical, so later changes to the process working
    /// directory do not affect the vault.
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
        // Absolute and resolved so later working-directory changes cannot move the vault.
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    /// The folder that holds the vault, absolute and with symlinks resolved.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a vault path, refusing to follow a symlinked component.
    ///
    /// Missing components end the check: nothing below them exists yet, and the operations
    /// create real folders from there down.
    fn resolve(&self, path: &VaultPath) -> Result<PathBuf> {
        let mut current = self.root.clone();
        for segment in path.as_str().split('/') {
            current.push(segment);
            match fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(VaultError::Symlink { path: path.clone() });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(VaultError::io(path, error)),
            }
        }
        // `VaultPath` rejects `..` and absolute paths, so the join cannot leave the root.
        Ok(self.root.join(path.as_str()))
    }

    /// Creates a fresh folder inside `.trash/` for one deletion.
    fn create_trash_bucket(&self) -> Result<PathBuf> {
        let trash_path = VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
        let trash = self.resolve(&trash_path)?;
        fs::create_dir_all(&trash).map_err(|error| VaultError::io(&trash_path, error))?;

        for _ in 0..MAX_TRASH_ATTEMPTS {
            let counter = TRASH_COUNTER.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let name = format!("{TRASH_DIR}/{timestamp}-{}-{counter}", std::process::id());
            let reserved = VaultPath::new(&name).expect("a generated trash path is valid");
            let bucket = self.resolve(&reserved)?;
            match fs::create_dir(&bucket) {
                Ok(()) => return Ok(bucket),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(VaultError::io(&reserved, error)),
            }
        }

        Err(VaultError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a folder in the trash",
        )))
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
        let file = self.resolve(path)?;
        fs::read(file).map_err(|error| VaultError::io(path, error))
    }

    async fn write_atomic(&self, path: &VaultPath, contents: &[u8]) -> Result<()> {
        let target = self.resolve(path)?;
        let parent = target.parent().expect("a vault path has a file name");
        let permissions = match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(VaultError::Symlink { path: path.clone() });
            }
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(VaultError::io(path, error)),
        };
        // Compute this before creating folders: afterwards everything exists and the parent of
        // each new folder would be missed.
        let directories =
            directories_to_sync(&self.root, parent).map_err(|error| VaultError::io(path, error))?;
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;

        let (file, temporary) =
            create_temporary(&target).map_err(|error| VaultError::io(path, error))?;
        let result = replace_file(
            file,
            &temporary,
            &target,
            contents,
            permissions,
            &directories,
        );
        if result.is_err() {
            // Only this call created `temporary`; a file with the same name is never reused.
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|error| VaultError::io(path, error))
    }

    async fn replace_if(
        &self,
        path: &VaultPath,
        expected: &[u8],
        contents: &[u8],
    ) -> Result<ReplaceOutcome> {
        let target = self.resolve(path)?;
        match fs::read(&target) {
            Ok(current) if current == expected => {}
            Ok(_) => return Ok(ReplaceOutcome::Changed),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) => return Err(VaultError::io(path, error)),
        }

        let permissions = match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(VaultError::Symlink { path: path.clone() });
            }
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) => return Err(VaultError::io(path, error)),
        };
        let parent = target.parent().expect("a vault path has a file name");
        let directories =
            directories_to_sync(&self.root, parent).map_err(|error| VaultError::io(path, error))?;

        let (file, temporary) =
            create_temporary(&target).map_err(|error| VaultError::io(path, error))?;
        let result = write_temporary(file, contents, permissions);
        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);
            return Err(VaultError::io(path, error));
        }

        // Read again immediately before replacing; this is the closest a plain rename can get to
        // a compare-and-swap.
        match fs::read(&target) {
            Ok(current) if current == expected => {}
            Ok(_) => {
                let _ = fs::remove_file(&temporary);
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_file(&temporary);
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(VaultError::io(path, error));
            }
        }

        match fs::rename(&temporary, &target) {
            Ok(()) => {
                flush_directories(&directories).map_err(|error| VaultError::io(path, error))?;
                Ok(ReplaceOutcome::Replaced)
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                Err(VaultError::io(path, error))
            }
        }
    }

    async fn create_new(&self, path: &VaultPath, contents: &[u8]) -> Result<()> {
        let target = self.resolve(path)?;
        // Check first so an existing entry fails without writing a temporary file. The rename
        // below still closes the race between this check and another writer.
        match fs::symlink_metadata(&target) {
            Ok(_) => return Err(VaultError::AlreadyExists { path: path.clone() }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(VaultError::io(path, error)),
        }

        let parent = target.parent().expect("a vault path has a file name");
        // Compute this before creating folders: afterwards everything exists and the parent of
        // each new folder would be missed.
        let directories =
            directories_to_sync(&self.root, parent).map_err(|error| VaultError::io(path, error))?;
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;

        let (file, temporary) =
            create_temporary(&target).map_err(|error| VaultError::io(path, error))?;
        let result = create_new_file(file, &temporary, &target, contents, &directories);
        if result.is_err() {
            // Only this call created `temporary`; a file with the same name is never reused.
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                VaultError::AlreadyExists { path: path.clone() }
            } else {
                VaultError::io(path, error)
            }
        })
    }

    async fn create_dir(&self, path: &VaultPath) -> Result<()> {
        let directory = self.resolve(path)?;
        fs::create_dir_all(directory).map_err(|error| VaultError::io(path, error))
    }

    async fn rename(&self, from: &VaultPath, to: &VaultPath) -> Result<()> {
        let source = self.resolve(from)?;
        let target = self.resolve(to)?;
        let parent = target.parent().expect("a vault path has a file name");
        fs::create_dir_all(parent).map_err(|error| VaultError::io(to, error))?;

        match rename_noreplace(&source, &target) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(VaultError::AlreadyExists { path: to.clone() })
            }
            Err(error) => Err(VaultError::io(from, error)),
        }
    }

    async fn delete(&self, path: &VaultPath) -> Result<()> {
        let source = self.resolve(path)?;
        match fs::symlink_metadata(&source) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(VaultError::NotFound { path: path.clone() });
            }
            Err(error) => return Err(VaultError::io(path, error)),
        }

        let bucket = self.create_trash_bucket()?;
        let destination = bucket.join(path.as_str());
        let parent = destination.parent().expect("a trashed path has a parent");
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;

        match rename_noreplace(&source, &destination) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(VaultError::AlreadyExists { path: path.clone() })
            }
            Err(error) => Err(VaultError::io(path, error)),
        }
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
static TRASH_COUNTER: AtomicU64 = AtomicU64::new(0);

const MAX_TEMPORARY_ATTEMPTS: u64 = 1024;
const MAX_TRASH_ATTEMPTS: u64 = 64;

/// Creates a hidden sibling of `target` exclusively, so no existing entry is truncated.
fn create_temporary(target: &Path) -> io::Result<(File, PathBuf)> {
    for _ in 0..MAX_TEMPORARY_ATTEMPTS {
        let counter = TEMPORARY_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = target.with_file_name(format!(".margen-{}-{counter}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary name next to the note",
    ))
}

/// Writes a brand-new file through a temporary sibling and links it into place without replacing.
fn create_new_file(
    mut file: File,
    temporary: &Path,
    target: &Path,
    contents: &[u8],
    directories: &[PathBuf],
) -> io::Result<()> {
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    rename_noreplace(temporary, target)?;
    flush_directories(directories)
}

/// Writes and syncs a temporary file, applying the destination's permissions when replacing it.
fn write_temporary(
    mut file: File,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    file.write_all(contents)?;
    if let Some(permissions) = permissions {
        // On Unix the temporary starts owner-only; expose the note's real mode once written.
        file.set_permissions(permissions)?;
    }
    file.sync_all()
}

fn replace_file(
    file: File,
    temporary: &Path,
    target: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
    directories: &[PathBuf],
) -> io::Result<()> {
    write_temporary(file, contents, permissions)?;
    fs::rename(temporary, target)?;
    flush_directories(directories)
}

/// The directories whose entries change during a save: the note's parent and the parent of
/// every folder that does not exist yet.
fn directories_to_sync(root: &Path, parent: &Path) -> io::Result<Vec<PathBuf>> {
    let mut directories = vec![parent.to_path_buf()];
    let mut current = parent;
    while current != root {
        let Some(ancestor) = current.parent() else {
            break;
        };
        match fs::symlink_metadata(current) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                directories.push(ancestor.to_path_buf());
            }
            Err(error) => return Err(error),
        }
        current = ancestor;
    }
    directories.sort();
    directories.dedup();
    Ok(directories)
}

#[cfg(unix)]
fn flush_directories(directories: &[PathBuf]) -> io::Result<()> {
    for directory in directories {
        File::open(directory)?.sync_all()?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn flush_directories(_directories: &[PathBuf]) -> io::Result<()> {
    Ok(())
}

/// Moves `from` to `to` atomically, failing instead of replacing an existing destination.
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        rename_with_noreplace(from, to)
    }

    #[cfg(windows)]
    {
        move_file_noreplace(from, to)
    }

    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        hard_link_noreplace(from, to)
    }

    #[cfg(not(any(unix, windows)))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this platform has no atomic no-replace rename",
        ))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_with_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // Linux uses renameat2(RENAME_NOREPLACE) and macOS renamex_np(RENAME_EXCL). If the
    // filesystem does not implement the flag, the error is returned without moving anything.
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(io::Error::from)
}

#[cfg(windows)]
fn move_file_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let from: Vec<u16> = from
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to: Vec<u16> = to
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // Without MOVEFILE_REPLACE_EXISTING, MoveFileExW fails when the destination exists.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn hard_link_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    // A hard link either creates the destination or fails when it exists. Only files can be
    // linked, so folders fail rather than fall back to a racy check-then-rename.
    if !fs::symlink_metadata(from)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this platform cannot move folders without replacing the destination",
        ));
    }
    fs::hard_link(from, to)?;
    match fs::remove_file(from) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(to);
            Err(error)
        }
    }
}
