//! Sync logic for a Markdown vault connected to a GitHub repository.
//!
//! The crate is the Rune-free, network-free half of `core-sync`. It compares a local listing and
//! a remote tree with the last synced blob of each path, merges notes that changed on both sides,
//! and returns a [`SyncPlan`] the platform code applies. Reading and writing files, calling
//! GitHub, storing credentials, and the device clock stay outside; the crate builds for native
//! and `wasm32-unknown-unknown`.
//!
//! The pieces, in the order a sync uses them:
//!
//! - [`SyncState`] keeps the last synced git blob SHA per path in
//!   `.app/local/sync-state.json`, for one [`SyncTarget`] (repository and branch).
//! - [`SyncIgnore`] applies `.syncignore` with `.gitignore` rules, plus the reserved
//!   `.app/local/` and `.app/cache/` trees.
//! - [`detect_changes`] classifies every path as unchanged, added, modified, deleted, or
//!   [`ChangeKind::BothModified`] when both sides changed it. A state for another target is not
//!   a baseline, so no deletion is inferred.
//! - [`merge3`] merges text over the last synced version. A conflict falls back to
//!   [`conflict_copy_path`], which preserves the remote version next to the note without using a
//!   case alias or a file-versus-directory collision. The study logs use [`merge_jsonl`] instead:
//!   their lines are events, so both devices' lines are kept without a conflict copy.
//! - [`plan_changes`] turns the comparison into uploads, downloads, deletions, conflict copies,
//!   state updates, and warnings. Each local write and deletion carries the blob it expects to
//!   find; the plan also carries the remote head it was based on, whether it needs a commit, and
//!   action groups that tie a conflict copy to its source upload.
//! - [`stale_cache_blobs`] names the base blobs in `.app/cache/` that the current state no longer
//!   references, so a caller can prune them without removing a merge base.
//! - [`diff_lines`] produces a line diff with hunks and 1-based line numbers for version history
//!   and conflict views.
//! - [`commit_message`] formats the batch commit.
//!
//! ```
//! use std::collections::BTreeMap;
//! use core_sync::{ChangeKind, SyncState, SyncTarget, detect_changes};
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Today.md").unwrap();
//! let mut local = BTreeMap::new();
//! local.insert(note, "first draft\n".to_owned());
//! let target = SyncTarget::new("owner/vault", "main");
//!
//! let changes = detect_changes(&local, &SyncState::new(), &target, &BTreeMap::new());
//! assert_eq!(changes.len(), 1);
//! assert_eq!(changes[0].kind, ChangeKind::LocalAdded);
//! ```
//!
//! # What the state stores
//!
//! `.app/local/sync-state.json` holds a version, the repository and branch, and a sorted map from
//! vault path to the git blob SHA of the version both sides last agreed on:
//!
//! ```json
//! {"version":1,"repository":"owner/vault","branch":"main","files":{"Notes/Today.md":"3b18e512dba79e4c8300dd08aeb37f8e728b8dad"}}
//! ```
//!
//! The content behind a base SHA belongs in `.app/cache/`, which never syncs. The state records
//! what this device last saw, not a version of the note. Switching repository or branch
//! invalidates every baseline; use [`SyncState::retarget`] and compare from scratch.

mod blob;
mod change;
mod commit;
mod conflict;
mod diff;
mod error;
mod ignore;
mod jsonl;
mod merge;
mod paths;
mod plan;
mod state;

pub use blob::{BlobCache, blob_sha, stale_cache_blobs};
pub use change::{Change, ChangeKind, classify, detect_changes};
pub use commit::commit_message;
pub use conflict::conflict_copy_path;
pub use diff::{DiffHunk, DiffLine, TextDiff, diff_lines};
pub use error::{Result, SyncError};
pub use ignore::{IgnoreWarning, SYNCIGNORE_PATH, SyncIgnore};
pub use jsonl::{EXAMS_LOG_PATH, REVIEWS_LOG_PATH, is_study_log, merge_jsonl};
pub use merge::{MergeResult, merge3};
pub use plan::{
    AbortScope, ConflictCopy, Deletion, Download, LocalFile, MAX_SYNC_BYTES, MERGEABLE_EXTENSIONS,
    PlanAction, PlanInput, Side, StateUpdate, SyncPlan, Upload, Warning, plan_changes,
};
pub use state::{SYNC_STATE_PATH, SyncState, SyncTarget};
