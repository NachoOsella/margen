use std::collections::{BTreeMap, BTreeSet};

use core_vault::VaultPath;

use crate::{SyncState, SyncTarget};

/// What happened to one path since its last synced blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Both sides already agree, or both deleted the path. Nothing to transfer.
    Unchanged,
    /// The path exists locally and has never synced; it is not on the remote side.
    LocalAdded,
    /// The path exists on both sides, but only the local blob differs from the base.
    LocalModified,
    /// The path existed at the base and is gone locally, while the remote side kept it.
    LocalDeleted,
    /// The path exists remotely and has never synced; it is not on the local side.
    RemoteAdded,
    /// The path exists on both sides, but only the remote blob differs from the base.
    RemoteModified,
    /// The path existed at the base and is gone remotely, while the local side kept it.
    RemoteDeleted,
    /// Both sides changed the path to different blobs. The plan must preserve both versions
    /// unless a base allows a merge.
    BothModified,
}

impl ChangeKind {
    /// Whether both sides changed the path, so the plan must merge or preserve a copy.
    pub fn is_conflict(self) -> bool {
        matches!(self, Self::BothModified)
    }
}

/// One path and its classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Path relative to the vault root.
    pub path: VaultPath,
    /// What changed.
    pub kind: ChangeKind,
}

/// Classifies every path that appears locally, remotely, or in the sync state for `target`.
///
/// The result is sorted by path and includes [`ChangeKind::Unchanged`] entries, so a caller can
/// report why a path needed no work. Entries that only exist in the state are classified too:
/// when both sides deleted the path, it comes back as unchanged and the caller may forget it.
///
/// # Targets
///
/// A state recorded for another repository or branch, or with no target yet, is not a baseline.
/// In that case the state's paths and blobs are ignored entirely: the comparison sees only local
/// and remote paths, so local-only paths are additions, remote-only paths are additions on the
/// other side, and no deletion is inferred. Paths that changed on both sides still come back as
/// [`ChangeKind::BothModified`], because without a common ancestor the caller cannot choose.
///
/// # Deletions against edits
///
/// With no third side, a deletion and an edit are both "changes"; this function resolves them in
/// favor of the edit. A path deleted locally but edited remotely is [`ChangeKind::RemoteModified`]
/// and is downloaded again. A path deleted remotely but edited locally is
/// [`ChangeKind::LocalModified`] and is uploaded again. Neither returns a conflict, and neither
/// side loses the edit.
pub fn detect_changes(
    local: &BTreeMap<VaultPath, String>,
    state: &SyncState,
    target: &SyncTarget,
    remote: &BTreeMap<VaultPath, String>,
) -> Vec<Change> {
    let baseline = state.matches_target(target);
    let mut paths: BTreeSet<&VaultPath> = local.keys().chain(remote.keys()).collect();
    if baseline {
        paths.extend(state.paths());
    }

    paths
        .into_iter()
        .map(|path| {
            let base = if baseline { state.blob(path) } else { None };
            Change {
                path: path.clone(),
                kind: classify(
                    local.get(path).map(String::as_str),
                    base,
                    remote.get(path).map(String::as_str),
                ),
            }
        })
        .collect()
}

/// Classifies one path. `None` means the path is absent from that side; `base` is the blob from
/// [`SyncState`].
///
/// Two different blobs with no base (both sides added the path) and two different edited blobs
/// over a base both return [`ChangeKind::BothModified`]: the caller has no common ancestor, or
/// no way to tell which edit is newer, and must preserve both versions.
pub fn classify(local: Option<&str>, base: Option<&str>, remote: Option<&str>) -> ChangeKind {
    match (local, base, remote) {
        (None, None, None) => ChangeKind::Unchanged,
        (Some(_), None, None) => ChangeKind::LocalAdded,
        (None, None, Some(_)) => ChangeKind::RemoteAdded,
        (Some(local), None, Some(remote)) => {
            if local == remote {
                // Both sides added the same bytes.
                ChangeKind::Unchanged
            } else {
                ChangeKind::BothModified
            }
        }
        // Both sides deleted the path.
        (None, Some(_), None) => ChangeKind::Unchanged,
        (None, Some(base), Some(remote)) => {
            if remote == base {
                ChangeKind::LocalDeleted
            } else {
                // The remote edit wins over the local deletion.
                ChangeKind::RemoteModified
            }
        }
        (Some(local), Some(base), remote) => match remote {
            None => {
                if local == base {
                    ChangeKind::RemoteDeleted
                } else {
                    // The local edit wins over the remote deletion.
                    ChangeKind::LocalModified
                }
            }
            Some(remote) => {
                if local == base {
                    if remote == base {
                        ChangeKind::Unchanged
                    } else {
                        ChangeKind::RemoteModified
                    }
                } else if remote == base {
                    ChangeKind::LocalModified
                } else if local == remote {
                    // Both sides made the same edit.
                    ChangeKind::Unchanged
                } else {
                    ChangeKind::BothModified
                }
            }
        },
    }
}
