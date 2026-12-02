//! Vaults: open a folder of Markdown notes, read and write its files, save atomically, and
//! report changes made outside the app.
//!
//! The crate keeps Rune out and reaches the filesystem, the network and credentials through the
//! interfaces each platform provides, so it compiles for `wasm32-unknown-unknown`.
//!
//! - [`VaultPath`] is the only accepted way to name a file inside a vault.
//! - [`Storage`] is the asynchronous interface desktop and web storage share.
//! - [`LocalFs`] implements it for a folder on disk. It is not part of the wasm build.
//! - [`VaultTree`] turns a listing into the sorted folder tree the file explorer renders.

mod error;
mod path;
mod storage;
mod tree;

#[cfg(not(target_arch = "wasm32"))]
mod dirhandle;
#[cfg(not(target_arch = "wasm32"))]
mod local;
#[cfg(not(target_arch = "wasm32"))]
mod trash;

pub use error::{Result, VaultError};
pub use path::VaultPath;
pub use storage::{Entry, ReplaceOutcome, Storage};
pub use tree::{Node, SortOrder, TreeOptions, VaultTree};

#[cfg(not(target_arch = "wasm32"))]
pub use local::LocalFs;
#[cfg(not(target_arch = "wasm32"))]
pub use trash::{PruneReport, Restored, TrashPolicy};

/// Folder inside the vault that receives deleted notes. Each deletion gets its own subfolder
/// there, and [`Storage::list`] never reports the trash.
pub const TRASH_DIR: &str = ".trash";
