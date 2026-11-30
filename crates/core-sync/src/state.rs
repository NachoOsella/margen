use std::collections::BTreeMap;

use core_vault::VaultPath;
use serde::{Deserialize, Serialize};

use crate::error::{Result, SyncError};

/// Where the vault keeps the last synced blob of each path.
pub const SYNC_STATE_PATH: &str = ".app/sync-state.json";

/// Format version written to `.app/sync-state.json`.
const STATE_VERSION: u32 = 1;

/// The last synced git blob SHA of every path in the vault.
///
/// The state is the base of the next three-way merge: a path whose local and remote blobs both
/// differ from its recorded blob changed on both sides. It lives in `.app/sync-state.json` and is
/// deliberately small, because only hashes are stored; the contents those hashes name belong in
/// a cache.
///
/// ```
/// use core_sync::SyncState;
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Notes/Today.md").unwrap();
/// let mut state = SyncState::new();
/// state.set_blob(&note, "3b18e512dba79e4c8300dd08aeb37f8e728b8dad");
///
/// let json = state.to_json().unwrap();
/// assert!(json.contains("Notes/Today.md"));
/// assert_eq!(SyncState::from_json(&json).unwrap(), state);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    /// Sorted so the file is stable and easy to diff.
    files: BTreeMap<VaultPath, String>,
}

impl SyncState {
    /// An empty state, as before the first sync.
    pub fn new() -> Self {
        Self::default()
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
    /// base would turn the next edit into a conflict.
    pub fn from_json(text: &str) -> Result<Self> {
        let file: StateFile = serde_json::from_str(text).map_err(SyncError::State)?;
        if file.version != STATE_VERSION {
            return Err(SyncError::StateVersion {
                found: file.version,
                supported: STATE_VERSION,
            });
        }

        let mut state = Self::new();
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
        serde_json::to_string(&StateFileRef {
            version: STATE_VERSION,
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
    files: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct StateFileRef<'a> {
    version: u32,
    files: BTreeMap<&'a str, &'a str>,
}

fn state_version() -> u32 {
    STATE_VERSION
}
