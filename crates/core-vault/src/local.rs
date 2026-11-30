use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::trash::BucketKind;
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
    pub(crate) root: PathBuf,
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
    pub(crate) fn resolve(&self, path: &VaultPath) -> Result<PathBuf> {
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

    /// Creates a fresh folder inside `.trash/`. Its manifest is written before the folder exists,
    /// so a folder we made never lacks one.
    fn create_trash_bucket(&self, kind: BucketKind, original: &str) -> Result<PathBuf> {
        let trash_path = VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
        let trash = self.resolve(&trash_path)?;
        fs::create_dir_all(&trash).map_err(|error| VaultError::io(&trash_path, error))?;

        for _ in 0..MAX_TRASH_ATTEMPTS {
            let counter = TRASH_COUNTER.fetch_add(1, Ordering::Relaxed);
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0);
            let name = format!(
                "{TRASH_DIR}/{timestamp}-{}-{counter}{}",
                std::process::id(),
                kind.suffix()
            );
            let reserved = VaultPath::new(&name).expect("a generated trash path is valid");
            let bucket = self.resolve(&reserved)?;
            match crate::trash::reserve(&bucket, kind, original) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(VaultError::io(&reserved, error)),
            }
            match fs::create_dir(&bucket) {
                Ok(()) => return Ok(bucket),
                Err(error) => {
                    crate::trash::abandon(&bucket);
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        continue;
                    }
                    return Err(VaultError::io(&reserved, error));
                }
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
        let permissions = match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(VaultError::Symlink { path: path.clone() });
            }
            // A folder (or other non-file) can never match the expected bytes and cannot be linked.
            Ok(metadata) if !metadata.is_file() => return Ok(ReplaceOutcome::Changed),
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) => return Err(VaultError::io(path, error)),
        };
        let parent = target.parent().expect("a vault path has a file name");
        let directories =
            directories_to_sync(&self.root, parent).map_err(|error| VaultError::io(path, error))?;
        fs::create_dir_all(parent).map_err(|error| VaultError::io(path, error))?;

        let (file, temporary) =
            create_temporary(&target).map_err(|error| VaultError::io(path, error))?;
        if let Err(error) = write_temporary(file, contents, permissions) {
            let _ = fs::remove_file(&temporary);
            return Err(VaultError::io(path, error));
        }

        // Ordering. The destination path must hold a complete file at every instant, so nothing
        // is ever moved away from it:
        //   1. hard-link the current file into a fresh bucket (a link, not a move) and check its
        //      bytes against `expected`. A mismatch stops here with nothing changed.
        //   2. atomically exchange the temporary file with the destination. The path now holds the
        //      new contents, and the file that was there sits at the temporary name.
        //   3. confirm the file swapped out is the very inode linked and verified in step 1. If a
        //      writer replaced it in between, exchange back and leave the new contents as a
        //      conflict copy; the swapped-out bytes are never deleted.
        //   4. only then drop the temporary name (a second name of the bucket's copy) and mark
        //      the bucket released, once the replacement is durable.
        // A crash at any step leaves the original or the replacement at the path, and the
        // original linked in an unreleased bucket, which pruning never touches.
        let bucket = match self.create_trash_bucket(BucketKind::Displaced, path.as_str()) {
            Ok(bucket) => bucket,
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
        };
        let displaced = bucket.join(path.as_str());
        let Some(displaced_parent) = displaced.parent() else {
            let _ = fs::remove_file(&temporary);
            return Err(VaultError::Io(io::Error::other(
                "the displaced path has no parent",
            )));
        };
        if let Err(error) = fs::create_dir_all(displaced_parent) {
            let _ = fs::remove_file(&temporary);
            crate::trash::abandon(&bucket);
            return Err(VaultError::io(path, error));
        }

        match fs::hard_link(&target, &displaced) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_file(&temporary);
                remove_empty_bucket(&bucket, displaced_parent);
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                remove_empty_bucket(&bucket, displaced_parent);
                return Err(VaultError::io(path, error));
            }
        }
        let _ = flush_directories(&[displaced_parent.to_path_buf()]);
        run_step_hook("linked");

        if !fs::read(&displaced).is_ok_and(|current| current == expected) {
            // The file is not what the caller saw. Nothing was changed at the path.
            let _ = fs::remove_file(&temporary);
            remove_linked_bucket(&bucket, &displaced, displaced_parent);
            return Ok(ReplaceOutcome::Changed);
        }

        let swapped = exchange_files(&self.root, path, &temporary, &target);
        match swapped {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // The destination vanished. The linked copy stays held; it may be the only one.
                let _ = fs::remove_file(&temporary);
                return Ok(ReplaceOutcome::Changed);
            }
            Err(error) if exchange_unsupported(&error) => {
                return replace_without_exchange(
                    path,
                    &temporary,
                    &target,
                    &bucket,
                    &displaced,
                    &directories,
                );
            }
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                remove_linked_bucket(&bucket, &displaced, displaced_parent);
                return Err(VaultError::io(path, error));
            }
        }
        run_step_hook("exchanged");

        if same_file(&temporary, &displaced) {
            // The swapped-out file is the verified original, now redundant: drop its extra name.
            let flushed = flush_directories(&directories);
            let _ = fs::remove_file(&temporary);
            flushed.map_err(|error| VaultError::io(path, error))?;
            crate::trash::release(&bucket);
            run_step_hook("released");
            return Ok(ReplaceOutcome::Replaced);
        }

        // Someone else replaced the file between the link and the exchange. Put their file back;
        // the new contents become a conflict copy and nothing is deleted.
        // If the swap back fails the path still holds a whole file; the other file stays at the
        // temporary name's copy below, so nothing is lost either way.
        let _ = exchange_files(&self.root, path, &temporary, &target);
        let _ = leave_conflict_copy(&temporary, &target);
        Ok(ReplaceOutcome::Changed)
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

        let bucket = self.create_trash_bucket(BucketKind::Delete, path.as_str())?;
        let destination = bucket.join(path.as_str());
        let parent = destination.parent().expect("a trashed path has a parent");
        if let Err(error) = fs::create_dir_all(parent) {
            crate::trash::abandon(&bucket);
            return Err(VaultError::io(path, error));
        }

        match rename_noreplace(&source, &destination) {
            Ok(()) => Ok(()),
            Err(error) => {
                remove_empty_bucket(&bucket, parent);
                if error.kind() == io::ErrorKind::AlreadyExists {
                    Err(VaultError::AlreadyExists { path: path.clone() })
                } else {
                    Err(VaultError::io(path, error))
                }
            }
        }
    }
}

