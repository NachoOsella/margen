use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use core_vault::VaultPath;

use crate::{
    BlobCache, blob_sha,
    change::{ChangeKind, detect_changes},
    conflict_copy_path,
    error::Result,
    ignore::SyncIgnore,
    merge::{MergeResult, merge3},
    state::SyncState,
};

/// Largest content the planner uploads, in bytes: 50 MB, counted as 50 MiB like the rest of the
/// workspace.
///
/// The GitHub blob API accepts more, but the PRD limits sync to 50 MB and asks for a warning
/// instead of an upload. Larger files stay local until the user excludes them or moves them out
/// of the vault.
pub const MAX_SYNC_BYTES: u64 = 50 * 1024 * 1024;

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
    /// The last synced blob of each path.
    pub state: &'a SyncState,
    /// The remote path-to-blob tree.
    pub remote: &'a BTreeMap<VaultPath, String>,
    /// Contents of the base blobs named by `state`, keyed by blob SHA. A missing entry only
    /// prevents a merge; the plan falls back to a conflict copy.
    pub bases: &'a BlobCache,
    /// Contents of remote blobs, keyed by blob SHA. Required for the remote side of every
    /// [`ChangeKind::BothModified`] path, because the planner cannot merge or copy bytes it has
    /// not read.
    pub remote_contents: &'a BlobCache,
    /// The parsed `.syncignore` rules.
    pub ignore: &'a SyncIgnore,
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
}

/// A remote file to fetch by blob and write locally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Download {
    /// Destination path, relative to the vault root.
    pub path: VaultPath,
    /// Git blob SHA to fetch.
    pub blob: String,
}

/// A path to delete on one side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    /// Path to remove.
    pub path: VaultPath,
    /// The side holding the copy.
    pub side: Side,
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
        }
    }
}

/// The work one sync batch has to do.
///
/// Apply the lists in this order:
///
/// 1. [`conflict_copies`](Self::conflict_copies): write each copy locally and push it, so the
///    remote version is preserved before anything replaces it.
/// 2. [`uploads`](Self::uploads): write the bytes locally when they changed (a merge result) and
///    push them.
/// 3. [`downloads`](Self::downloads): fetch each blob and write it locally.
/// 4. [`deletions`](Self::deletions): delete on the named side; local deletions go through
///    `Storage::delete` into `.trash`.
///
/// Only the caller can update [`SyncState`], and only after the remote ref update succeeds. The
/// plan holds no state changes because a rejected push must leave the base untouched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    /// Local changes to push, including merge results.
    pub uploads: Vec<Upload>,
    /// Remote changes to write locally.
    pub downloads: Vec<Download>,
    /// Paths to remove.
    pub deletions: Vec<Deletion>,
    /// Remote versions preserved under a new path.
    pub conflict_copies: Vec<ConflictCopy>,
    /// Work skipped to avoid loss or a rejected upload.
    pub warnings: Vec<Warning>,
}

impl SyncPlan {
    /// Whether the plan has no transfer or deletion to apply. Warnings do not make it non-empty.
    pub fn is_empty(&self) -> bool {
        self.uploads.is_empty()
            && self.downloads.is_empty()
            && self.deletions.is_empty()
            && self.conflict_copies.is_empty()
    }
}

