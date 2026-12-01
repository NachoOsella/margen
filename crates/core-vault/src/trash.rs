//! Lifetime of the files under `.trash/`: pruning, restoring the last deletion, emptying.
//!
//! Ownership is explicit, never guessed from a name. Pruning only touches folders that carry our
//! manifest; everything else under `.trash/` (a folder named `2026-course`, a `manual.pruning`
//! folder, anything a user or another app put there) is left alone forever.
//!
//! Layout under `.trash/`:
//!
//! - `<bucket>` is `<nanos>-<pid>-<n>` for one `delete` and `<nanos>-<pid>-<n>-d` for an original
//!   displaced by `replace_if`. `nanos` is the creation time, which is the age used for retention.
//! - `<bucket>.manifest` is written (to a temporary name, then renamed) before the folder exists.
//!   It records the kind and the original path. A bucket without one is never pruned or emptied.
//! - `<bucket>.released` is written, durably, only after a displaced original is known to be
//!   redundant (the replacement is on disk, or the original was put back). A displaced bucket
//!   without it is unresolved: it may be the only copy of external bytes (conflict, failed
//!   restore, crash). A missing or lost marker never counts as proof the bytes are disposable.
//!   Unresolved buckets never expire, are never trimmed for size and survive
//!   [`LocalFs::empty_trash`].
//! - A bucket named like ours but without a manifest comes from an older build, whose
//!   `replace_if` buckets were indistinguishable from deletes. It is held for good: never pruned,
//!   never emptied, and still restorable. The first run that sees one reports it once.
//! - `<bucket>.pruning` is a bucket with a manifest that pruning already chose to remove.
//!   Renaming into it is atomic, so a crash leaves either a whole bucket or a `.pruning` folder
//!   that the next prune finishes; the manifest goes last. Restoring never reads it.
//!
//! Every operation works through the directory handles opened at the start (never re-resolving a
//! path), so swapping `.trash` or a parent for a symlink midway cannot redirect it. Pruning only
//! touches `.trash/`, never a vault note. All of it is blocking work: run it on a worker thread.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::dirhandle::{Dir, Kind};
use crate::{LocalFs, Result, TRASH_DIR, VaultError, VaultPath};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const RELEASED_SUFFIX: &str = ".released";
const MANIFEST_SUFFIX: &str = ".manifest";
const MANIFEST_TEMP_SUFFIX: &str = ".manifest.tmp";
const PRUNING_SUFFIX: &str = ".pruning";
const DISPLACED_SUFFIX: &str = "-d";
const MANIFEST_MAGIC: &str = "margen-trash-bucket v1";
/// Written once the legacy-bucket notice was reported, so it is shown a single time.
const LEGACY_NOTED: &str = ".legacy-noted";

/// Limits applied by [`LocalFs::prune_trash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrashPolicy {
    /// Age after which a resolved bucket is removed. Unresolved originals never expire.
    pub retention: Duration,
    /// Total size the redundant buckets (released originals displaced by a save) are trimmed to,
    /// oldest first. Ordinary deletions, unresolved originals and legacy buckets do not count and
    /// are never evicted for size.
    pub max_bytes: u64,
    /// Buckets younger than this are never evicted for size and no leftover of an operation in
    /// flight is cleaned, so a save in progress is safe.
    pub eviction_grace: Duration,
}

impl Default for TrashPolicy {
    fn default() -> Self {
        Self {
            retention: 30 * DAY,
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
    /// Unresolved buckets that were kept by [`LocalFs::empty_trash`].
    pub held: usize,
    /// Buckets from an older build that were left in place. Counted every run.
    pub legacy: usize,
    /// True the first time legacy buckets are seen in this vault, so the app can say so once.
    pub legacy_unreported: bool,
}

/// What [`LocalFs::restore_last_deleted`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// Files put back at their original path.
    pub restored: Vec<VaultPath>,
    /// Files and folders left in the trash because something else now has their path.
    pub skipped: Vec<VaultPath>,
}

/// What a bucket holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BucketKind {
    /// One `delete`.
    Delete,
    /// An original displaced by `replace_if`.
    Displaced,
}

impl BucketKind {
    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::Delete => "",
            Self::Displaced => DISPLACED_SUFFIX,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Displaced => "displaced",
        }
    }
}

#[derive(Debug)]
struct Bucket {
    name: String,
    created: SystemTime,
    displaced: bool,
    /// Has a manifest. An unmanaged bucket comes from an older build and is never removed.
    managed: bool,
    /// Unresolved: may be the only copy of the bytes.
    held: bool,
    size: u64,
    /// Contains no file, only (possibly nested) empty folders.
    empty: bool,
}

#[derive(Debug, Default)]
struct Scan {
    buckets: Vec<Bucket>,
    interrupted: Vec<String>,
    /// Leftover manifests, releases and temporary manifests of buckets that no longer exist.
    stale: Vec<(String, SystemTime)>,
}

