//! Sync logic for a Markdown vault connected to a GitHub repository.
//!
//! The crate is the Rune-free, network-free half of `core-sync`. It keeps the last synced blob
//! of each path, applies `.syncignore`, and classifies what changed locally and remotely. Merge
//! and plan building are added on top of this foundation. Reading and writing files, calling
//! GitHub, storing credentials, and the device clock stay outside; the crate builds for native
//! and `wasm32-unknown-unknown`.
//!
//! ```
//! use std::collections::BTreeMap;
//! use core_sync::{ChangeKind, SyncState, detect_changes};
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Today.md").unwrap();
//! let mut local = BTreeMap::new();
//! local.insert(note, "first draft\n".to_owned());
//!
//! let changes = detect_changes(&local, &SyncState::new(), &BTreeMap::new());
//! assert_eq!(changes.len(), 1);
//! assert_eq!(changes[0].kind, ChangeKind::LocalAdded);
//! ```
//!
//! # What the state stores
//!
//! `.app/sync-state.json` holds a version and a sorted map from vault path to the git blob SHA of
//! the version both sides last agreed on:
//!
//! ```json
//! {"version":1,"files":{"Notes/Today.md":"3b18e512dba79e4c8300dd08aeb37f8e728b8dad"}}
//! ```
//!
//! The content behind a base SHA belongs in `.app/cache/`, which never syncs. The state records
//! what this device last saw, not a version of the note; keeping it per device is the caller's
//! responsibility.

mod blob;
mod change;
mod error;
mod ignore;
mod state;

pub use blob::{BlobCache, blob_sha};
pub use change::{Change, ChangeKind, classify, detect_changes};
pub use error::{Result, SyncError};
pub use ignore::{SYNCIGNORE_PATH, SyncIgnore};
pub use state::{SYNC_STATE_PATH, SyncState};
