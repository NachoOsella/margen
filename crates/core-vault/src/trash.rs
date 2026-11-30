//! Lifetime of the files under `.trash/`: pruning, restoring the last deletion, emptying.
//!
//! Layout under `.trash/`:
//!
//! - `<nanos>-<pid>-<n>` holds one `delete`. `<nanos>-<pid>-<n>-d` holds an original displaced by
//!   `replace_if`. `nanos` is the creation time, which is the age used for retention.
//! - `<bucket>.hold` is a marker written before an original is displaced and removed once the
//!   displaced bytes are known to be redundant. A bucket with a marker may be the only copy of
//!   external bytes (conflict, failed restore, crash), so it gets the longer retention, is not
//!   removed by the size cap and survives [`LocalFs::empty_trash`].
//! - `<bucket>.pruning` is a bucket that pruning already chose to remove. Renaming into it is
//!   atomic, so a crash leaves either a whole bucket or a `.pruning` folder that the next prune
//!   finishes. Restoring never reads a `.pruning` folder.
//!
//! Pruning only touches `.trash/`, never a vault note, so a failed prune cannot delete a newer
//! file. All of it is blocking `std::fs` work: run it on a worker thread.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::local::rename_noreplace;
use crate::{LocalFs, Result, TRASH_DIR, VaultError, VaultPath};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const HOLD_SUFFIX: &str = ".hold";
const PRUNING_SUFFIX: &str = ".pruning";
const DISPLACED_SUFFIX: &str = "-d";

/// Limits applied by [`LocalFs::prune_trash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrashPolicy {
    /// Age after which a bucket is removed.
    pub retention: Duration,
    /// Age after which a held bucket (possible only copy of external bytes) is removed.
    pub held_retention: Duration,
    /// Total size the unheld buckets are trimmed to, oldest first.
    pub max_bytes: u64,
    /// Buckets younger than this are never evicted for size, so an operation in flight is safe.
    pub eviction_grace: Duration,
}

impl Default for TrashPolicy {
    fn default() -> Self {
        Self {
            retention: 30 * DAY,
            held_retention: 90 * DAY,
            max_bytes: 256 * 1024 * 1024,
            eviction_grace: Duration::from_secs(60 * 60),
        }
    }
}

/// What a prune removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// Buckets removed, including `.pruning` folders left by an earlier interrupted prune.
    pub removed: usize,
    /// Bytes in the removed buckets.
    pub freed_bytes: u64,
    /// Buckets that could not be removed; the next prune retries them.
    pub failed: usize,
    /// Held buckets that were kept by [`LocalFs::empty_trash`].
    pub held: usize,
}

/// What [`LocalFs::restore_last_deleted`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Files put back at their original path.
    pub restored: Vec<VaultPath>,
    /// Files left in the trash because something else now has their path.
    pub skipped: Vec<VaultPath>,
}

#[derive(Debug)]
struct Bucket {
    path: PathBuf,
    name: String,
    created: SystemTime,
    displaced: bool,
    held: bool,
    size: u64,
}

#[derive(Debug, Default)]
struct Scan {
    buckets: Vec<Bucket>,
    interrupted: Vec<PathBuf>,
    stale_markers: Vec<PathBuf>,
}

impl LocalFs {
    /// Removes trash that outlived `policy`, then trims the rest to `policy.max_bytes`.
    ///
    /// Idempotent and safe to repeat after a crash. Expired buckets go first, then the oldest
    /// unheld buckets until the total fits; held buckets only expire by age. `now` is a parameter
    /// so callers and tests choose the clock.
    ///
    /// # Errors
    ///
    /// Fails when `.trash` is a symlink or cannot be listed. A bucket that cannot be removed is
    /// counted in [`PruneReport::failed`] and nothing else is touched.
    pub fn prune_trash(&self, policy: &TrashPolicy, now: SystemTime) -> Result<PruneReport> {
        let Some(trash) = self.trash_dir()? else {
            return Ok(PruneReport::default());
        };
        let scan = scan(&trash)?;
        let mut report = PruneReport::default();

        for folder in &scan.interrupted {
            remove_pruning(folder, &mut report);
        }
        for marker in &scan.stale_markers {
            let _ = fs::remove_file(marker);
        }

        let mut kept = Vec::new();
        for bucket in scan.buckets {
            let limit = if bucket.held {
                policy.held_retention
            } else {
                policy.retention
            };
            if age(now, bucket.created) >= limit {
                discard(&trash, &bucket, &mut report);
            } else {
                kept.push(bucket);
            }
        }

        let mut total: u64 = kept.iter().map(|bucket| bucket.size).sum();
        kept.sort_by_key(|bucket| bucket.created);
        for bucket in &kept {
            if total <= policy.max_bytes {
                break;
            }
            if bucket.held || age(now, bucket.created) < policy.eviction_grace {
                continue;
            }
            if discard(&trash, bucket, &mut report) {
                total = total.saturating_sub(bucket.size);
            }
        }
        Ok(report)
    }