impl LocalFs {
    /// Removes trash that outlived `policy`, then trims redundant copies to `policy.max_bytes`.
    ///
    /// Idempotent and safe to repeat after a crash. Only buckets with our manifest are touched.
    /// Resolved buckets expire after `policy.retention`; the size cap then trims released
    /// displaced originals, oldest first. Unresolved originals and legacy buckets are never
    /// removed. `now` is a parameter so callers and tests choose the clock.
    ///
    /// # Errors
    ///
    /// Fails when `.trash` is a symlink or cannot be listed. A bucket that cannot be removed is
    /// counted in [`PruneReport::failed`] and nothing else is touched.
    pub fn prune_trash(&self, policy: &TrashPolicy, now: SystemTime) -> Result<PruneReport> {
        let Some((_, trash)) = self.handles()? else {
            return Ok(PruneReport::default());
        };
        let scan = scan(&trash)?;
        let mut report = PruneReport::default();

        for folder in &scan.interrupted {
            remove_pruning(&trash, folder, &mut report);
        }
        // A fresh leftover may belong to an operation between its manifest and its folder.
        for (stale, created) in &scan.stale {
            if age(now, *created) >= policy.eviction_grace {
                let _ = trash.remove_file(stale);
            }
        }
        note_legacy(&trash, &scan.buckets, &mut report);

        let mut redundant = Vec::new();
        for bucket in scan.buckets.iter().filter(|bucket| bucket.managed) {
            let old = age(now, bucket.created);
            if bucket.held {
                // A crash between creating the folder and displacing leaves it empty; once it
                // is past any live operation there is nothing in it to protect.
                if bucket.empty && old >= policy.eviction_grace {
                    discard(&trash, bucket, &mut report);
                }
            } else if old >= policy.retention {
                discard(&trash, bucket, &mut report);
            } else if bucket.displaced {
                redundant.push(bucket);
            }
        }

        redundant.sort_by_key(|bucket| bucket.created);
        let mut total: u64 = redundant.iter().map(|bucket| bucket.size).sum();
        for bucket in redundant {
            if total <= policy.max_bytes {
                break;
            }
            if age(now, bucket.created) < policy.eviction_grace {
                continue;
            }
            if discard(&trash, bucket, &mut report) {
                total = total.saturating_sub(bucket.size);
            }
        }
        Ok(report)
    }

