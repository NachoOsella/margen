//! Changes made to the vault outside the app.

use core_vault::VaultPath;

/// One change to the vault, as a watcher or another window reports it.
///
/// [`Workspace::apply`](crate::Workspace::apply) folds a batch into the path cache and the index.
/// Renaming or deleting a folder is reported as one change for the folder path; every entry below
/// it moves or goes with the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// A new file. Folders need no report: the files created inside them add the folder to the
    /// workspace cache.
    Created(VaultPath),
    /// New contents for an existing file.
    Modified(VaultPath),
    /// A file or folder that no longer exists.
    Deleted(VaultPath),
    /// A file or folder that moved.
    Renamed { from: VaultPath, to: VaultPath },
    /// The watcher lost events or the backend asked for a rescan.
    ///
    /// The workspace lists the vault again, drops entries that disappeared and re-reads notes,
    /// because the storage does not promise change timestamps it can trust.
    Rescan,
}
