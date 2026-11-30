use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use core_vault::VaultPath;

use crate::{
    BlobCache, blob_sha,
    change::{Change, ChangeKind, detect_changes},
    conflict_copy_path,
    error::Result,
    ignore::SyncIgnore,
    merge::{MergeResult, merge3},
    paths::{PathSet, ancestors, fold},
    state::{SyncState, SyncTarget},
};

/// Largest content the planner uploads, in bytes: 50 MB, counted as 50 MiB like the rest of the
/// workspace.
///
/// The GitHub blob API accepts more, but the PRD limits sync to 50 MB and asks for a warning
/// instead of an upload. Larger files stay local until the user excludes them or moves them out
/// of the vault.
pub const MAX_SYNC_BYTES: u64 = 50 * 1024 * 1024;

/// Extensions whose files are merged line by line when both sides changed them.
///
/// The caller supplies the list through [`PlanInput::merge_extensions`], so a vault can add a
/// text format or remove one. Extensions are written without the dot and compared without case.
/// A conflicting file outside the list, or one with a NUL byte, keeps both versions as a conflict
/// copy instead of being merged.
pub const MERGEABLE_EXTENSIONS: &[&str] = &["md", "txt", "canvas", "json", "toml", "yaml", "csv"];

/// How many numbered conflict copy names to try before deferring because `.syncignore` excludes
/// every one of them.
const MAX_CONFLICT_COPY_ATTEMPTS: usize = 100;

/// A local file handed to the planner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFile {
    /// Path relative to the vault root.
    pub path: VaultPath,
    /// Raw bytes; a note is UTF-8, an attachment is not necessarily.
    pub content: Vec<u8>,
}

/// Everything [`plan_changes`] needs to compare one vault with its remote.
#[derive(Clone, Debug)]
pub struct PlanInput<'a> {
    /// Files listed locally, with contents. Ignored files may be included; the planner skips
    /// them.
    pub local: &'a [LocalFile],
    /// The last synced blobs. Only a state for `target` is a baseline.
    pub state: &'a SyncState,
    /// The repository and branch being compared. State updates from the plan belong to this
    /// target; when the current state names another target, call [`SyncState::retarget`] so its
    /// old entries are dropped.
    pub target: &'a SyncTarget,
    /// The remote path-to-blob tree.
    pub remote: &'a BTreeMap<VaultPath, String>,
    /// The commit the remote tree was read from, when the branch has one. The plan is only safe
    /// to apply while the ref still points here. `None` means the branch is unborn, so the ref
    /// must still be missing when it is created.
    pub remote_head: Option<&'a str>,
    /// Contents of the base blobs named by `state`, keyed by blob SHA. A missing entry only
    /// prevents a merge; the plan falls back to a conflict copy.
    pub bases: &'a BlobCache,
    /// Contents of remote blobs, keyed by blob SHA. Required for the remote side of every
    /// [`ChangeKind::BothModified`] path, because the planner cannot merge or copy bytes it has
    /// not read.
    pub remote_contents: &'a BlobCache,
    /// The parsed `.syncignore` rules.
    pub ignore: &'a SyncIgnore,
    /// Extensions that may be merged as text, without the dot. See [`MERGEABLE_EXTENSIONS`].
    pub merge_extensions: &'a [&'a str],
    /// The `YYYY-MM-DD` date used in conflict copy names.
    pub date: &'a str,
}

/// Which side a deletion applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Remove the local file through `Storage::delete`, which moves it to `.trash`. A sync never
    /// destroys content outright.
    Local,
    /// Remove the path from the remote tree in the next commit.
    Remote,
}

/// A file to write locally, if its bytes differ, and then push to the remote tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    /// Destination path, relative to the vault root.
    pub path: VaultPath,
    /// Final bytes both sides should hold, already merged when a merge succeeded.
    pub content: Vec<u8>,
    /// Git blob SHA of `content`.
    pub blob: String,
    /// Blob the current local file must have. A changed or missing file aborts this path before
    /// it is replaced.
    pub expected_local_blob: String,
}

