use core_vault::VaultPath;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::error::{Result, SyncError};

/// Name of the ignore file at the vault root.
pub const SYNCIGNORE_PATH: &str = ".syncignore";

/// Device-local state that never syncs, whatever `.syncignore` says.
const LOCAL_DIR: &str = ".app/local";
const LOCAL_PREFIX: &str = ".app/local/";

/// Rebuildable caches that never sync, whatever `.syncignore` says.
const CACHE_DIR: &str = ".app/cache";
const CACHE_PREFIX: &str = ".app/cache/";

/// The `.syncignore` matcher for one vault.
///
/// Patterns use `.gitignore` syntax: comments, negation with `!`, directory-only names ending
/// in `/`, anchored names starting with `/`, and `**`. As in Git, once a directory is excluded
/// its children stay excluded; a later `!` cannot re-include a file below it. The reserved
/// `.app/local/` and `.app/cache/` trees are checked before the patterns and are never synced in
/// either direction.
///
/// ```
/// use core_sync::SyncIgnore;
/// use core_vault::VaultPath;
///
/// let ignore = SyncIgnore::parse("*.tmp\n!keep.tmp\n").unwrap();
/// assert!(ignore.is_file_ignored(&VaultPath::new("draft.tmp").unwrap()));
/// assert!(!ignore.is_file_ignored(&VaultPath::new("keep.tmp").unwrap()));
/// assert!(ignore.is_file_ignored(&VaultPath::new(".app/local/sync-state.json").unwrap()));
/// ```
#[derive(Clone, Debug)]
pub struct SyncIgnore {
    matcher: Gitignore,
}

impl SyncIgnore {
    /// A matcher with only the reserved trees.
    pub fn empty() -> Self {
        Self::build("").expect("an empty ignore file has no invalid patterns")
    }

    /// Reads `.syncignore` text.
    ///
    /// # Errors
    ///
    /// Returns [`SyncError::Ignore`] naming the offending line when a pattern is not a valid
    /// glob. The caller must surface the error and fail closed: stop syncing until the file is
    /// fixed or removed. Falling back to [`SyncIgnore::empty`] would upload files the user
    /// excluded. A missing `.syncignore` is not an error and means [`SyncIgnore::empty`].
    pub fn parse(text: &str) -> Result<Self> {
        Self::build(text)
    }

    /// Whether a local path syncs. `is_dir` selects the directory-only rules.
    pub fn is_ignored(&self, path: &VaultPath, is_dir: bool) -> bool {
        let raw = path.as_str();
        if is_reserved(raw) {
            return true;
        }

        // Git does not descend into an excluded directory, so a whitelist below it cannot bring
        // a file back. Check every proper ancestor as a directory before looking at the path.
        for (index, _) in raw.match_indices('/') {
            if self.matcher.matched(&raw[..index], true).is_ignore() {
                return true;
            }
        }

        self.matcher.matched(raw, is_dir).is_ignore()
    }

    /// Whether a file at `path` is excluded, including through an ignored parent folder.
    pub fn is_file_ignored(&self, path: &VaultPath) -> bool {
        self.is_ignored(path, false)
    }

    fn build(text: &str) -> Result<Self> {
        // `.` makes the matcher treat the paths it receives as already relative to the vault
        // root instead of stripping a prefix.
        let mut builder = GitignoreBuilder::new(".");
        for line in text.lines() {
            builder
                .add_line(None, line)
                .map_err(|source| SyncError::Ignore {
                    line: Some(line.to_owned()),
                    source,
                })?;
        }
        let matcher = builder
            .build()
            .map_err(|source| SyncError::Ignore { line: None, source })?;
        Ok(Self { matcher })
    }
}

impl Default for SyncIgnore {
    fn default() -> Self {
        Self::empty()
    }
}

fn is_reserved(path: &str) -> bool {
    path == LOCAL_DIR
        || path.starts_with(LOCAL_PREFIX)
        || path == CACHE_DIR
        || path.starts_with(CACHE_PREFIX)
}
