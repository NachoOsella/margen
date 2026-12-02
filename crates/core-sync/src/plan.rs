use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use core_vault::VaultPath;

use crate::{
    BlobCache, blob_sha,
    change::{Change, ChangeKind, detect_changes},
    conflict_copy_path,
    error::Result,
    ignore::SyncIgnore,
    jsonl::{is_study_log, merge_jsonl},
    merge::{MergeResult, merge3},
    paths::{PathSet, ancestors, identity},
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
    /// Whether `local` includes every local file. When false, a path absent locally is unknown:
    /// the planner does not act on it, and no deletion is planned in either direction.
    pub local_complete: bool,
    /// The last synced blobs. Only a state for `target` is a baseline.
    pub state: &'a SyncState,
    /// The repository and branch being compared. State updates from the plan belong to this
    /// target; when the current state names another target, call [`SyncState::retarget`] so its
    /// old entries are dropped.
    pub target: &'a SyncTarget,
    /// The remote path-to-blob tree.
    pub remote: &'a BTreeMap<VaultPath, String>,
    /// Whether `remote` includes every remote file. When false, a path absent remotely is
    /// unknown: the planner does not act on it, and no deletion is planned in either direction.
    pub remote_complete: bool,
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
    /// Action group. A conflict copy shares this value with the upload that replaces the same
    /// original path, so [`SyncPlan::abort_scope`] can link them.
    pub group: u32,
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
    /// Action group, used by [`SyncPlan::abort_scope`].
    pub group: u32,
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
    /// Same group as the upload that replaces the original path.
    pub group: u32,
    /// New path next to the original, named by [`conflict_copy_path`].
    pub path: VaultPath,
    /// The remote bytes.
    pub content: Vec<u8>,
    /// Git blob SHA of `content`.
    pub blob: String,
    /// Must be `None`: the copy path must not exist locally before it is written.
    pub expected_local_blob: Option<String>,
}

/// A plan action that failed its local precondition.
///
/// Pass the failed action to [`SyncPlan::abort_scope`] to learn which work cannot be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAction<'a> {
    /// An upload, or the upload that replaces a conflicted original.
    Upload(&'a Upload),
    /// A download.
    Download(&'a Download),
    /// The preserved remote half of a conflict.
    ConflictCopy(&'a ConflictCopy),
}

impl PlanAction<'_> {
    /// The action group. A conflict copy shares it with its source upload.
    pub fn group(self) -> u32 {
        match self {
            Self::Upload(upload) => upload.group,
            Self::Download(download) => download.group,
            Self::ConflictCopy(copy) => copy.group,
        }
    }
}

/// What a failed action forces the caller to skip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AbortScope {
    /// Groups whose local writes and downloads must be skipped. When `remote_commit` is true
    /// this includes every upload and conflict-copy group, because their remote work is cancelled.
    pub groups: BTreeSet<u32>,
    /// When true, abort the entire remote commit: skip every upload, conflict copy, and
    /// remote-side deletion. Local downloads and local deletions can still apply if their own
    /// preconditions hold.
    pub remote_commit: bool,
    /// Paths whose state updates must not be applied. This includes the failed group and, when
    /// the remote commit is cancelled, every path with pending remote work.
    pub state_paths: BTreeSet<VaultPath>,
}