/// Builds the plan for one sync batch.
///
/// The local files and remote tree are compared with the last synced blobs. Ignored paths are
/// skipped entirely: they are not uploaded, downloaded, or deleted. Local files over
/// [`MAX_SYNC_BYTES`] produce a [`Warning::FileTooLarge`] and no upload. A conflicted note is
/// merged when a base and both sides are available as UTF-8 text; otherwise the remote version is
/// saved as a conflict copy and the local version is uploaded. If either side of a conflict, or a
/// merge result, is too large to upload, the plan leaves the path alone and warns.
///
/// # Errors
///
/// Returns an error only when the conflict copy cannot be named, which happens when `date` has
/// characters that vault paths forbid.
///
/// ```
/// use std::collections::BTreeMap;
/// use core_sync::{LocalFile, PlanInput, SyncIgnore, SyncState, plan_changes};
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Today.md").unwrap();
/// let local = [LocalFile {
///     path: note,
///     content: b"first\n".to_vec(),
/// }];
/// let state = SyncState::new();
/// let remote = BTreeMap::new();
/// let bases = BTreeMap::new();
/// let remote_contents = BTreeMap::new();
/// let ignore = SyncIgnore::empty();
///
/// let plan = plan_changes(&PlanInput {
///     local: &local,
///     state: &state,
///     remote: &remote,
///     bases: &bases,
///     remote_contents: &remote_contents,
///     ignore: &ignore,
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

    let changes = detect_changes(&local_blobs, input.state, input.remote);
    let mut taken: BTreeSet<VaultPath> = local_blobs
        .keys()
        .chain(input.remote.keys())
        .chain(input.state.paths())
        .cloned()
        .collect();
    let mut plan = SyncPlan::default();

    for change in changes {
        if change.kind == ChangeKind::Unchanged || input.ignore.is_file_ignored(&change.path) {
            continue;
        }

        match change.kind {
            ChangeKind::Unchanged => {}
            ChangeKind::LocalAdded | ChangeKind::LocalModified => {
                let Some(file) = local.get(&change.path) else {
                    continue;
                };
                let Some(blob) = local_blobs.get(&change.path) else {
                    continue;
                };
                push_upload(&mut plan, change.path, file.content.clone(), blob.clone());
            }
            ChangeKind::LocalDeleted => plan.deletions.push(Deletion {
                path: change.path,
                side: Side::Remote,
            }),
            ChangeKind::RemoteAdded | ChangeKind::RemoteModified => {
                let Some(blob) = input.remote.get(&change.path) else {
                    continue;
                };
                plan.downloads.push(Download {
                    path: change.path,
                    blob: blob.clone(),
                });
            }
            ChangeKind::RemoteDeleted => plan.deletions.push(Deletion {
                path: change.path,
                side: Side::Local,
            }),
            ChangeKind::BothModified => {
                plan_conflict(
                    &mut plan,
                    &change.path,
                    &local,
                    &local_blobs,
                    input,
                    &mut taken,
                )?;
            }
        }
    }

    Ok(plan)
}

fn plan_conflict(
    plan: &mut SyncPlan,
    path: &VaultPath,
    local: &BTreeMap<&VaultPath, &LocalFile>,
    local_blobs: &BTreeMap<VaultPath, String>,
    input: &PlanInput<'_>,
    taken: &mut BTreeSet<VaultPath>,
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
        push_upload(plan, path.clone(), content, blob);
        return Ok(());
    }

    let copy_path = conflict_copy_path(path, input.date, taken)?;
    taken.insert(copy_path.clone());
    plan.conflict_copies.push(ConflictCopy {
        path: copy_path,
        content: remote_content.clone(),
        blob: remote_blob.clone(),
    });
    push_upload(plan, path.clone(), file.content.clone(), local_blob.clone());
    Ok(())
}

/// The merged text when a base, both sides, and the cached base content all line up.
fn merged_text(
    path: &VaultPath,
    ours: &[u8],
    theirs: &[u8],
    input: &PlanInput<'_>,
) -> Option<String> {
    let base_blob = input.state.blob(path)?;
    let base = input.bases.get(base_blob)?;
    if blob_sha(base) != base_blob {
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

fn push_upload(plan: &mut SyncPlan, path: VaultPath, content: Vec<u8>, blob: String) -> bool {
    let size = u64::try_from(content.len()).unwrap_or(u64::MAX);
    if size > MAX_SYNC_BYTES {
        plan.warnings.push(Warning::FileTooLarge { path, size });
        return false;
    }
    plan.uploads.push(Upload {
        path,
        content,
        blob,
    });
    true
}
