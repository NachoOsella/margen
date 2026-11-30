use std::fmt;

use core_vault::{VaultError, VaultPath};

/// Result of a sync logic operation.
pub type Result<T> = std::result::Result<T, SyncError>;

/// Something the sync logic could not read or build.
#[derive(Debug)]
pub enum SyncError {
    /// The sync state file is not valid JSON.
    State(serde_json::Error),
    /// The sync state file uses a format version this build does not know.
    StateVersion { found: u32, supported: u32 },
    /// The sync state records a repository without a branch, or the reverse.
    StateTarget,
    /// A path recorded in the sync state is not a valid vault path.
    StatePath { path: String, source: VaultError },
    /// A `.syncignore` pattern, or the combined matcher, is invalid.
    Ignore {
        /// The line that failed, or `None` when the combined matcher failed.
        line: Option<String>,
        source: ignore::Error,
    },
    /// A derived path, such as a conflict copy, is not a valid vault path.
    InvalidPath(VaultError),
    /// No conflict copy name is possible because a parent directory is a file or is a case
    /// alias of another directory.
    ConflictCopyUnavailable { path: VaultPath },
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State(error) => write!(f, "sync state is not valid JSON: {error}"),
            Self::StateVersion { found, supported } => write!(
                f,
                "sync state version {found} is not supported; this build reads version {supported}"
            ),
            Self::StateTarget => {
                write!(f, "sync state must record both a repository and a branch")
            }
            Self::StatePath { path, source } => {
                write!(f, "sync state path {path:?} is not a vault path: {source}")
            }
            Self::Ignore {
                line: Some(line),
                source,
            } => write!(f, "invalid .syncignore pattern {line:?}: {source}"),
            Self::Ignore { line: None, source } => {
                write!(f, "invalid .syncignore matcher: {source}")
            }
            Self::InvalidPath(source) => source.fmt(f),
            Self::ConflictCopyUnavailable { path } => write!(
                f,
                "cannot name a conflict copy of {path}: a parent directory collides with a file or a case alias"
            ),
        }
    }
}

impl std::error::Error for SyncError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::State(error) => Some(error),
            Self::StateVersion { .. } | Self::StateTarget => None,
            Self::StatePath { source, .. } | Self::InvalidPath(source) => Some(source),
            Self::Ignore { source, .. } => Some(source),
            Self::ConflictCopyUnavailable { .. } => None,
        }
    }
}