/// Removes the empty folders `create_dir_all` made inside a bucket that received nothing, then
/// the bucket and its manifest. Folders that hold anything stay.
fn remove_empty_bucket(bucket: &Path, deepest: &Path) {
    let mut current = deepest;
    while current != bucket && fs::remove_dir(current).is_ok() {
        match current.parent() {
            Some(parent) => current = parent,
            None => return,
        }
    }
    crate::trash::abandon(bucket);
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
const MAX_CONFLICT_ATTEMPTS: u64 = 64;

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

/// Atomically swaps two files in the same folder, opening the folder through the vault root
/// without following symlinks.
fn exchange_files(
    root: &Path,
    path: &VaultPath,
    temporary: &Path,
    target: &Path,
) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let parent = path
            .as_str()
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent);
        let directory = crate::dirhandle::Dir::open_root(root)?.open_path(parent)?;
        let from = temporary.file_name().and_then(|name| name.to_str());
        let to = target.file_name().and_then(|name| name.to_str());
        match (from, to) {
            (Some(from), Some(to)) => directory.exchange(from, to),
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (root, path, temporary, target);
        Err(io::ErrorKind::Unsupported.into())
    }
}

fn exchange_unsupported(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
    )
}

/// Same file on disk (device and inode); without inodes, equal bytes.
fn same_file(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(left), fs::symlink_metadata(right)) {
            (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        matches!((fs::read(left), fs::read(right)), (Ok(left), Ok(right)) if left == right)
    }
}