impl AbortScope {
    /// Whether actions in `group` must be skipped.
    pub fn skips_group(&self, group: u32) -> bool {
        self.groups.contains(&group)
    }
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
    /// The path differs from another local or remote path only by case or Unicode
    /// normalization, or one path needs the other's name as a directory. Every action for the
    /// path is deferred.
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
    /// A conflict was deferred because a listing was incomplete. A truncated remote tree can
    /// hide an existing path that a conflict copy would replace.
    IncompleteSnapshot {
        /// The conflicted path left untouched.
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
                "{path} collides with another path by case, normalization, or file-versus-directory shape; left untouched"
            ),
            Self::ConflictCopyIgnored { path } => write!(
                f,
                "every conflict copy name for {path} is excluded by .syncignore; left untouched"
            ),
            Self::IncompleteSnapshot { path } => write!(
                f,
                "the snapshot is incomplete; the conflict at {path} is left untouched"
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
/// [`expected_remote_head`](Self::expected_remote_head) is the confirmed commit the plan was
/// based on. When [`needs_commit`](Self::needs_commit) is true the ref update must be guarded
/// against it: when the branch no longer points there, stop and build a new plan instead of
/// forcing the update. A pure pull or a state-only plan has `needs_commit == false`; there is no
/// ref update to guard, but the head still identifies the confirmed remote tree.
///
/// When [`needs_commit`](Self::needs_commit) is true, apply the lists in this order:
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
///
/// When `needs_commit` is false, there are no uploads, conflict copies, or remote deletions.
/// Apply local deletions and downloads in the same order, then apply state updates after those
/// local actions succeed. No ref update is made.
///
/// A conflict copy shares its [`group`](ConflictCopy::group) with the upload that replaces the
/// same original path. If any conflict-copy precondition fails, the whole remote commit must be
/// aborted: the original upload cannot replace the remote version when its copy was not saved.
/// [`abort_scope`](Self::abort_scope) reports the group to skip and that the remote commit is
/// cancelled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    /// The confirmed remote commit this plan was built from, if the branch has one.
    pub expected_remote_head: Option<String>,
    /// Whether the plan changes the remote tree and therefore needs a guarded ref update. False
    /// for pure pulls, state-only plans, and plans that only touch local files.
    pub needs_commit: bool,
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

    /// What to skip after `failed` did not match its local precondition.
    ///
    /// A failed upload or download skips its group. A failed action in a conflict group, and in
    /// particular a failed conflict copy, cancels the whole remote commit: no upload, conflict
    /// copy, or remote-side deletion may be applied, because replacing the original without the
    /// copy would drop the remote version. State updates for the cancelled paths must wait too.
    pub fn abort_scope(&self, failed: PlanAction<'_>) -> AbortScope {
        let group = failed.group();
        let remote_commit = self.conflict_copies.iter().any(|copy| copy.group == group);
        let mut groups = BTreeSet::from([group]);
        let mut state_paths = BTreeSet::new();

        for upload in &self.uploads {
            if upload.group == group {
                state_paths.insert(upload.path.clone());
            }
        }
        for download in &self.downloads {
            if download.group == group {
                state_paths.insert(download.path.clone());
            }
        }
        for copy in &self.conflict_copies {
            if copy.group == group {
                state_paths.insert(copy.path.clone());
            }
        }

        if remote_commit {
            groups.extend(self.uploads.iter().map(|upload| upload.group));
            groups.extend(self.conflict_copies.iter().map(|copy| copy.group));
            state_paths.extend(self.uploads.iter().map(|upload| upload.path.clone()));
            state_paths.extend(self.conflict_copies.iter().map(|copy| copy.path.clone()));
            state_paths.extend(
                self.deletions
                    .iter()
                    .filter(|deletion| deletion.side == Side::Remote)
                    .map(|deletion| deletion.path.clone()),
            );
        }

        AbortScope {
            groups,
            remote_commit,
            state_paths,
        }
    }
}

/// Builds the plan for one sync batch.
///
/// The local files and remote tree are compared with the last synced blobs for
/// [`PlanInput::target`]. A state recorded for another target is not a baseline. Ignored paths
/// and paths that collide by case, normalization, or file-versus-directory shape are skipped in
/// every direction. When either snapshot is incomplete, a path absent from that side is left
/// untouched and no deletion is planned in either direction. Every conflict is then deferred
/// with [`Warning::IncompleteSnapshot`], because a truncated remote tree can hide a file that a
/// conflict copy would replace; non-conflicting additions and edits whose paths are present in
/// the snapshot still proceed. Local files over [`MAX_SYNC_BYTES`] produce a
/// [`Warning::FileTooLarge`] and no upload.
///
/// A conflicted file is merged when its extension is in [`PlanInput::merge_extensions`], it has
/// no NUL bytes, a base is available, and all three versions are UTF-8. Otherwise the remote
/// version is saved as a conflict copy and the local version is uploaded. Conflict copy names
/// avoid case and normalization aliases, including directory spellings, and file-versus-directory
/// collisions;
/// names excluded by `.syncignore` are skipped, and if no allowed name remains the path is
/// deferred with a warning. If either side of a conflict, or a merge result, is too large to
/// upload, the path is left alone.
///
/// The two study logs, [`REVIEWS_LOG_PATH`](crate::REVIEWS_LOG_PATH) and
/// [`EXAMS_LOG_PATH`](crate::EXAMS_LOG_PATH), are the exception: their lines are events, so a
/// conflict is reconciled with [`merge_jsonl`](crate::merge_jsonl) and never becomes a conflict
/// copy. An edit concurrent with a deletion on the other side keeps the edited side's events, as
/// [`detect_changes`](crate::detect_changes) already does for a note.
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
///     local_complete: true,
///     state: &state,
///     target: &target,
///     remote: &remote,
///     remote_complete: true,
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
    let local_view = LocalView {
        by_path: &local,
        blobs: &local_blobs,
    };