/// A remote file to fetch by blob and write locally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// Destination path, relative to the vault root.
    pub path: VaultPath,
    /// Git blob SHA to fetch.
    pub blob: String,
    /// Blob the current local file must have, or `None` when the path must not exist.
    pub expected_local_blob: Option<String>,
}

/// A path to delete on one side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    /// Path to remove.
    pub path: VaultPath,
    /// The side holding the copy.
    pub side: Side,
    /// For a local deletion, the blob the file must still have. Remote deletions do not touch the
    /// local tree, so they expect nothing there.
    pub expected_local_blob: Option<String>,
}

/// The remote version of a note saved under a new name so no edit is lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictCopy {
    /// New path next to the original, named by [`conflict_copy_path`].
    pub path: VaultPath,
    /// The remote bytes.
    pub content: Vec<u8>,
    /// Git blob SHA of `content`.
    pub blob: String,
    /// Must be `None`: the copy path must not exist locally before it is written.
    pub expected_local_blob: Option<String>,
}

/// One path's new baseline after a plan is applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateUpdate {
    /// Both sides now agree on this blob.
    Set {
        /// Path relative to the vault root.
        path: VaultPath,
        /// Agreed git blob SHA.
        blob: String,
    },
    /// Both sides deleted the path, so the baseline goes away.
    Remove {
        /// Path relative to the vault root.
        path: VaultPath,
    },
}

/// Something the plan left alone to avoid data loss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Too large to upload. The file stays local; the user can exclude it or move it out of the
    /// vault.
    FileTooLarge {
        /// The path that stayed local.
        path: VaultPath,
        /// Its size in bytes.
        size: u64,
    },
    /// A conflicted path had no remote content in [`PlanInput::remote_contents`], so the planner
    /// could not merge it or save a copy. Both sides stay as they are.
    RemoteContentUnavailable {
        /// The conflicted path.
        path: VaultPath,
    },
    /// The path differs from another local or remote path only by case, or one path needs the
    /// other's name as a directory. Every action for the path is deferred.
    PathCollision {
        /// The ambiguous path.
        path: VaultPath,
    },
    /// Every conflict copy name the planner tried is excluded by `.syncignore`. The original
    /// path was left untouched so the remote version is not replaced without a copy.
    ConflictCopyIgnored {
        /// The conflicted path whose copy could not be named.
        path: VaultPath,
    },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileTooLarge { path, size } => write!(
                f,
                "{path} is {size} bytes, over the {MAX_SYNC_BYTES}-byte sync limit; not uploaded"
            ),
            Self::RemoteContentUnavailable { path } => write!(
                f,
                "the remote content of {path} is unavailable; leaving both versions untouched"
            ),
            Self::PathCollision { path } => write!(
                f,
                "{path} collides with another path by case or file-versus-directory shape; left untouched"
            ),
            Self::ConflictCopyIgnored { path } => write!(
                f,
                "every conflict copy name for {path} is excluded by .syncignore; left untouched"
            ),
        }
    }
}