    /// Removes every resolved bucket of ours. Unresolved originals (which may be the only copy of
    /// external bytes) and buckets from an older build stay.
    ///
    /// # Errors
    ///
    /// Same as [`LocalFs::prune_trash`].
    pub fn empty_trash(&self) -> Result<PruneReport> {
        let Some((_, trash)) = self.handles()? else {
            return Ok(PruneReport::default());
        };
        let scan = scan(&trash)?;
        let mut report = PruneReport::default();
        for folder in &scan.interrupted {
            remove_pruning(&trash, folder, &mut report);
        }
        note_legacy(&trash, &scan.buckets, &mut report);
        for bucket in scan.buckets.iter().filter(|bucket| bucket.managed) {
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
    /// Only buckets created by `delete` count, plus buckets from an older build, which cannot be
    /// told apart; originals displaced by a save are not offered. A file or folder whose path is
    /// taken again stays in the trash and is listed in [`Restored::skipped`]. Returns `None` when
    /// there is nothing to restore. An interrupted restore is finished by calling it again.
    ///
    /// # Errors
    ///
    /// Fails when `.trash` is a symlink or cannot be listed.
    pub fn restore_last_deleted(&self) -> Result<Option<Restored>> {
        let Some((root, trash)) = self.handles()? else {
            return Ok(None);
        };
        let mut buckets = scan(&trash)?.buckets;
        buckets.retain(|bucket| !bucket.displaced);
        buckets.sort_by_key(|bucket| std::cmp::Reverse(bucket.created));

        for bucket in buckets {
            let Ok(source) = trash.open_dir(&bucket.name) else {
                continue;
            };
            let mut files = Vec::new();
            let mut folders = Vec::new();
            collect(&source, "", &mut files, &mut folders).map_err(VaultError::Io)?;
            if files.is_empty() && folders.is_empty() {
                continue;
            }
            let mut result = Restored::default();
            let mut blocked = false;
            for folder in &folders {
                let Ok(path) = VaultPath::new(folder) else {
                    continue;
                };
                if root.create_dir_all(folder).is_err() {
                    blocked = true;
                    result.skipped.push(path);
                }
            }
            for file in &files {
                let Ok(path) = VaultPath::new(file) else {
                    continue;
                };
                if restore_file(&root, &source, file) {
                    result.restored.push(path);
                } else {
                    blocked = true;
                    result.skipped.push(path);
                }
            }
            // Only empty folders go, and only when nothing was left behind.
            if !blocked {
                trash.remove_empty_tree(&bucket.name);
            }
            return Ok(Some(result));
        }
        Ok(None)
    }

    /// Handles to the vault root and its `.trash`, or `None` when there is no trash yet.
    fn handles(&self) -> Result<Option<(Dir, Dir)>> {
        let path = VaultPath::new(TRASH_DIR).expect("the trash name is a valid vault path");
        let root = Dir::open_root(&self.root).map_err(VaultError::Io)?;
        match root.kind(TRASH_DIR) {
            Ok(Kind::Dir) => {}
            Ok(Kind::Other) => return Err(VaultError::Symlink { path }),
            Ok(Kind::File) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(VaultError::io(&path, error)),
        }
        let trash = root
            .open_dir(TRASH_DIR)
            .map_err(|error| VaultError::io(&path, error))?;
        Ok(Some((root, trash)))
    }
}

/// Moves one trashed file back, creating its parents through the validated root handle.
fn restore_file(root: &Dir, bucket: &Dir, relative: &str) -> bool {
    let (parent, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let Ok(target) = root.create_dir_all(parent) else {
        return false;
    };
    let Ok(source) = bucket.open_path(parent) else {
        return false;
    };
    source.rename_noreplace(name, &target, name).is_ok()
}

/// Writes the manifest for `bucket`. Call before creating the folder, so a folder we made
/// always has one. Fails with `AlreadyExists` when the name is taken. The manifest is renamed
/// into place, so a crash never leaves a partial one.
pub(crate) fn reserve(bucket: &Path, kind: BucketKind, original: &str) -> io::Result<()> {
    if fs::symlink_metadata(bucket).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let manifest = sibling(bucket, MANIFEST_SUFFIX);
    let temporary = temporary_manifest(bucket);
    let body = format!(
        "{MANIFEST_MAGIC}\nkind={}\noriginal={original}\n",
        kind.label()
    );
    // A temporary name that is already taken belongs to someone else and is left alone.
    let mut file = create_exclusive(&temporary)?;
    let written = io::Write::write_all(&mut file, body.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| crate::local::rename_noreplace(&temporary, &manifest));
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    sync_parent(&manifest);
    Ok(())
}

/// Creates a file that must not exist yet, so a planted symlink or file is never followed or
/// truncated.
fn create_exclusive(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    options.open(path)
}

fn temporary_manifest(bucket: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(bucket.file_name().unwrap_or_default());
    name.push(MANIFEST_TEMP_SUFFIX);
    bucket.with_file_name(name)
}

fn sync_parent(path: &Path) {
    if let Some(parent) = path.parent()
        && let Ok(directory) = fs::File::open(parent)
    {
        let _ = directory.sync_all();
    }
}

/// Removes the leftovers of a bucket that was never filled or is gone.
pub(crate) fn forget(bucket: &Path) {
    let _ = fs::remove_file(sibling(bucket, RELEASED_SUFFIX));
    let _ = fs::remove_file(sibling(bucket, MANIFEST_SUFFIX));
}

/// Drops a bucket that received nothing: the folder (only if empty) and its manifest.
pub(crate) fn abandon(bucket: &Path) {
    if fs::remove_dir(bucket).is_ok() {
        forget(bucket);
    }
}

/// Marks the displaced original as redundant. Call only once the replacement is durable. A
/// failure leaves the bucket unresolved, which only keeps it longer.
pub(crate) fn release(bucket: &Path) {
    let marker = sibling(bucket, RELEASED_SUFFIX);
    // Exclusive: an existing entry under the marker's name (ours from an earlier call, or
    // anything else) is never followed or truncated. Only a regular file counts as a marker.
    if create_exclusive(&marker)
        .and_then(|file| file.sync_all())
        .is_ok()
    {
        sync_parent(&marker);
    }
}

fn sibling(bucket: &Path, suffix: &str) -> PathBuf {
    let mut name = bucket.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    bucket.with_file_name(name)
}

fn age(now: SystemTime, created: SystemTime) -> Duration {
    now.duration_since(created).unwrap_or_default()
}

fn scan(trash: &Dir) -> Result<Scan> {
    let mut scan = Scan::default();
    let entries = trash.entries().map_err(VaultError::Io)?;
    let has_file = |wanted: &str| {
        entries
            .iter()
            .any(|(name, kind)| name == wanted && *kind == Kind::File)
    };
    let has_folder = |wanted: &str| {
        entries
            .iter()
            .any(|(name, kind)| name == wanted && *kind == Kind::Dir)
    };

    for (name, kind) in &entries {
        if *kind != Kind::Dir {
            continue;
        }
        if let Some(base) = name.strip_suffix(PRUNING_SUFFIX) {
            // Only a folder our manifest vouches for is ours to finish removing, and a displaced
            // original only once it was released. Anything else is left where it is.
            let ours = parse_created(base).is_some()
                && read_manifest(trash, base).is_some_and(|kind| {
                    (kind == BucketKind::Displaced) == base.ends_with(DISPLACED_SUFFIX)
                        && (kind == BucketKind::Delete
                            || has_file(&format!("{base}{RELEASED_SUFFIX}")))
                });
            if ours {
                scan.interrupted.push(name.clone());
            }
            continue;
        }
        // Only the exact name shape we generate counts, so `2026-course` is never a bucket.
        let Some(created) = parse_created(name) else {
            continue;
        };
        // A manifest whose kind contradicts the name was not written by us for this folder.
        let manifest = read_manifest(trash, name)
            .filter(|kind| (*kind == BucketKind::Displaced) == name.ends_with(DISPLACED_SUFFIX));
        let managed = manifest.is_some();
        let displaced = match manifest {
            Some(kind) => kind == BucketKind::Displaced,
            None => name.ends_with(DISPLACED_SUFFIX),
        };
        let held = !managed || (displaced && !has_file(&format!("{name}{RELEASED_SUFFIX}")));
        let (size, empty) = trash
            .open_dir(name)
            .map_or((0, false), |dir| (dir.size(), !has_files(&dir)));
        scan.buckets.push(Bucket {
            name: name.clone(),
            created,
            displaced,
            managed,
            held,
            size,
            empty,
        });
    }
    for (name, kind) in &entries {
        if *kind != Kind::File {
            continue;
        }
        let owner = if let Some(owner) = name.strip_suffix(MANIFEST_SUFFIX) {
            owner
        } else if let Some(owner) = name.strip_suffix(RELEASED_SUFFIX) {
            // A release is ours only when a manifest sits beside it.
            if !has_file(&format!("{owner}{MANIFEST_SUFFIX}")) {
                continue;
            }
            owner
        } else if let Some(owner) = name
            .strip_prefix('.')
            .and_then(|rest| rest.strip_suffix(MANIFEST_TEMP_SUFFIX))
        {
            owner
        } else {
            continue;
        };
        if has_folder(owner) || has_folder(&format!("{owner}{PRUNING_SUFFIX}")) {
            continue;
        }
        if let Some(created) = parse_created(owner) {
            scan.stale.push((name.clone(), created));
        }
    }
    Ok(scan)
}

fn has_files(dir: &Dir) -> bool {
    dir.entries()
        .unwrap_or_default()
        .iter()
        .any(|(name, kind)| match kind {
            Kind::Dir => dir.open_dir(name).is_ok_and(|child| has_files(&child)),
            _ => true,
        })
}

/// The kind recorded in the manifest of `bucket`, or `None` when it is missing, not a regular
/// file (a symlink, folder, FIFO or device is never opened for a blocking read), or not ours.
fn read_manifest(trash: &Dir, bucket: &str) -> Option<BucketKind> {
    let text = trash
        .read_to_string(&format!("{bucket}{MANIFEST_SUFFIX}"))
        .ok()?;
    // Exactly the three lines `reserve` writes, each ended by a newline: anything missing, empty
    // or extra means the manifest is not one we wrote.
    let body = text.strip_prefix(MANIFEST_MAGIC)?.strip_prefix('\n')?;
    let (kind, rest) = body.split_once('\n')?;
    let kind = match kind.strip_prefix("kind=")? {
        "delete" => BucketKind::Delete,
        "displaced" => BucketKind::Displaced,
        _ => return None,
    };
    let original = rest.strip_prefix("original=")?.strip_suffix('\n')?;
    if original.contains('\n') || VaultPath::new(original).is_err() {
        return None;
    }
    Some(kind)
}

/// Counts older-build buckets and reports them once per vault.
fn note_legacy(trash: &Dir, buckets: &[Bucket], report: &mut PruneReport) {
    report.legacy = buckets.iter().filter(|bucket| !bucket.managed).count();
    // Exclusive creation: only the first run that gets here reports.
    if report.legacy > 0 && trash.create_new(LEGACY_NOTED, b"").is_ok() {
        report.legacy_unreported = true;
    }
}

/// Creation time from `<nanos>-<pid>-<n>[-d]`; anything else is not a bucket name.
fn parse_created(name: &str) -> Option<SystemTime> {
    let mut parts = name.split('-');
    let nanos: u64 = parts.next()?.parse().ok()?;
    parts.next()?.parse::<u64>().ok()?;
    parts.next()?.parse::<u64>().ok()?;
    match parts.next() {
        None => {}
        Some("d") if parts.next().is_none() => {}
        Some(_) => return None,
    }
    UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))
}

/// Moves the bucket to `<bucket>.pruning`, which is atomic, then deletes it. A crash after the
/// rename leaves a folder the next prune finishes; a crash before it leaves the whole bucket.
fn discard(trash: &Dir, bucket: &Bucket, report: &mut PruneReport) -> bool {
    let doomed = format!("{}{PRUNING_SUFFIX}", bucket.name);
    match trash.rename_noreplace(&bucket.name, trash, &doomed) {
        Ok(()) => {}
        // Another prune got there first or the name is taken; the scan will see it next time.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => {
            report.failed += 1;
            return false;
        }
    }
    remove_pruning(trash, &doomed, report);
    true
}