    let changes = detect_changes(&local_blobs, input.state, input.target, input.remote);
    let ambiguous = ambiguous_paths(
        &changes,
        &local_blobs,
        input.remote,
        input.ignore,
        input.local_complete,
        input.remote_complete,
    );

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
    let mut next_group = 0u32;

    for change in changes {
        let path = change.path;
        if ambiguous.contains(&path) {
            plan.warnings.push(Warning::PathCollision { path });
            continue;
        }
        if input.ignore.is_file_ignored(&path) {
            continue;
        }

        if !snapshot_allows(
            change.kind,
            &path,
            &local_blobs,
            input.remote,
            input.local_complete,
            input.remote_complete,
        ) {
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
                let group = next_group;
                next_group += 1;
                if push_upload(
                    &mut plan,
                    group,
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
                let group = next_group;
                next_group += 1;
                plan.downloads.push(Download {
                    group,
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
                if !(input.local_complete && input.remote_complete) {
                    plan.warnings.push(Warning::IncompleteSnapshot { path });
                    continue;
                }
                let group = next_group;
                next_group += 1;
                plan_conflict(
                    &mut plan,
                    group,
                    &path,
                    &local_view,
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
    plan.needs_commit = !plan.uploads.is_empty()
        || !plan.conflict_copies.is_empty()
        || plan
            .deletions
            .iter()
            .any(|deletion| deletion.side == Side::Remote);
    Ok(plan)
}

/// Whether the current snapshots are trustworthy enough to act on this change.
///
/// A path absent from an incomplete side is unknown, so it gets no action. A deletion also
/// requires both snapshots to be complete; a partial listing must never imply that a file was
/// deleted on the other side.
fn snapshot_allows(
    kind: ChangeKind,
    path: &VaultPath,
    local: &BTreeMap<VaultPath, String>,
    remote: &BTreeMap<VaultPath, String>,
    local_complete: bool,
    remote_complete: bool,
) -> bool {
    let local_absent = !local.contains_key(path);
    let remote_absent = !remote.contains_key(path);
    if (local_absent && !local_complete) || (remote_absent && !remote_complete) {
        return false;
    }
    (local_complete && remote_complete)
        || !matches!(kind, ChangeKind::LocalDeleted | ChangeKind::RemoteDeleted)
}

/// Marks every path that differs only by case from another path, or that needs another path's
/// name as a directory, and cannot be resolved by a planned local deletion.
fn ambiguous_paths(
    changes: &[Change],
    local: &BTreeMap<VaultPath, String>,
    remote: &BTreeMap<VaultPath, String>,
    ignore: &SyncIgnore,
    local_complete: bool,
    remote_complete: bool,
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
            if ancestors(path).any(|ancestor| dir_aliases.contains(&identity(ancestor))) {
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
        if ignore.is_file_ignored(&change.path)
            || !snapshot_allows(
                change.kind,
                &change.path,
                local,
                remote,
                local_complete,
                remote_complete,
            )
        {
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

/// Local files and their blobs, grouped so conflict planning stays within the argument limit.
struct LocalView<'a, 'b> {
    by_path: &'a BTreeMap<&'b VaultPath, &'b LocalFile>,
    blobs: &'a BTreeMap<VaultPath, String>,
}

fn plan_conflict(
    plan: &mut SyncPlan,
    group: u32,
    path: &VaultPath,
    local: &LocalView<'_, '_>,
    input: &PlanInput<'_>,
    taken: &mut BTreeSet<VaultPath>,
    updates: &mut BTreeMap<VaultPath, Option<String>>,
) -> Result<()> {
    let Some(file) = local.by_path.get(path) else {
        return Ok(());
    };
    let Some(local_blob) = local.blobs.get(path) else {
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

    if is_study_log(path) {
        plan_study_log(
            plan,
            group,
            path,
            StudyLogSides {
                local: &file.content,
                local_blob,
                remote: remote_content,
                remote_blob,
            },
            updates,
        );
        return Ok(());
    }

    if let Some(merged) = merged_text(path, &file.content, remote_content, input) {
        let content = merged.into_bytes();
        let blob = blob_sha(&content);
        if push_upload(
            plan,
            group,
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
        group,
        path.clone(),
        file.content.clone(),
        local_blob.clone(),
        local_blob.clone(),
    ) {
        return Ok(());
    }
    taken.insert(copy_path.clone());
    plan.conflict_copies.push(ConflictCopy {
        group,
        path: copy_path.clone(),
        content: remote_content.clone(),
        blob: remote_blob.clone(),
        expected_local_blob: None,
    });
    updates.insert(path.clone(), Some(local_blob.clone()));
    updates.insert(copy_path, Some(remote_blob.clone()));
    Ok(())
}

/// The two versions of an append-only study log and the blobs they hash to.
struct StudyLogSides<'a> {
    local: &'a [u8],
    local_blob: &'a str,
    remote: &'a [u8],
    remote_blob: &'a str,
}

/// Reconciles the two versions of an append-only study log line by line.
///
/// The union keeps every event from both devices and updates the baseline to the merged blob, so
/// the next sync converges instead of merging again. When the remote log already holds every
/// event, the plan pulls it; otherwise it uploads the merged log. A study log never gets a
/// conflict copy: the log is the history, and a copy would hide events from the scheduler.
fn plan_study_log(
    plan: &mut SyncPlan,
    group: u32,
    path: &VaultPath,
    sides: StudyLogSides<'_>,
    updates: &mut BTreeMap<VaultPath, Option<String>>,
) {
    let merged = merge_jsonl(sides.local, sides.remote);
    if merged == sides.remote {
        // The remote side is the union; pull it without a ref update.
        plan.downloads.push(Download {
            group,
            path: path.clone(),
            blob: sides.remote_blob.to_owned(),
            expected_local_blob: Some(sides.local_blob.to_owned()),
        });
        updates.insert(path.clone(), Some(sides.remote_blob.to_owned()));
        return;
    }

    let blob = blob_sha(&merged);
    if push_upload(
        plan,
        group,
        path.clone(),
        merged,
        blob.clone(),
        sides.local_blob.to_owned(),
    ) {
        updates.insert(path.clone(), Some(blob));
    }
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
    group: u32,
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
        group,
        path,
        content,
        blob,
        expected_local_blob,
    });
    true
}
