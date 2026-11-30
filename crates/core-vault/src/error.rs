use std::fmt;
use std::io;

use crate::VaultPath;

/// Result of a vault or storage operation.
pub type Result<T> = std::result::Result<T, VaultError>;

/// Something a vault operation could not do.
#[derive(Debug)]
pub enum VaultError {
    /// The string is not a normalized path relative to the vault root.
    InvalidPath { path: String, reason: &'static str },
    /// The vault has no entry at this path.
    NotFound { path: VaultPath },
    /// The operation would overwrite an entry that already exists.
    AlreadyExists { path: VaultPath },
    /// A note read as text is not valid UTF-8.
    NotUtf8 { path: VaultPath },
    /// The path contains a symlink, which storage operations refuse to follow.
    Symlink { path: VaultPath },
    /// The platform refused the filesystem operation.
    Io(io::Error),
}

impl VaultError {
    /// Maps an I/O failure, translating a missing file into [`VaultError::NotFound`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn io(path: &VaultPath, error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::NotFound {
            Self::NotFound { path: path.clone() }
        } else {
            Self::Io(error)
        }
    }
}

pub(crate) fn invalid_path(path: &str, reason: &'static str) -> VaultError {
    VaultError::InvalidPath {
        path: path.to_owned(),
        reason,
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath { path, reason } => {
                write!(f, "invalid vault path {path:?}: {reason}")
            }
            Self::NotFound { path } => write!(f, "the vault has no {path}"),
            Self::AlreadyExists { path } => write!(f, "{path} already exists"),
            Self::NotUtf8 { path } => write!(f, "{path} is not valid UTF-8"),
            Self::Symlink { path } => write!(f, "refusing to follow the symlink at {path}"),
            Self::Io(error) => write!(f, "storage error: {error}"),
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