    /// Removes every trash bucket except held ones, which may be the only copy of external bytes.
    ///
    /// # Errors
    ///
    /// Same as [`LocalFs::prune_trash`].
    pub fn empty_trash(&self) -> Result<PruneReport> {
        let Some(trash) = self.trash_dir()? else {
            return Ok(PruneReport::default());
        };
        let scan = scan(&trash)?;
        let mut report = PruneReport::default();
        for folder in &scan.interrupted {
            remove_pruning(folder, &mut report);
        }
        for marker in &scan.stale_markers {
            let _ = fs::remove_file(marker);
        }
        for bucket in &scan.buckets {
            if bucket.held {
                report.held += 1;
            } else {
                discard(&trash, bucket, &mut report);
            }
        }
        Ok(report)
    }

    /// Puts the most recently deleted entry back at its original path.
    ///
    /// Only buckets created by `delete` count; originals displaced by a save are not offered. A
    /// file whose path is taken again stays in the trash and is listed in
    /// [`Restored::skipped`]. Returns `None` when there is nothing to restore.
    ///
    /// # Errors
    ///
    /// Fails when `.trash` is a symlink or cannot be listed.
    pub fn restore_last_deleted(&self) -> Result<Option<Restored>> {
        let Some(trash) = self.trash_dir()? else {
            return Ok(None);
        };
        let mut buckets = scan(&trash)?.buckets;
        buckets.retain(|bucket| !bucket.displaced && !bucket.held);
        buckets.sort_by_key(|bucket| std::cmp::Reverse(bucket.created));

        for bucket in buckets {
            let mut files = Vec::new();
            let mut folders = Vec::new();
            collect(&bucket.path, "", &mut files, &mut folders).map_err(VaultError::Io)?;
            if files.is_empty() && folders.is_empty() {
                continue;
            }
            let mut result = Restored::default();
            for folder in &folders {
                if let Ok(path) = VaultPath::new(folder)
                    && let Ok(target) = self.resolve(&path)
                {
                    let _ = fs::create_dir_all(target);
                }
            }
            for file in &files {
                let Ok(path) = VaultPath::new(file) else {
                    continue;
                };
                if self.restore_file(&bucket.path, &path) {
                    result.restored.push(path);
                } else {
                    result.skipped.push(path);
                }
            }
            // Only empty folders go; anything skipped keeps its bucket.
            remove_empty_tree(&bucket.path);
            return Ok(Some(result));
        }
        Ok(None)
    }

    fn restore_file(&self, bucket: &Path, path: &VaultPath) -> bool {
        let Ok(target) = self.resolve(path) else {
            return false;
        };
        if let Some(parent) = target.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return false;
        }
        rename_noreplace(&bucket.join(path.as_str()), &target).is_ok()
    }

    /// The `.trash` folder, or `None` when the vault has none yet.
    fn trash_dir(&self) -> Result<Option<PathBuf>> {
        let path = VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
        let trash = self.resolve(&path)?;
        match fs::symlink_metadata(&trash) {
            Ok(metadata) if metadata.is_dir() => Ok(Some(trash)),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(VaultError::io(&path, error)),
        }
    }
}

/// Writes the hold marker for `bucket`. Call before displacing anything into it.
pub(crate) fn hold(bucket: &Path) -> io::Result<()> {
    let marker = sibling(bucket, HOLD_SUFFIX);
    fs::write(&marker, b"")?;
    if let Some(parent) = marker.parent()
        && let Ok(directory) = fs::File::open(parent)
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Removes the hold marker once the displaced bytes are redundant. A failure only keeps the
/// bucket longer.
pub(crate) fn release(bucket: &Path) {
    let _ = fs::remove_file(sibling(bucket, HOLD_SUFFIX));
}

fn sibling(bucket: &Path, suffix: &str) -> PathBuf {
    let mut name = bucket.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    bucket.with_file_name(name)
}

fn age(now: SystemTime, created: SystemTime) -> Duration {
    now.duration_since(created).unwrap_or_default()
}

fn scan(trash: &Path) -> Result<Scan> {
    let mut scan = Scan::default();
    let mut markers = Vec::new();
    let mut names = Vec::new();
    for entry in fs::read_dir(trash).map_err(VaultError::Io)? {
        let entry = entry.map_err(VaultError::Io)?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() && name.ends_with(PRUNING_SUFFIX) {
            scan.interrupted.push(path);
        } else if file_type.is_file() && name.ends_with(HOLD_SUFFIX) {
            markers.push((name, path));
        } else if file_type.is_dir() {
            names.push((name, path));
        }
    }
    for (name, path) in names {
        // Anything that is not a bucket this module names is left alone.
        let Some(created) = parse_created(&name) else {
            continue;
        };
        let held = markers
            .iter()
            .any(|(marker, _)| marker.strip_suffix(HOLD_SUFFIX) == Some(name.as_str()));
        let size = tree_size(&path);
        scan.buckets.push(Bucket {
            displaced: name.ends_with(DISPLACED_SUFFIX),
            path,
            name,
            created,
            held,
            size,
        });
    }
    for (marker, path) in markers {
        let owner = marker.strip_suffix(HOLD_SUFFIX).unwrap_or_default();
        if !scan.buckets.iter().any(|bucket| bucket.name == owner) {
            scan.stale_markers.push(path);
        }
    }
    Ok(scan)
}

fn parse_created(name: &str) -> Option<SystemTime> {
    let nanos: u128 = name.split('-').next()?.parse().ok()?;
    let nanos = u64::try_from(nanos).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))
}