/// The work one sync batch has to do.
///
/// Every local write and local deletion carries an expected local blob: `None` means the path
/// must be absent, `Some(sha)` means its current contents must hash to `sha`. The caller checks
/// that precondition immediately before touching the path and aborts that path when it does not
/// hold, so a plan made from an older listing cannot overwrite an edit.
///
/// [`expected_remote_head`](Self::expected_remote_head) is the commit the plan was based on. The
/// ref update must be guarded against it: when the branch no longer points there, stop and build
/// a new plan instead of forcing the update.
///
/// Apply the lists in this order:
///
/// 1. Check [`expected_remote_head`](Self::expected_remote_head). A mismatch stops the whole
///    plan.
/// 2. Apply local [`deletions`](Self::deletions) first. They free paths that a
///    [`downloads`](Self::downloads) entry needs when the remote replaces a local file with a
///    directory.
/// 3. Write [`conflict_copies`](Self::conflict_copies) locally. Include them in the remote
///    commit before, or in the same commit as, the uploads that replace the original paths, so
///    the remote version is never dropped without a copy.
/// 4. Write [`uploads`](Self::uploads) locally and include them in the guarded remote commit.
/// 5. Apply [`downloads`](Self::downloads): fetch each blob and write it locally.
/// 6. Apply remote [`deletions`](Self::deletions) in the same guarded ref update.
/// 7. Apply [`state_updates`](Self::state_updates) only after the remote ref update succeeds.
///    If it is rejected, keep the old state and build a new plan. Apply a path's update only
///    when every action for that path succeeded; an aborted path keeps its old baseline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    /// The remote commit this plan was built from, if the branch has one.
    pub expected_remote_head: Option<String>,
    /// Local changes to push, including merge results.
    pub uploads: Vec<Upload>,
    /// Remote changes to write locally.
    pub downloads: Vec<Download>,
    /// Paths to remove. Local-side deletions come before downloads when applying.
    pub deletions: Vec<Deletion>,
    /// Remote versions preserved under a new path.
    pub conflict_copies: Vec<ConflictCopy>,
    /// New baselines for every path that converges. Ignored, warned, and deferred paths are
    /// absent.
    pub state_updates: Vec<StateUpdate>,
    /// Work skipped to avoid loss or a rejected upload.
    pub warnings: Vec<Warning>,
}

impl SyncPlan {
    /// Whether the plan has no transfer or deletion to apply. Warnings, the head check, and
    /// state updates do not make it non-empty.
    pub fn is_empty(&self) -> bool {
        self.uploads.is_empty()
            && self.downloads.is_empty()
            && self.deletions.is_empty()
            && self.conflict_copies.is_empty()
    }
}