/// For filesystems without an exchange: the file at the path was linked and verified, so rename
/// the temporary file over it (which replaces atomically; the path is never empty) after
/// checking it is still the verified file. The check is not atomic with the rename, so a writer
/// landing in that instant is the one case this cannot catch; the bucket stays held then.
fn replace_without_exchange(
    path: &VaultPath,
    temporary: &Path,
    target: &Path,
    bucket: &Path,
    displaced: &Path,
    directories: &[PathBuf],
) -> Result<ReplaceOutcome> {
    if !same_file(target, displaced) {
        let _ = fs::remove_file(temporary);
        return Ok(ReplaceOutcome::Changed);
    }
    run_step_hook("exchanged");
    match fs::rename(temporary, target) {
        Ok(()) => {
            flush_directories(directories).map_err(|error| VaultError::io(path, error))?;
            crate::trash::release(bucket);
            Ok(ReplaceOutcome::Replaced)
        }
        Err(error) => {
            let _ = fs::remove_file(temporary);
            Err(VaultError::io(path, error))
        }
    }
}

/// Removes a linked copy that turned out to be redundant (the path was never touched), then the
/// bucket. Only the extra name goes; the file at the path is untouched.
fn remove_linked_bucket(bucket: &Path, displaced: &Path, deepest: &Path) {
    if fs::remove_file(displaced).is_ok() {
        remove_empty_bucket(bucket, deepest);
    }
}

/// Leaves the new contents beside `target` as `<stem> (conflict <date>)<extension>`.
fn leave_conflict_copy(temporary: &Path, target: &Path) -> io::Result<()> {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("note");
    let (stem, extension) = split_file_name(name);
    let date = conflict_date();
    for attempt in 0..MAX_CONFLICT_ATTEMPTS {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!(" {attempt}")
        };
        let candidate =
            target.with_file_name(format!("{stem} (conflict {date}{suffix}){extension}"));
        match rename_noreplace(temporary, &candidate) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free conflict name next to the note",
    ))
}

/// Splits a file name at its last dot; the extension keeps the dot.
fn split_file_name(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => (stem, &name[stem.len()..]),
        _ => (name, ""),
    }
}

/// UTC date for a conflict copy, in `YYYY-MM-DD`.
fn conflict_date() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    format!("{year:04}-{month:02}-{day:02}")
}

/// Converts days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = (days - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