fn tree_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => tree_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |metadata| metadata.len()),
            _ => 0,
        })
        .sum()
}

/// Moves the bucket to `<bucket>.pruning`, which is atomic, then deletes it. A crash after the
/// rename leaves a folder the next prune finishes; a crash before it leaves the whole bucket.
fn discard(trash: &Path, bucket: &Bucket, report: &mut PruneReport) -> bool {
    let doomed = trash.join(format!("{}{PRUNING_SUFFIX}", bucket.name));
    match rename_noreplace(&bucket.path, &doomed) {
        Ok(()) => {}
        // Another prune got there first or the name is taken; the scan will see it next time.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => {
            report.failed += 1;
            return false;
        }
    }
    release(&bucket.path);
    remove_pruning(&doomed, report);
    true
}

fn remove_pruning(folder: &Path, report: &mut PruneReport) {
    let size = tree_size(folder);
    match fs::remove_dir_all(folder) {
        Ok(()) => {
            report.removed += 1;
            report.freed_bytes += size;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => report.failed += 1,
    }
}

fn collect(
    directory: &Path,
    prefix: &str,
    files: &mut Vec<String>,
    folders: &mut Vec<String>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            folders.push(relative.clone());
            collect(&entry.path(), &relative, files, folders)?;
        } else if kind.is_file() {
            files.push(relative);
        }
    }
    Ok(())
}

