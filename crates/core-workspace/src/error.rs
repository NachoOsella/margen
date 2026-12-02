//! Errors from workspace operations.

use std::fmt;

use core_config::ConfigError;
use core_vault::{VaultError, VaultPath};

use crate::bookmarks::BookmarksError;

/// Result of a workspace operation.
pub type Result<T> = std::result::Result<T, WorkspaceError>;

/// Something a workspace operation could not do.
#[derive(Debug)]
pub enum WorkspaceError {
    /// The storage refused an operation.
    Vault(VaultError),
    /// `.app/settings.toml` is not valid TOML.
    Config(ConfigError),
    /// `.app/bookmarks.toml` is not the format this build understands.
    Bookmarks(BookmarksError),
    /// A template insertion offset does not land between two characters.
    NotCharBoundary { path: VaultPath, offset: usize },
    /// A rewritten link target cannot be written safely in its wikilink or YAML scalar syntax.
    UnsafeLinkTarget {
        path: VaultPath,
        target: String,
        reason: &'static str,
    },
    /// The file changed on disk after the workspace read it, so the edit was not applied.
    ChangedOnDisk { path: VaultPath },
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vault(error) => error.fmt(f),
            Self::Config(error) => error.fmt(f),
            Self::Bookmarks(error) => error.fmt(f),
            Self::NotCharBoundary { path, offset } => {
                write!(f, "byte {offset} is not a character boundary in {path}")
            }
            Self::UnsafeLinkTarget {
                path,
                target,
                reason,
            } => write!(
                f,
                "cannot write the link target {target:?} in {path}: {reason}"
            ),
            Self::ChangedOnDisk { path } => {
                write!(f, "{path} changed on disk; reload it before editing")
            }
        }
    }
}

impl std::error::Error for WorkspaceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Vault(error) => Some(error),
            Self::Config(error) => Some(error),
            Self::Bookmarks(error) => Some(error),
            Self::NotCharBoundary { .. }
            | Self::UnsafeLinkTarget { .. }
            | Self::ChangedOnDisk { .. } => None,
        }
    }
}

impl From<VaultError> for WorkspaceError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

impl From<ConfigError> for WorkspaceError {
    fn from(error: ConfigError) -> Self {
        Self::Config(error)
    }
}

impl From<BookmarksError> for WorkspaceError {
    fn from(error: BookmarksError) -> Self {
        Self::Bookmarks(error)
    }
}