/// Builds the plan for one sync batch.
///
/// The local files and remote tree are compared with the last synced blobs for
/// [`PlanInput::target`]. A state recorded for another target is not a baseline. Ignored paths
/// and paths that collide by case or file-versus-directory shape are skipped in every direction.
/// Local files over [`MAX_SYNC_BYTES`] produce a [`Warning::FileTooLarge`] and no upload.
///
/// A conflicted file is merged when its extension is in [`PlanInput::merge_extensions`], it has
/// no NUL bytes, a base is available, and all three versions are UTF-8. Otherwise the remote
/// version is saved as a conflict copy and the local version is uploaded. Conflict copy names
/// avoid case aliases, including directory spellings, and file-versus-directory collisions;
/// names excluded by `.syncignore` are skipped, and if no allowed name remains the path is
/// deferred with a warning. If either side of a conflict, or a merge result, is too large to
/// upload, the path is left alone.
///
/// A remote file that needs the name of a local directory is deferred as a
/// [`Warning::PathCollision`], because the plan cannot remove empty directories. The opposite
/// direction, a local file that a downloaded directory must replace, is resolved by applying
/// the local deletion before the download.
///
/// [`SyncPlan::state_updates`] records the agreed blob for every path that converges, including
/// uploads, downloads, identical edits, and paths deleted on both sides. Ignored, warned, and
/// deferred paths get no update.
///
/// # Errors
///
/// Returns an error when the conflict copy cannot be named: `date` has characters that vault
/// paths forbid, or a parent directory collides with a file or a case alias. The latter is
/// normally deferred earlier as a [`Warning::PathCollision`].
///
/// ```
/// use std::collections::BTreeMap;
/// use core_sync::{
///     LocalFile, MERGEABLE_EXTENSIONS, PlanInput, SyncIgnore, SyncState, SyncTarget,
///     plan_changes,
/// };
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Today.md").unwrap();
/// let local = [LocalFile {
///     path: note,
///     content: b"first\n".to_vec(),
/// }];
/// let state = SyncState::new();
/// let target = SyncTarget::new("owner/vault", "main");
/// let remote = BTreeMap::new();
/// let bases = BTreeMap::new();
/// let remote_contents = BTreeMap::new();
/// let ignore = SyncIgnore::empty();
///
/// let plan = plan_changes(&PlanInput {
///     local: &local,
///     state: &state,
///     target: &target,
///     remote: &remote,
///     remote_head: None,
///     bases: &bases,
///     remote_contents: &remote_contents,
///     ignore: &ignore,
///     merge_extensions: MERGEABLE_EXTENSIONS,
///     date: "2026-11-29",
/// })
/// .unwrap();
///
/// assert_eq!(plan.uploads.len(), 1);
/// assert_eq!(plan.uploads[0].content, b"first\n");
/// ```
pub fn plan_changes(input: &PlanInput<'_>) -> Result<SyncPlan> {
    let local: BTreeMap<&VaultPath, &LocalFile> =
        input.local.iter().map(|file| (&file.path, file)).collect();
    let local_blobs: BTreeMap<VaultPath, String> = input
        .local
        .iter()
        .map(|file| (file.path.clone(), blob_sha(&file.content)))
        .collect();

    let changes = detect_changes(&local_blobs, input.state, input.target, input.remote);
    let ambiguous = ambiguous_paths(&changes, &local_blobs, input.remote, input.ignore);

    let mut taken: BTreeSet<VaultPath> = local_blobs
        .keys()
        .chain(input.remote.keys())
        .cloned()
        .collect();
    let mut plan = SyncPlan {
        expected_remote_head: input.remote_head.map(str::to_owned),
        ..SyncPlan::default()
    };
    let mut updates: BTreeMap<VaultPath, Option<String>> = BTreeMap::new();

    for change in changes {
        let path = change.path;
        if ambiguous.contains(&path) {
            plan.warnings.push(Warning::PathCollision { path });
            continue;
        }
        if input.ignore.is_file_ignored(&path) {
            continue;
        }

        match change.kind {
            ChangeKind::Unchanged => {
                if let Some(blob) = local_blobs.get(&path) {
                    updates.insert(path, Some(blob.clone()));
                } else {
                    // Both sides deleted the path and the baseline can be forgotten.
                    updates.insert(path, None);
                }
            }
            ChangeKind::LocalAdded | ChangeKind::LocalModified => {
                let Some(file) = local.get(&path) else {
                    continue;
                };
                let Some(blob) = local_blobs.get(&path) else {
                    continue;
                };
                if push_upload(
                    &mut plan,
                    path.clone(),
                    file.content.clone(),
                    blob.clone(),
                    blob.clone(),
                ) {
                    updates.insert(path, Some(blob.clone()));
                }
            }
            ChangeKind::LocalDeleted => {
                plan.deletions.push(Deletion {
                    path: path.clone(),
                    side: Side::Remote,
                    expected_local_blob: None,
                });
                updates.insert(path, None);
            }
            ChangeKind::RemoteAdded | ChangeKind::RemoteModified => {
                let Some(blob) = input.remote.get(&path) else {
                    continue;
                };
                plan.downloads.push(Download {
                    path: path.clone(),
                    blob: blob.clone(),
                    expected_local_blob: local_blobs.get(&path).cloned(),
                });
                updates.insert(path, Some(blob.clone()));
            }
            ChangeKind::RemoteDeleted => {
                plan.deletions.push(Deletion {
                    path: path.clone(),
                    side: Side::Local,
                    expected_local_blob: local_blobs.get(&path).cloned(),
                });
                updates.insert(path, None);
            }
            ChangeKind::BothModified => {
                plan_conflict(
                    &mut plan,
                    &path,
                    &local,
                    &local_blobs,
                    input,
                    &mut taken,
                    &mut updates,
                )?;
            }
        }
    }

    plan.state_updates = updates
        .into_iter()
        .map(|(path, blob)| match blob {
            Some(blob) => StateUpdate::Set { path, blob },
            None => StateUpdate::Remove { path },
        })
        .collect();
    Ok(plan)
}