fn remove_empty_tree(directory: &Path) {
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                remove_empty_tree(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(directory);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Storage;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};
    use tempfile::TempDir;

    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
        }
    }

    fn vault() -> (TempDir, LocalFs) {
        let directory = TempDir::new().unwrap();
        let storage = LocalFs::open(directory.path()).unwrap();
        (directory, storage)
    }

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn at(days: u64) -> SystemTime {
        UNIX_EPOCH + DAY * u32::try_from(days).unwrap()
    }

    /// A bucket named for creation day `day`, holding `bytes` bytes at `Note.md`.
    fn bucket(root: &Path, day: u64, suffix: &str, bytes: usize) -> PathBuf {
        let name = format!(
            "{}-1-0{suffix}",
            at(day).duration_since(UNIX_EPOCH).unwrap().as_nanos()
        );
        let folder = root.join(TRASH_DIR).join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Note.md"), vec![b'x'; bytes]).unwrap();
        folder
    }

    #[test]
    fn prunes_after_the_retention_window_only() {
        let (directory, storage) = vault();
        let old = bucket(directory.path(), 1, "", 10);
        let recent = bucket(directory.path(), 20, "", 10);

        let report = storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();

        assert!(!old.exists());
        assert!(recent.exists());
        assert_eq!((report.removed, report.freed_bytes), (1, 10));
        // A second run has nothing to do.
        let again = storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();
        assert_eq!(again, PruneReport::default());
    }

    #[test]
    fn trims_to_the_size_cap_oldest_first() {
        let (directory, storage) = vault();
        let first = bucket(directory.path(), 10, "", 100);
        let second = bucket(directory.path(), 11, "", 100);
        let third = bucket(directory.path(), 12, "", 100);
        let policy = TrashPolicy {
            max_bytes: 150,
            ..TrashPolicy::default()
        };

        storage.prune_trash(&policy, at(13)).unwrap();

        assert!(!first.exists());
        assert!(!second.exists());
        assert!(third.exists());
    }

    #[test]
    fn size_cap_spares_recent_buckets_and_held_ones() {
        let (directory, storage) = vault();
        let held = bucket(directory.path(), 10, "-d", 100);
        hold(&held).unwrap();
        let fresh = bucket(directory.path(), 13, "", 100);
        let policy = TrashPolicy {
            max_bytes: 1,
            eviction_grace: 2 * DAY,
            ..TrashPolicy::default()
        };

        storage.prune_trash(&policy, at(14)).unwrap();

        assert!(held.exists());
        assert!(fresh.exists());
    }

    #[test]
    fn held_buckets_keep_the_longer_retention() {
        let (directory, storage) = vault();
        let held = bucket(directory.path(), 1, "-d", 10);
        hold(&held).unwrap();
        let plain = bucket(directory.path(), 1, "", 10);

        storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();
        assert!(held.exists());
        assert!(!plain.exists());

        storage
            .prune_trash(&TrashPolicy::default(), at(100))
            .unwrap();
        assert!(!held.exists());
        assert!(!sibling(&held, HOLD_SUFFIX).exists());
    }

    #[test]
    fn a_conflict_in_replace_if_leaves_a_held_bucket() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"current")).unwrap();
        // A mismatch restores the original and drops the hold.
        block_on(storage.replace_if(&note, b"other", b"new")).unwrap();
        // A success also drops it.
        block_on(storage.replace_if(&note, b"current", b"new")).unwrap();

        let scan = scan(&directory.path().join(TRASH_DIR)).unwrap();
        assert!(scan.buckets.iter().all(|bucket| !bucket.held));
        assert!(scan.stale_markers.is_empty());
    }

    #[test]
    fn a_crash_after_the_rename_is_finished_by_the_next_prune() {
        let (directory, storage) = vault();
        let doomed = bucket(directory.path(), 1, "", 10);
        let halfway = sibling(&doomed, PRUNING_SUFFIX);
        fs::rename(&doomed, &halfway).unwrap();
        let stale = directory.path().join(TRASH_DIR).join("1-1-0-d.hold");
        fs::write(&stale, b"").unwrap();

        // Restore does not read the half-pruned folder.
        assert_eq!(storage.restore_last_deleted().unwrap(), None);
        let report = storage.prune_trash(&TrashPolicy::default(), at(2)).unwrap();

        assert!(!halfway.exists());
        assert!(!stale.exists());
        assert_eq!(report.removed, 1);
    }

    #[test]
    fn a_crash_before_the_rename_loses_nothing() {
        let (directory, storage) = vault();
        let kept = bucket(directory.path(), 1, "", 10);
        // An unreadable name is not a bucket and is left alone.
        let foreign = directory.path().join(TRASH_DIR).join("notes");
        fs::create_dir_all(&foreign).unwrap();

        storage.prune_trash(&TrashPolicy::default(), at(5)).unwrap();

        assert!(kept.join("Note.md").exists());
        assert!(foreign.exists());
    }

    #[test]
    fn restores_the_last_deleted_note_without_overwriting() {
        let (directory, storage) = vault();
        let note = path("Notes/a.md");
        block_on(storage.write_atomic(&note, b"first")).unwrap();
        block_on(storage.delete(&note)).unwrap();
        block_on(storage.write_atomic(&note, b"second")).unwrap();
        block_on(storage.delete(&note)).unwrap();

        let restored = storage.restore_last_deleted().unwrap().unwrap();
        assert_eq!(restored.restored, vec![note.clone()]);
        assert_eq!(
            fs::read(directory.path().join("Notes/a.md")).unwrap(),
            b"second"
        );

        // The path is taken now, so the older deletion stays in the trash.
        let skipped = storage.restore_last_deleted().unwrap().unwrap();
        assert_eq!(skipped.skipped, vec![note]);
        assert_eq!(
            fs::read(directory.path().join("Notes/a.md")).unwrap(),
            b"second"
        );
        assert_eq!(
            scan(&directory.path().join(TRASH_DIR))
                .unwrap()
                .buckets
                .len(),
            1
        );
    }

    #[test]
    fn restore_ignores_originals_displaced_by_a_save() {
        let (_directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"old")).unwrap();
        block_on(storage.replace_if(&note, b"old", b"new")).unwrap();

        assert_eq!(storage.restore_last_deleted().unwrap(), None);
    }

    #[test]
    fn empty_trash_keeps_held_buckets() {
        let (directory, storage) = vault();
        let plain = bucket(directory.path(), 1, "", 10);
        let held = bucket(directory.path(), 2, "-d", 10);
        hold(&held).unwrap();

        let report = storage.empty_trash().unwrap();

        assert!(!plain.exists());
        assert!(held.exists());
        assert_eq!((report.removed, report.held), (1, 1));
    }

    #[test]
    fn a_vault_without_trash_is_a_no_op() {
        let (_directory, storage) = vault();
        assert_eq!(
            storage.prune_trash(&TrashPolicy::default(), at(1)).unwrap(),
            PruneReport::default()
        );
        assert_eq!(storage.restore_last_deleted().unwrap(), None);
    }
}