fn remove_pruning(trash: &Dir, folder: &str, report: &mut PruneReport) {
    // The rename into `.pruning` must be durable before anything in it is deleted, so a crash
    // never leaves a half-emptied folder under the bucket's own name. Checked on every attempt:
    // a retry may follow one whose sync failed.
    if trash.sync().is_err() {
        report.failed += 1;
        return;
    }
    let size = trash.open_dir(folder).map_or(0, |dir| dir.size());
    let base = folder.strip_suffix(PRUNING_SUFFIX).unwrap_or(folder);
    // The manifest outlives the folder, so an interrupted removal is still recognised as ours.
    // The folder's removal is synced before the manifest goes, so a crash never leaves a
    // folder without the manifest that marks it as ours.
    let forget = || {
        if trash.sync().is_ok() {
            let _ = trash.remove_file(&format!("{base}{RELEASED_SUFFIX}"));
            let _ = trash.remove_file(&format!("{base}{MANIFEST_SUFFIX}"));
            let _ = trash.sync();
        }
    };
    match trash.remove_tree(folder) {
        Ok(()) => {
            report.removed += 1;
            report.freed_bytes += size;
            forget();
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => forget(),
        Err(_) => report.failed += 1,
    }
}

fn collect(
    directory: &Dir,
    prefix: &str,
    files: &mut Vec<String>,
    folders: &mut Vec<String>,
) -> io::Result<()> {
    for (name, kind) in directory.entries()? {
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        match kind {
            Kind::Dir => {
                folders.push(relative.clone());
                collect(&directory.open_dir(&name)?, &relative, files, folders)?;
            }
            Kind::File => files.push(relative),
            Kind::Other => {}
        }
    }
    Ok(())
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

    fn trash(root: &Path) -> PathBuf {
        root.join(TRASH_DIR)
    }

    fn name(day: u64, suffix: &str) -> String {
        format!(
            "{}-1-0{suffix}",
            at(day).duration_since(UNIX_EPOCH).unwrap().as_nanos()
        )
    }

    /// A bucket of ours created `day` days after the epoch. A displaced one is unresolved until
    /// `release` is called.
    fn bucket(root: &Path, day: u64, suffix: &str, bytes: usize) -> PathBuf {
        let folder = trash(root).join(name(day, suffix));
        fs::create_dir_all(trash(root)).unwrap();
        let kind = if suffix.is_empty() {
            BucketKind::Delete
        } else {
            BucketKind::Displaced
        };
        reserve(&folder, kind, "Note.md").unwrap();
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Note.md"), vec![b'x'; bytes]).unwrap();
        folder
    }

    /// A bucket as an older build left it: a bare folder, no manifest.
    fn legacy(root: &Path, day: u64, suffix: &str, bytes: usize) -> PathBuf {
        let folder = trash(root).join(name(day, suffix));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Note.md"), vec![b'x'; bytes]).unwrap();
        folder
    }

    fn big() -> SystemTime {
        at(100_000)
    }

    #[test]
    fn prunes_resolved_buckets_after_the_retention_window_only() {
        let (directory, storage) = vault();
        let old = bucket(directory.path(), 1, "", 10);
        let recent = bucket(directory.path(), 20, "", 10);

        let report = storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();

        assert!(!old.exists());
        assert!(!sibling(&old, MANIFEST_SUFFIX).exists());
        assert!(recent.exists());
        assert_eq!((report.removed, report.freed_bytes), (1, 10));
        let again = storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();
        assert_eq!(again, PruneReport::default());
    }

    #[test]
    fn the_size_cap_trims_only_released_displaced_originals_oldest_first() {
        let (directory, storage) = vault();
        let first = bucket(directory.path(), 10, "-d", 100);
        release(&first);
        let second = bucket(directory.path(), 11, "-d", 100);
        release(&second);
        let third = bucket(directory.path(), 12, "-d", 100);
        release(&third);
        // Neither an ordinary deletion nor an unresolved original is evicted for size.
        let deleted = bucket(directory.path(), 9, "", 1000);
        let unresolved = bucket(directory.path(), 8, "-d", 1000);
        let policy = TrashPolicy {
            max_bytes: 150,
            ..TrashPolicy::default()
        };

        storage.prune_trash(&policy, at(13)).unwrap();

        assert!(!first.exists());
        assert!(!second.exists());
        assert!(third.exists());
        assert!(deleted.exists());
        assert!(unresolved.exists());
    }

    #[test]
    fn the_size_cap_spares_recent_buckets() {
        let (directory, storage) = vault();
        let fresh = bucket(directory.path(), 13, "-d", 100);
        release(&fresh);
        let policy = TrashPolicy {
            max_bytes: 1,
            eviction_grace: 2 * DAY,
            ..TrashPolicy::default()
        };

        storage.prune_trash(&policy, at(14)).unwrap();

        assert!(fresh.exists());
    }

    #[test]
    fn an_unresolved_original_never_expires_and_survives_empty_trash() {
        let (directory, storage) = vault();
        let unresolved = bucket(directory.path(), 1, "-d", 10);

        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let report = storage.empty_trash().unwrap();

        assert!(unresolved.join("Note.md").exists());
        assert_eq!(report.held, 1);
        assert_eq!(report.removed, 0);
    }

    #[test]
    fn a_released_displaced_original_expires_with_the_ordinary_retention() {
        let (directory, storage) = vault();
        let released = bucket(directory.path(), 1, "-d", 10);
        release(&released);

        storage
            .prune_trash(&TrashPolicy::default(), at(40))
            .unwrap();

        assert!(!released.exists());
        assert!(!sibling(&released, RELEASED_SUFFIX).exists());
    }

    #[test]
    fn a_live_save_between_manifest_and_displace_is_not_emptied() {
        let (directory, storage) = vault();
        // The writer has its manifest and folder but has not displaced anything yet.
        let folder = trash(directory.path()).join(name(5, "-d"));
        fs::create_dir_all(trash(directory.path())).unwrap();
        reserve(&folder, BucketKind::Displaced, "Note.md").unwrap();
        fs::create_dir(&folder).unwrap();

        storage.empty_trash().unwrap();
        storage.prune_trash(&TrashPolicy::default(), at(5)).unwrap();
        assert!(folder.exists());

        // The writer now displaces a mismatching original and is still unresolved.
        fs::write(folder.join("Note.md"), b"external").unwrap();
        storage.empty_trash().unwrap();
        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        assert_eq!(fs::read(folder.join("Note.md")).unwrap(), b"external");
    }

    #[test]
    fn a_manifest_without_a_folder_is_swept_only_after_the_grace_period() {
        let (directory, storage) = vault();
        fs::create_dir_all(trash(directory.path())).unwrap();
        let folder = trash(directory.path()).join(name(5, "-d"));
        reserve(&folder, BucketKind::Displaced, "Note.md").unwrap();
        // A crash while writing the manifest leaves the temporary name.
        let temporary = temporary_manifest(&trash(directory.path()).join(name(5, "")));
        fs::write(&temporary, b"partial").unwrap();

        storage.prune_trash(&TrashPolicy::default(), at(5)).unwrap();
        assert!(sibling(&folder, MANIFEST_SUFFIX).exists());
        assert!(temporary.exists());

        storage.prune_trash(&TrashPolicy::default(), at(6)).unwrap();
        assert!(!sibling(&folder, MANIFEST_SUFFIX).exists());
        assert!(!temporary.exists());
    }

    #[test]
    fn a_legacy_replace_if_bucket_survives_prune_and_empty() {
        let (directory, storage) = vault();
        let old = legacy(directory.path(), 1, "", 10);
        let old_displaced = legacy(directory.path(), 1, "-d", 10);
        // Bare holds written by 8a87e56 do not make anything ours either.
        fs::write(sibling(&old_displaced, ".hold"), b"").unwrap();

        let pruned = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let emptied = storage.empty_trash().unwrap();

        assert!(old.join("Note.md").exists());
        assert!(old_displaced.join("Note.md").exists());
        assert_eq!((pruned.removed, pruned.legacy), (0, 2));
        assert_eq!((emptied.removed, emptied.legacy), (0, 2));
    }

    #[test]
    fn the_legacy_notice_is_reported_once() {
        let (directory, storage) = vault();
        legacy(directory.path(), 1, "", 10);

        let first = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let second = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();

        assert!(first.legacy_unreported);
        assert!(!second.legacy_unreported);
        assert_eq!(second.legacy, 1);
    }

    #[test]
    fn a_legacy_bucket_can_still_be_restored() {
        let (directory, storage) = vault();
        let old = legacy(directory.path(), 1, "", 10);

        let restored = storage.restore_last_deleted().unwrap().unwrap();

        assert_eq!(restored.restored, vec![path("Note.md")]);
        assert!(directory.path().join("Note.md").exists());
        assert!(!old.exists());
    }

    #[test]
    fn foreign_folders_survive_whatever_their_name() {
        let (directory, storage) = vault();
        let course = trash(directory.path()).join("2026-course");
        let shaped = trash(directory.path()).join("5-6-7");
        let pruning = trash(directory.path()).join("manual.pruning");
        let named = trash(directory.path()).join(format!("{}.pruning", name(1, "")));
        for folder in [&course, &shaped, &pruning, &named] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("Note.md"), b"theirs").unwrap();
        }

        let pruned = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let emptied = storage.empty_trash().unwrap();

        for folder in [&course, &pruning, &named] {
            assert_eq!(fs::read(folder.join("Note.md")).unwrap(), b"theirs");
        }
        // A folder shaped like a legacy bucket is held, never removed.
        assert_eq!(fs::read(shaped.join("Note.md")).unwrap(), b"theirs");
        assert_eq!((pruned.removed, emptied.removed), (0, 0));
    }

    #[test]
    fn a_crash_after_the_rename_is_finished_by_the_next_prune() {
        let (directory, storage) = vault();
        let doomed = bucket(directory.path(), 1, "", 10);
        let halfway = sibling(&doomed, PRUNING_SUFFIX);
        fs::rename(&doomed, &halfway).unwrap();

        // Restore does not read the half-pruned folder.
        assert_eq!(storage.restore_last_deleted().unwrap(), None);
        let report = storage.prune_trash(&TrashPolicy::default(), at(2)).unwrap();

        assert!(!halfway.exists());
        assert!(!sibling(&doomed, MANIFEST_SUFFIX).exists());
        assert_eq!(report.removed, 1);
    }

    #[test]
    fn a_save_leaves_a_released_bucket_and_a_mismatch_leaves_nothing() {
        let (directory, storage) = vault();
        let note = path("Note.md");
        block_on(storage.write_atomic(&note, b"current")).unwrap();
        block_on(storage.replace_if(&note, b"other", b"new")).unwrap();
        // A mismatch is found before any bucket is made, so not even the trash is created.
        assert!(!trash(directory.path()).exists());

        block_on(storage.replace_if(&note, b"current", b"new")).unwrap();
        let found = scan(&Dir::open_root(&trash(directory.path())).unwrap()).unwrap();
        assert_eq!(found.buckets.len(), 1);
        assert!(found.buckets.iter().all(|bucket| !bucket.held));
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
        let found = scan(&Dir::open_root(&trash(directory.path())).unwrap()).unwrap();
        assert_eq!(found.buckets.len(), 1);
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
    fn a_blocked_empty_folder_is_skipped_and_its_bucket_kept() {
        let (directory, storage) = vault();
        let folder = path("Notes");
        fs::create_dir(directory.path().join("Notes")).unwrap();
        block_on(storage.delete(&folder)).unwrap();
        fs::write(directory.path().join("Notes"), b"a file now").unwrap();

        let result = storage.restore_last_deleted().unwrap().unwrap();

        assert_eq!(result.skipped, vec![folder]);
        assert!(
            scan(&Dir::open_root(&trash(directory.path())).unwrap())
                .unwrap()
                .buckets
                .iter()
                .any(|bucket| !bucket.empty || bucket.size == 0)
        );
        assert_eq!(
            fs::read(directory.path().join("Notes")).unwrap(),
            b"a file now"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_trash_is_refused() {
        let (directory, storage) = vault();
        let outside = TempDir::new().unwrap();
        fs::create_dir(outside.path().join("2026")).unwrap();
        std::os::unix::fs::symlink(outside.path(), trash(directory.path())).unwrap();

        assert!(storage.prune_trash(&TrashPolicy::default(), big()).is_err());
        assert!(storage.empty_trash().is_err());
        assert!(outside.path().join("2026").exists());
    }

    #[cfg(unix)]
    #[test]
    fn restore_never_follows_a_symlinked_parent() {
        let (directory, storage) = vault();
        let note = path("Notes/a.md");
        block_on(storage.write_atomic(&note, b"x")).unwrap();
        block_on(storage.delete(&note)).unwrap();
        let outside = TempDir::new().unwrap();
        fs::remove_dir_all(directory.path().join("Notes")).ok();
        std::os::unix::fs::symlink(outside.path(), directory.path().join("Notes")).unwrap();

        let result = storage.restore_last_deleted().unwrap().unwrap();

        assert!(result.skipped.contains(&note));
        assert!(result.restored.is_empty());
        assert!(!outside.path().join("a.md").exists());
    }

    #[test]
    fn a_vault_with_a_pre_8a87e56_trash_loses_nothing_on_open() {
        let (directory, storage) = vault();
        // The layout the old build wrote: unsuffixed delete buckets, replace_if buckets with the
        // same names (holding a mismatched original), and an old foreign folder.
        let delete = legacy(directory.path(), 1, "", 10);
        let conflict = legacy(directory.path(), 2, "", 20);
        let foreign = trash(directory.path()).join("2026-course");
        fs::create_dir_all(&foreign).unwrap();
        fs::write(foreign.join("Note.md"), b"theirs").unwrap();

        let report = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();

        assert_eq!((report.removed, report.failed), (0, 0));
        assert!(report.legacy_unreported);
        for folder in [&delete, &conflict, &foreign] {
            assert!(folder.join("Note.md").exists());
        }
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
    /// A bucket folder whose manifest name is taken by `plant`.
    fn bucket_with_manifest(root: &Path, day: u64, plant: impl FnOnce(&Path)) -> PathBuf {
        let folder = trash(root).join(name(day, ""));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Note.md"), b"keep").unwrap();
        plant(&sibling(&folder, MANIFEST_SUFFIX));
        folder
    }

    #[cfg(unix)]
    #[test]
    fn non_regular_manifests_are_not_ours_and_never_block() {
        let (directory, storage) = vault();
        let outside = TempDir::new().unwrap();
        let real = outside.path().join("manifest");
        fs::write(
            &real,
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=Note.md\n"),
        )
        .unwrap();
        let linked = bucket_with_manifest(directory.path(), 1, |manifest| {
            std::os::unix::fs::symlink(&real, manifest).unwrap();
        });
        let folder = bucket_with_manifest(directory.path(), 2, |manifest| {
            fs::create_dir(manifest).unwrap();
        });
        // A FIFO with no writer would block a plain open forever.
        let fifo = bucket_with_manifest(directory.path(), 3, |manifest| {
            rustix::fs::mknodat(
                rustix::fs::CWD,
                manifest,
                rustix::fs::FileType::Fifo,
                rustix::fs::Mode::from_bits_truncate(0o600),
                0,
            )
            .unwrap();
        });

        let pruned = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let emptied = storage.empty_trash().unwrap();

        for bucket in [&linked, &folder, &fifo] {
            assert_eq!(fs::read(bucket.join("Note.md")).unwrap(), b"keep");
        }
        assert_eq!((pruned.removed, pruned.legacy), (0, 3));
        assert_eq!(emptied.removed, 0);
        assert!(!fs::read(&real).unwrap().is_empty());
    }

    #[test]
    fn a_manifest_that_contradicts_its_folder_name_is_not_ours() {
        let (directory, storage) = vault();
        // A displaced folder vouched for by a delete manifest, and the other way round.
        let displaced = bucket_with_manifest(directory.path(), 1, |manifest| {
            fs::write(manifest, b"").unwrap();
        });
        let displaced = {
            let renamed = displaced.with_file_name(name(1, "-d"));
            fs::rename(&displaced, &renamed).unwrap();
            fs::write(
                sibling(&renamed, MANIFEST_SUFFIX),
                format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=Note.md\n"),
            )
            .unwrap();
            fs::write(sibling(&renamed, RELEASED_SUFFIX), b"").unwrap();
            renamed
        };
        let deleted = bucket_with_manifest(directory.path(), 2, |manifest| {
            fs::write(
                manifest,
                format!("{MANIFEST_MAGIC}\nkind=displaced\noriginal=Note.md\n"),
            )
            .unwrap();
        });

        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        storage.empty_trash().unwrap();

        assert!(displaced.join("Note.md").exists());
        assert!(deleted.join("Note.md").exists());
    }

    #[test]
    fn a_truncated_manifest_is_not_ours() {
        let (directory, storage) = vault();
        let folder = bucket_with_manifest(directory.path(), 1, |manifest| {
            fs::write(manifest, format!("{MANIFEST_MAGIC}\nkind=delete\n")).unwrap();
        });

        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        storage.empty_trash().unwrap();

        assert!(folder.join("Note.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_release_marker_is_never_followed() {
        let (directory, _storage) = vault();
        let folder = bucket(directory.path(), 1, "-d", 10);
        let outside = TempDir::new().unwrap();
        let victim = outside.path().join("victim");
        fs::write(&victim, b"theirs").unwrap();
        std::os::unix::fs::symlink(&victim, sibling(&folder, RELEASED_SUFFIX)).unwrap();

        release(&folder);

        assert_eq!(fs::read(&victim).unwrap(), b"theirs");
        // A symlink is not a marker, so the bucket stays unresolved.
        let found = scan(&Dir::open_root(&trash(directory.path())).unwrap()).unwrap();
        assert!(found.buckets.iter().all(|bucket| bucket.held));
    }

    #[test]
    fn a_reserved_manifest_is_never_written_through_an_existing_temporary() {
        let (directory, _storage) = vault();
        fs::create_dir_all(trash(directory.path())).unwrap();
        let folder = trash(directory.path()).join(name(1, ""));
        let temporary = temporary_manifest(&folder);
        fs::write(&temporary, b"someone else's").unwrap();

        assert!(reserve(&folder, BucketKind::Delete, "Note.md").is_err());
        assert_eq!(fs::read(&temporary).unwrap(), b"someone else's");
        assert!(!sibling(&folder, MANIFEST_SUFFIX).exists());
    }

    #[test]
    fn startup_prune_survives_every_kind_of_odd_entry() {
        let (directory, storage) = vault();
        let keep = bucket(directory.path(), 1, "-d", 10);
        fs::create_dir_all(trash(directory.path()).join(format!("{}.manifest", name(4, ""))))
            .unwrap();
        fs::write(trash(directory.path()).join("loose-file"), b"x").unwrap();
        fs::write(
            trash(directory.path()).join(format!("{}{RELEASED_SUFFIX}", name(5, ""))),
            b"",
        )
        .unwrap();

        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();

        assert!(keep.join("Note.md").exists());
        assert!(trash(directory.path()).join("loose-file").exists());
    }

    #[test]
    fn malformed_manifests_are_not_ours() {
        let bodies = [
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=\n"),
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=Note.md\nextra=1\n"),
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=Note.md\n\n"),
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=Note.md"),
            format!("{MANIFEST_MAGIC}\nkind=delete\noriginal=../escape.md\n"),
            format!("{MANIFEST_MAGIC} \nkind=delete\noriginal=Note.md\n"),
        ];
        for (day, body) in bodies.iter().enumerate() {
            let (directory, storage) = vault();
            let folder = bucket_with_manifest(directory.path(), day as u64 + 1, |manifest| {
                fs::write(manifest, body).unwrap();
            });

            let pruned = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
            storage.empty_trash().unwrap();

            assert!(folder.join("Note.md").exists(), "{body:?}");
            assert_eq!((pruned.removed, pruned.legacy), (0, 1), "{body:?}");
        }
        // The exact shape is still accepted.
        let (directory, storage) = vault();
        let folder = bucket(directory.path(), 1, "", 10);
        storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn an_unreleased_displaced_original_in_pruning_is_never_deleted() {
        let (directory, storage) = vault();
        let held = bucket(directory.path(), 1, "-d", 10);
        let halfway = sibling(&held, PRUNING_SUFFIX);
        fs::rename(&held, &halfway).unwrap();
        // A delete bucket with a contradicting manifest name is not ours either.
        let other = bucket(directory.path(), 2, "", 10);
        fs::write(
            sibling(&other, MANIFEST_SUFFIX),
            format!("{MANIFEST_MAGIC}\nkind=displaced\noriginal=Note.md\n"),
        )
        .unwrap();
        let other_halfway = sibling(&other, PRUNING_SUFFIX);
        fs::rename(&other, &other_halfway).unwrap();

        let pruned = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        let emptied = storage.empty_trash().unwrap();

        assert!(halfway.join("Note.md").exists());
        assert!(other_halfway.join("Note.md").exists());
        assert_eq!((pruned.removed, emptied.removed), (0, 0));

        // Once released, the interrupted prune is finished.
        release(&held);
        let report = storage.prune_trash(&TrashPolicy::default(), big()).unwrap();
        assert!(!halfway.exists());
        assert_eq!(report.removed, 1);
    }
}
