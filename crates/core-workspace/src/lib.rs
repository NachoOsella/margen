//! App-level vault operations for Margen: loading a vault into the index, folding changes made
//! outside the app back into it, and renaming notes and folders.
//!
//! The crate composes [`core_vault::Storage`], [`core_index::Index`] and [`core_config::Settings`].
//! It keeps Rune out and builds for `wasm32-unknown-unknown`; the native file watcher arrives with
//! its own module.
//!
//! ```
//! use core_workspace::Timestamp;
//!
//! let now = Timestamp::from_unix_seconds(0);
//! assert_eq!(now.format_date("dddd, MMMM D, YYYY"), "Thursday, January 1, 1970");
//! ```
//!
//! # What the workspace owns
//!
//! - The note index, rebuilt from the storage when the workspace loads.
//! - The settings read from `.app/settings.toml`, with [`Settings::default`] when the file is
//!   missing.
//! - A path cache of every file and folder, so unique names and existence checks do not hit the
//!   storage on each call.
//!
//! # Changes and renames
//!
//! [`Workspace::apply`] folds [`Change`]s reported by another window or the watcher into the cache
//! and the index. [`Workspace::rename`] moves a note or folder and rewrites inbound links using
//! the source spans in [`core_index::Index::inbound_occurrences`], so headings and aliases stay
//! untouched and only the target text changes.
//!
//! # Clock
//!
//! Operations that need the date take a [`Timestamp`] instead of reading the system clock, so the
//! caller decides what "today" is and tests stay deterministic.

mod change;
mod clock;
mod error;
mod links;
mod rename;
mod workspace;

pub use change::Change;
pub use clock::Timestamp;
pub use error::{Result, WorkspaceError};
pub use rename::RenameReport;
pub use workspace::Workspace;