/// Marks every path that differs only by case from another path, or that needs another path's
/// name as a directory, and cannot be resolved by a planned local deletion.
fn ambiguous_paths(
    changes: &[Change],
    local: &BTreeMap<VaultPath, String>,
    remote: &BTreeMap<VaultPath, String>,
    ignore: &SyncIgnore,
) -> BTreeSet<VaultPath> {
    let mut paths = PathSet::new();
    for path in local.keys() {
        paths.insert(path);
    }
    for path in remote.keys() {
        paths.insert(path);
    }

    let mut ambiguous = BTreeSet::new();
    for group in paths.alias_groups() {
        ambiguous.extend(group.iter().cloned());
    }
    let dir_aliases = paths.dir_alias_keys();
    if !dir_aliases.is_empty() {
        for path in local.keys().chain(remote.keys()) {
            if ancestors(path).any(|ancestor| dir_aliases.contains(&fold(ancestor))) {
                ambiguous.insert(path.clone());
            }
        }
    }

    let pairs = paths.file_dir_pairs();
    if pairs.is_empty() {
        return ambiguous;
    }

    // A pair is resolved only when the local side is already scheduled to delete the blocking
    // path and the other side is scheduled to download the path that needs its name. Applying
    // local deletions first makes that safe.
    let mut local_deletes = BTreeSet::new();
    let mut downloads = BTreeSet::new();
    for change in changes {
        if ignore.is_file_ignored(&change.path) {
            continue;
        }
        match change.kind {
            ChangeKind::RemoteDeleted => {
                local_deletes.insert(change.path.clone());
            }
            ChangeKind::RemoteAdded | ChangeKind::RemoteModified => {
                downloads.insert(change.path.clone());
            }
            _ => {}
        }
    }

    // Deferring one path can break a pair that looked resolvable, so repeat until stable.
    let mut changed = true;
    while changed {
        changed = false;
        for (ancestor, descendant) in &pairs {
            if ambiguous.contains(ancestor) || ambiguous.contains(descendant) {
                if ambiguous.insert(ancestor.clone()) {
                    changed = true;
                }
                if ambiguous.insert(descendant.clone()) {
                    changed = true;
                }
                continue;
            }

            let ancestor_local = local.contains_key(ancestor);
            let ancestor_remote = remote.contains_key(ancestor);
            let descendant_local = local.contains_key(descendant);
            let descendant_remote = remote.contains_key(descendant);

            // Only a local file becoming a directory is safe: deleting the file frees the name
            // for the download. The reverse would need the empty directory removed, so it stays
            // a collision.
            let resolved = ancestor_local
                && !ancestor_remote
                && local_deletes.contains(ancestor)
                && descendant_remote
                && !descendant_local
                && downloads.contains(descendant);
            if !resolved {
                if ambiguous.insert(ancestor.clone()) {
                    changed = true;
                }
                if ambiguous.insert(descendant.clone()) {
                    changed = true;
                }
            }
        }
    }

    ambiguous
}

