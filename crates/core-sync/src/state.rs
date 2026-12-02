use std::collections::BTreeMap;

use core_vault::VaultPath;
use serde::{Deserialize, Serialize};

use crate::error::{Result, SyncError};

/// Where the vault keeps the last synced blob of each path.
///
/// It lives under `.app/local/`, which never syncs, because the state records what this device
/// last saw rather than a version of the note.
pub const SYNC_STATE_PATH: &str = ".app/local/sync-state.json";

/// Format version written to `.app/local/sync-state.json`.
const STATE_VERSION: u32 = 1;

/// The repository and branch a [`SyncState`] belongs to.
///
/// Switching either one invalidates every recorded blob: paths from one repository say nothing
/// about the other, and a deletion must never be inferred across targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncTarget {
    /// GitHub repository, for example `owner/vault`.
    pub repository: String,
    /// Branch, for example `main`.
    pub branch: String,
}

impl SyncTarget {
    /// A repository and branch pair.
    pub fn new(repository: impl Into<String>, branch: impl Into<String>) -> Self {
        Self {
            repository: repository.into(),
            branch: branch.into(),
        }
    }
}

/// The last synced git blob SHA of every path in the vault, for one repository and branch.
///
/// The state is the base of the next three-way merge: a path whose local and remote blobs both
/// differ from its recorded blob changed on both sides. It lives in
/// `.app/local/sync-state.json` and is deliberately small, because only hashes are stored; the
/// contents those hashes name belong in `.app/cache/`. Neither folder syncs.
///
/// A state whose [`target`](Self::target) does not match the current repository and branch is not
/// a baseline. [`detect_changes`](crate::detect_changes) then compares local and remote from
/// scratch and never infers a deletion.
///
/// ```
/// use core_sync::{SyncState, SyncTarget};
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Notes/Today.md").unwrap();
/// let target = SyncTarget::new("owner/vault", "main");
/// let mut state = SyncState::new();
/// state.set_target(target.clone());
/// state.set_blob(&note, "3b18e512dba79e4c8300dd08aeb37f8e728b8dad");
///
/// let json = state.to_json().unwrap();
/// assert!(json.contains("owner/vault"));
/// assert_eq!(SyncState::from_json(&json).unwrap(), state);
/// assert!(state.matches_target(&target));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    /// The repository and branch the recorded blobs belong to, when the state has been claimed.
    target: Option<SyncTarget>,
    /// Sorted so the file is stable and easy to diff.
    files: BTreeMap<VaultPath, String>,
}

impl SyncState {
    /// An empty state, before a target has been chosen.
    pub fn new() -> Self {
        Self::default()
    }

    /// The repository and branch the recorded blobs belong to.
    pub fn target(&self) -> Option<&SyncTarget> {
        self.target.as_ref()
    }

    /// Claims the state for a target without changing the recorded blobs.
    ///
    /// Prefer [`retarget`](Self::retarget) when switching to a different repository or branch.
    pub fn set_target(&mut self, target: SyncTarget) {
        self.target = Some(target);
    }

    /// Switches to another repository or branch and forgets every recorded blob.
    pub fn retarget(&mut self, target: SyncTarget) {
        self.target = Some(target);
        self.files.clear();
    }

    /// Whether the recorded blobs are a baseline for `target`.
    pub fn matches_target(&self, target: &SyncTarget) -> bool {
        self.target.as_ref() == Some(target)
    }

    /// The last synced blob SHA of `path`.
    pub fn blob(&self, path: &VaultPath) -> Option<&str> {
        self.files.get(path).map(String::as_str)
    }

    /// Records the blob SHA that local and remote now agree on.
    pub fn set_blob(&mut self, path: &VaultPath, blob: impl Into<String>) {
        self.files.insert(path.clone(), blob.into());
    }

    /// Forgets a path, after both sides deleted it or it stopped syncing.
    pub fn remove(&mut self, path: &VaultPath) -> Option<String> {
        self.files.remove(path)
    }

    /// Every recorded path, sorted.
    pub fn paths(&self) -> impl Iterator<Item = &VaultPath> {
        self.files.keys()
    }

    /// Every recorded blob SHA, in path order and with duplicates.
    pub fn blobs(&self) -> impl Iterator<Item = &str> {
        self.files.values().map(String::as_str)
    }

    /// Number of recorded paths.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether no path has synced yet.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Reads the JSON kept at [`SYNC_STATE_PATH`].
    ///
    /// A missing version means the first format; unknown fields are ignored. A path that is not
    /// a vault path rejects the file instead of silently dropping the entry, because losing a
    /// base would turn the next edit into a conflict. A state with only one of `repository` and
    /// `branch` is corrupt and is rejected; a state with neither is simply not a baseline.
    pub fn from_json(text: &str) -> Result<Self> {
        let file: StateFile = serde_json::from_str(text).map_err(SyncError::State)?;
        if file.version != STATE_VERSION {
            return Err(SyncError::StateVersion {
                found: file.version,
                supported: STATE_VERSION,
            });
        }

        let target = match (file.repository, file.branch) {
            (None, None) => None,
            (Some(repository), Some(branch)) => Some(SyncTarget { repository, branch }),
            _ => return Err(SyncError::StateTarget),
        };

        let mut state = Self {
            target,
            files: BTreeMap::new(),
        };
        for (raw, blob) in file.files {
            let path = VaultPath::new(&raw).map_err(|source| SyncError::StatePath {
                path: raw.clone(),
                source,
            })?;
            state.files.insert(path, blob);
        }
        Ok(state)
    }

    /// Writes the JSON to keep at [`SYNC_STATE_PATH`], sorted by path.
    pub fn to_json(&self) -> Result<String> {
        let files: BTreeMap<&str, &str> = self
            .files
            .iter()
            .map(|(path, blob)| (path.as_str(), blob.as_str()))
            .collect();
        let (repository, branch) = match &self.target {
            Some(target) => (
                Some(target.repository.as_str()),
                Some(target.branch.as_str()),
            ),
            None => (None, None),
        };
        serde_json::to_string(&StateFileRef {
            version: STATE_VERSION,
            repository,
            branch,
            files,
        })
        .map_err(SyncError::State)
    }
}

#[derive(Deserialize)]
struct StateFile {
    #[serde(default = "state_version")]
    version: u32,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct StateFileRef<'a> {
    version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<&'a str>,
    files: BTreeMap<&'a str, &'a str>,
}

fn state_version() -> u32 {
    STATE_VERSION
}
