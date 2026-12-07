//! App-level vault operations for Margen: loading a vault into the index, applying changes made
//! outside the app, renames with link rewriting, daily notes, templates, attachments, pinned
//! bookmarks and trash restoration.
//!
//! The crate composes [`core_vault::Storage`], [`core_index::Index`], [`core_config::Settings`]
//! and the Markdown parser behind [`core_index`]. It keeps Rune out and builds for
//! `wasm32-unknown-unknown`; the native file watcher is behind `cfg(not(target_arch = "wasm32"))`.
//!
//! ```
//! use core_workspace::{Timestamp, render_template};
//!
//! let now = Timestamp::from_unix_seconds(0);
//! assert_eq!(now.format_date("dddd, MMMM D, YYYY"), "Thursday, January 1, 1970");
//! assert_eq!(
//!     render_template("{{date}} · {{title}}", "Note", now),
//!     "1970-01-01 · Note"
//! );
//! ```
//!
//! # What the workspace owns
//!
//! - The note index, rebuilt from the storage when the workspace loads, or taken from a caller
//!   that already read the vault and reconciled against the listing it read (see
//!   [`Workspace::load_seeded`]).
//! - The settings read from `.app/settings.toml`, with [`core_config::Settings::default`] when
//!   the file is missing.
//! - A path cache of every file and folder, so unique names and existence checks do not hit the
//!   storage on each call.
//!
//! # Changes and renames
//!
//! [`Workspace::apply`] folds [`Change`]s reported by the watcher or another window into the cache
//! and the index; a [`Change::Rescan`] relists the vault after lost events. [`Workspace::rename`]
//! moves a note or folder and rewrites links only when their resolution changes, using the source
//! spans from [`core_index`], so headings and aliases stay untouched. A rename verifies every note
//! it may rewrite against the storage first and can return a [`RewritePlan`] for
//! [`Workspace::apply_rewrites`] when a later write fails.
//!
//! # Bookmarks, templates and trash
//!
//! [`Workspace::load_bookmarks`] and [`Workspace::save_bookmarks`] keep `.app/bookmarks.toml`, and
//! [`Bookmarks::retarget_rename`] follows pinned notes and folders when a rename moves them.
//! [`Workspace::list_templates`] lists the Markdown files the command palette can insert, and
//! [`Workspace::render_template_file`] renders one with the supported variables. On native
//! targets, `Workspace::<LocalFs>::list_trash` lists the deletions waiting in `.trash/` and
//! [`Workspace::restore_trashed`] puts one back without replacing a live note: a taken name gets
//! a ` 1`, ` 2` suffix.
//!
//! # Clock
//!
//! Daily notes and template variables take a [`Timestamp`] instead of reading the system clock,
//! so the caller decides what "today" is and tests stay deterministic.

mod bookmarks;
mod change;
mod clock;
mod error;
mod link_mention;
mod links;
mod ops;
mod rename;
mod template;
mod trash;
mod workspace;

#[cfg(not(target_arch = "wasm32"))]
pub mod watch;

pub use bookmarks::{BOOKMARKS_PATH, Bookmark, Bookmarks, BookmarksError};
pub use change::Change;
pub use clock::Timestamp;
pub use error::{Result, WorkspaceError};
pub use link_mention::{link_mention_in_source, note_link};
pub use ops::DailyNote;
pub use rename::{RenameReport, RewritePlan, RewriteReport};
pub use template::render_template;
pub use trash::TrashItem;
pub use workspace::Workspace;
