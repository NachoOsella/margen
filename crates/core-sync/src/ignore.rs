use core_vault::VaultPath;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::error::{Result, SyncError};

/// Name of the ignore file at the vault root.
pub const SYNCIGNORE_PATH: &str = ".syncignore";

/// Paths that never sync, whatever `.syncignore` says.
const CACHE_DIR: &str = ".app/cache";
const CACHE_PREFIX: &str = ".app/cache/";

/// The `.syncignore` matcher for one vault.
///
/// Patterns use `.gitignore` syntax: comments, negation with `!`, directory-only names ending
/// in `/`, anchored names starting with `/`, and `**`. The built-in `.app/cache/` exclusion is
/// checked before the patterns, so no `.syncignore` rule can re-include the cache.
///
/// ```
/// use core_sync::SyncIgnore;
/// use core_vault::VaultPath;
///
/// let ignore = SyncIgnore::parse("*.tmp\n!keep.tmp\n").unwrap();
/// assert!(ignore.is_file_ignored(&VaultPath::new("draft.tmp").unwrap()));
/// assert!(!ignore.is_file_ignored(&VaultPath::new("keep.tmp").unwrap()));
/// assert!(ignore.is_file_ignored(&VaultPath::new(".app/cache/blob").unwrap()));
/// ```
#[derive(Clone, Debug)]
pub struct SyncIgnore {
    matcher: Gitignore,
}

impl SyncIgnore {
    /// A matcher with only the built-in rules.
    pub fn empty() -> Self {
        Self::build("").expect("an empty ignore file has no invalid patterns")
    }

    /// Reads `.syncignore` text.
    ///
    /// # Errors
    ///
    /// Returns [`SyncError::Ignore`] naming the offending line when a pattern is not a valid
    /// glob. The caller may show the line and fall back to [`SyncIgnore::empty`].
    pub fn parse(text: &str) -> Result<Self> {
        Self::build(text)
    }

    /// Whether a local path syncs. `is_dir` selects the directory-only rules.
    pub fn is_ignored(&self, path: &VaultPath, is_dir: bool) -> bool {
        // Rebuildable fetch and merge caches never leave the device. Checking them before the
        // matcher keeps a negation such as `!.app/cache/**` from re-including them.
        let raw = path.as_str();
        if raw == CACHE_DIR || raw.starts_with(CACHE_PREFIX) {
            return true;
        }
        self.matcher
            .matched_path_or_any_parents(raw, is_dir)
            .is_ignore()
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