fn plan_conflict(
    plan: &mut SyncPlan,
    path: &VaultPath,
    local: &BTreeMap<&VaultPath, &LocalFile>,
    local_blobs: &BTreeMap<VaultPath, String>,
    input: &PlanInput<'_>,
    taken: &mut BTreeSet<VaultPath>,
    updates: &mut BTreeMap<VaultPath, Option<String>>,
) -> Result<()> {
    let Some(file) = local.get(path) else {
        return Ok(());
    };
    let Some(local_blob) = local_blobs.get(path) else {
        return Ok(());
    };
    let Some(remote_blob) = input.remote.get(path) else {
        return Ok(());
    };
    let Some(remote_content) = input.remote_contents.get(remote_blob) else {
        plan.warnings
            .push(Warning::RemoteContentUnavailable { path: path.clone() });
        return Ok(());
    };
    // A content-addressed cache must match its key, or the copy would preserve the wrong bytes.
    if blob_sha(remote_content) != *remote_blob {
        plan.warnings
            .push(Warning::RemoteContentUnavailable { path: path.clone() });
        return Ok(());
    }

    let ours_size = u64::try_from(file.content.len()).unwrap_or(u64::MAX);
    let theirs_size = u64::try_from(remote_content.len()).unwrap_or(u64::MAX);
    let mut too_large = false;
    if ours_size > MAX_SYNC_BYTES {
        plan.warnings.push(Warning::FileTooLarge {
            path: path.clone(),
            size: ours_size,
        });
        too_large = true;
    }
    if theirs_size > MAX_SYNC_BYTES {
        plan.warnings.push(Warning::FileTooLarge {
            path: path.clone(),
            size: theirs_size,
        });
        too_large = true;
    }
    if too_large {
        // Uploading the local side now would replace the remote side without a copy that also
        // fits the limit. Leave both versions in place.
        return Ok(());
    }

    if let Some(merged) = merged_text(path, &file.content, remote_content, input) {
        let content = merged.into_bytes();
        let blob = blob_sha(&content);
        if push_upload(
            plan,
            path.clone(),
            content,
            blob.clone(),
            local_blob.clone(),
        ) {
            updates.insert(path.clone(), Some(blob));
        }
        return Ok(());
    }

    let Some(copy_path) = allowed_conflict_copy(path, input, taken)? else {
        plan.warnings
            .push(Warning::ConflictCopyIgnored { path: path.clone() });
        return Ok(());
    };

    // The size checks above guarantee the local side fits, so this only fails on a future
    // limit change. Adding the copy only after the upload succeeds keeps the plan consistent.
    if !push_upload(
        plan,
        path.clone(),
        file.content.clone(),
        local_blob.clone(),
        local_blob.clone(),
    ) {
        return Ok(());
    }
    taken.insert(copy_path.clone());
    plan.conflict_copies.push(ConflictCopy {
        path: copy_path.clone(),
        content: remote_content.clone(),
        blob: remote_blob.clone(),
        expected_local_blob: None,
    });
    updates.insert(path.clone(), Some(local_blob.clone()));
    updates.insert(copy_path, Some(remote_blob.clone()));
    Ok(())
}

/// The first conflict copy name that is not excluded by `.syncignore`.
fn allowed_conflict_copy(
    path: &VaultPath,
    input: &PlanInput<'_>,
    taken: &mut BTreeSet<VaultPath>,
) -> Result<Option<VaultPath>> {
    let mut candidate = conflict_copy_path(path, input.date, taken)?;
    for _ in 0..MAX_CONFLICT_COPY_ATTEMPTS {
        if !input.ignore.is_file_ignored(&candidate) {
            return Ok(Some(candidate));
        }
        taken.insert(candidate);
        candidate = conflict_copy_path(path, input.date, taken)?;
    }
    Ok(None)
}

/// The merged text when the extension is mergeable, a base, both sides, and the cached base
/// content all line up.
fn merged_text(
    path: &VaultPath,
    ours: &[u8],
    theirs: &[u8],
    input: &PlanInput<'_>,
) -> Option<String> {
    if !is_mergeable_extension(path, input.merge_extensions) {
        return None;
    }
    if !input.state.matches_target(input.target) {
        return None;
    }
    let base_blob = input.state.blob(path)?;
    let base = input.bases.get(base_blob)?;
    if blob_sha(base) != base_blob || base.contains(&0) || ours.contains(&0) || theirs.contains(&0)
    {
        return None;
    }
    let base = std::str::from_utf8(base).ok()?;
    let ours = std::str::from_utf8(ours).ok()?;
    let theirs = std::str::from_utf8(theirs).ok()?;
    match merge3(base, ours, theirs) {
        MergeResult::Merged(text) => Some(text),
        MergeResult::Conflict => None,
    }
}

fn is_mergeable_extension(path: &VaultPath, extensions: &[&str]) -> bool {
    let name = path.as_str().rsplit('/').next().unwrap_or_default();
    let extension = match name.rfind('.') {
        Some(0) | None => return false,
        Some(dot) => &name[dot + 1..],
    };
    extensions
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(extension))
}

fn push_upload(
    plan: &mut SyncPlan,
    path: VaultPath,
    content: Vec<u8>,
    blob: String,
    expected_local_blob: String,
) -> bool {
    let size = u64::try_from(content.len()).unwrap_or(u64::MAX);
    if size > MAX_SYNC_BYTES {
        plan.warnings.push(Warning::FileTooLarge { path, size });
        return false;
    }
    plan.uploads.push(Upload {
        path,
        content,
        blob,
        expected_local_blob,
    });
    true
}