// Test-only hook that runs between the protocol steps ("linked", "exchanged", "released"). A
// unit test can race another writer, poll the path or simulate a crash at the exact point.
#[cfg(test)]
type StepHook = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    static STEP_HOOK: std::cell::RefCell<Option<StepHook>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_step_hook(hook: impl FnMut(&str) + 'static) {
    STEP_HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

#[cfg(test)]
fn run_step_hook(step: &str) {
    // Taken out while it runs so the hook may call back into the storage.
    let hook = STEP_HOOK.with(|slot| slot.borrow_mut().take());
    if let Some(mut hook) = hook {
        hook(step);
        STEP_HOOK.with(|slot| {
            if slot.borrow().is_none() {
                *slot.borrow_mut() = Some(hook);
            }
        });
    }
}

#[cfg(not(test))]
fn run_step_hook(_step: &str) {}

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
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};
    use tempfile::TempDir;

    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn vault() -> (TempDir, LocalFs) {
        let directory = TempDir::new().unwrap();
        let storage = LocalFs::open(directory.path()).unwrap();
        (directory, storage)
    }

    fn temporary_files(directory: &Path) -> usize {
        fs::read_dir(directory)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                    .count()
            })
            .unwrap_or(0)
    }

    fn files_under(directory: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut folders = vec![directory.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let Ok(entries) = fs::read_dir(folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files
    }

    fn trash_holds(root: &Path, name: &str, contents: &[u8]) -> bool {
        files_under(&root.join(TRASH_DIR))
            .iter()
            .any(|file| file.ends_with(name) && fs::read(file).is_ok_and(|bytes| bytes == contents))
    }

    fn released_markers(root: &Path) -> usize {
        fs::read_dir(root.join(TRASH_DIR))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".released"))
            .count()
    }

    #[test]
    fn replace_if_keeps_the_displaced_original_in_the_trash() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"old")).unwrap();

        assert_eq!(
            block_on(storage.replace_if(&note, b"old", b"new")).unwrap(),
            ReplaceOutcome::Replaced
        );

        assert_eq!(fs::read(directory.path().join("Note.md")).unwrap(), b"new");
        assert!(trash_holds(directory.path(), "Note.md", b"old"));
        assert_eq!(released_markers(directory.path()), 1);
        assert_eq!(temporary_files(directory.path()), 0);
    }

    #[test]
    fn replace_if_restores_a_mismatched_file_without_writing() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"current")).unwrap();

        assert_eq!(
            block_on(storage.replace_if(&note, b"old", b"new")).unwrap(),
            ReplaceOutcome::Changed
        );

        assert_eq!(
            fs::read(directory.path().join("Note.md")).unwrap(),
            b"current"
        );
        assert!(!trash_holds(directory.path(), "Note.md", b"current"));
        assert_eq!(temporary_files(directory.path()), 0);
    }

    #[test]
    fn replace_if_leaves_a_conflict_copy_when_the_destination_reappears() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"old")).unwrap();
        let target = directory.path().join("Note.md");
        // A different file takes the name after the original was linked and verified.
        set_step_hook(move |step| {
            if step == "linked" {
                let other = target.with_file_name("racer.tmp");
                fs::write(&other, b"racer").unwrap();
                fs::rename(&other, &target).unwrap();
            }
        });

        assert_eq!(
            block_on(storage.replace_if(&note, b"old", b"new")).unwrap(),
            ReplaceOutcome::Changed
        );

        assert_eq!(
            fs::read(directory.path().join("Note.md")).unwrap(),
            b"racer"
        );
        let conflicts: Vec<PathBuf> = fs::read_dir(directory.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.starts_with("Note (conflict ") && name.ends_with(").md")
                })
            })
            .collect();
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(fs::read(&conflicts[0]).unwrap(), b"new");
        assert!(trash_holds(directory.path(), "Note.md", b"old"));
        assert_eq!(released_markers(directory.path()), 0);
        assert_eq!(temporary_files(directory.path()), 0);
    }

    #[test]
    fn replace_if_never_moves_a_mismatched_file_away() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"old")).unwrap();
        let target = directory.path().join("Note.md");
        set_step_hook(move |step| {
            // The mismatch is detected before any exchange, with the file still in place.
            assert_eq!(fs::read(&target).unwrap(), b"old", "at {step}");
        });

        assert_eq!(
            block_on(storage.replace_if(&note, b"wrong", b"new")).unwrap(),
            ReplaceOutcome::Changed
        );

        assert_eq!(fs::read(directory.path().join("Note.md")).unwrap(), b"old");
        assert_eq!(temporary_files(directory.path()), 0);
    }

    /// Runs one `replace_if` and calls `check` with the path contents at every step.
    fn replace_checking(
        directory: &Path,
        storage: &LocalFs,
        expected: &[u8],
        next: &[u8],
        check: impl Fn(&str, io::Result<Vec<u8>>) + 'static,
    ) -> ReplaceOutcome {
        let target = directory.join("Note.md");
        set_step_hook(move |step| check(step, fs::read(&target)));
        block_on(storage.replace_if(&path("Note.md"), expected, next)).unwrap()
    }

    #[test]
    fn the_path_is_never_missing_while_replace_if_runs() {
        let (directory, storage) = vault();
        block_on(storage.write_atomic(&path("Note.md"), b"old")).unwrap();
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();

        let outcome = replace_checking(
            directory.path(),
            &storage,
            b"old",
            b"new",
            move |step, read| {
                let bytes = read.expect("the path is never missing");
                log.borrow_mut().push((step.to_owned(), bytes));
            },
        );

        assert_eq!(outcome, ReplaceOutcome::Replaced);
        let seen = seen.borrow();
        assert!(seen.len() >= 3, "{seen:?}");
        for (step, bytes) in seen.iter() {
            let whole = bytes == b"old" || bytes == b"new";
            assert!(whole, "{step}: {bytes:?}");
        }
        // Before the exchange the original is still there; after it the replacement is.
        assert_eq!(seen[0].1, b"old");
        assert_eq!(seen[1].1, b"new");
    }

    #[test]
    fn a_crash_after_each_step_leaves_a_whole_file_and_the_original_held() {
        for stop in ["linked", "exchanged"] {
            let (directory, storage) = vault();
            block_on(storage.write_atomic(&path("Note.md"), b"old")).unwrap();
            let target = directory.path().join("Note.md");
            // A panic stands in for a crash: nothing after the step runs.
            set_step_hook(move |step| {
                if step == stop {
                    panic!("crash");
                }
            });
            let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                block_on(storage.replace_if(&path("Note.md"), b"old", b"new"))
            }));
            assert!(crashed.is_err());

            let now = fs::read(&target).expect("the path is never missing");
            assert!(now == b"old" || now == b"new", "{stop}: {now:?}");
            assert!(trash_holds(directory.path(), "Note.md", b"old"), "{stop}");
            // Unreleased: pruning and emptying must leave the original alone.
            assert_eq!(released_markers(directory.path()), 0, "{stop}");
            storage.empty_trash().unwrap();
            assert!(trash_holds(directory.path(), "Note.md", b"old"), "{stop}");
        }
    }

    #[test]
    fn two_writers_appending_through_replace_if_never_lose_a_line() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"first\n")).unwrap();
        let target = directory.path().join("Note.md");
        let other = LocalFs::open(directory.path()).unwrap();
        let other_note = note.clone();
        // Writer B reads and appends in the middle of writer A's replace.
        let mut fired = false;
        set_step_hook(move |step| {
            if step == "linked" && !std::mem::replace(&mut fired, true) {
                let current = fs::read(&target).expect("B finds the file");
                let mut next = current.clone();
                next.extend_from_slice(b"from B\n");
                let outcome = block_on(other.replace_if(&other_note, &current, &next)).unwrap();
                assert_eq!(outcome, ReplaceOutcome::Replaced);
            }
        });

        // A based its append on the first version, so B's write makes A's result Changed.
        let outcome = block_on(storage.replace_if(&note, b"first\n", b"first\nfrom A\n")).unwrap();
        assert_eq!(outcome, ReplaceOutcome::Changed);
        let live = fs::read_to_string(directory.path().join("Note.md")).unwrap();
        assert_eq!(live, "first\nfrom B\n");

        // A retries on what is there now, as the callers do, and keeps both lines.
        let retry =
            block_on(storage.replace_if(&note, live.as_bytes(), b"first\nfrom B\nfrom A\n"))
                .unwrap();
        assert_eq!(retry, ReplaceOutcome::Replaced);
        assert_eq!(
            fs::read_to_string(directory.path().join("Note.md")).unwrap(),
            "first\nfrom B\nfrom A\n"
        );
        // A's first attempt left its contents as a conflict copy instead of dropping them.
        assert!(trash_holds(directory.path(), "Note.md", b"first\n"));
    }

    #[test]
    fn replace_if_reports_a_missing_file_as_changed() {
        let (directory, storage) = vault();
        let note = path("Note.md");

        assert_eq!(
            block_on(storage.replace_if(&note, b"old", b"new")).unwrap(),
            ReplaceOutcome::Changed
        );

        assert!(!directory.path().join("Note.md").exists());
        assert!(files_under(&directory.path().join(TRASH_DIR)).is_empty());
        assert_eq!(temporary_files(directory.path()), 0);
    }
}
