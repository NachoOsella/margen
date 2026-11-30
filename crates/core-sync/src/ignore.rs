use core_vault::VaultPath;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::error::{Result, SyncError};

/// Name of the ignore file at the vault root.
pub const SYNCIGNORE_PATH: &str = ".syncignore";

/// The `.syncignore` matcher for one vault.
///
/// Patterns use `.gitignore` syntax: comments, negation with `!`, directory-only names ending
/// in `/`, anchored names starting with `/`, and `**`. Braces are literal, as in Git, so
/// `draft{old,new}.md` matches only that filename and not an alternation. As in Git, once a
/// directory is excluded its children stay excluded; a later `!` cannot re-include a file below
/// it. The reserved `.app/local/` and `.app/cache/` trees are checked before the patterns and
/// matched ignoring ASCII case; they are never synced in either direction.
///
/// ```
/// use core_sync::SyncIgnore;
/// use core_vault::VaultPath;
///
/// let ignore = SyncIgnore::parse("*.tmp\n!keep.tmp\n").unwrap();
/// assert!(ignore.is_file_ignored(&VaultPath::new("draft.tmp").unwrap()));
/// assert!(!ignore.is_file_ignored(&VaultPath::new("keep.tmp").unwrap()));
/// assert!(ignore.is_file_ignored(&VaultPath::new(".APP/Local/sync-state.json").unwrap()));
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
                .add_line(None, &escape_globset_only(line))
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

/// Git has no brace alternation, but globset does. Escape literal braces for the matcher and
/// leave existing backslash escapes alone, so a Git pattern means the same filename here.
fn escape_globset_only(line: &str) -> String {
    let mut escaped = String::with_capacity(line.len());
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => {
                escaped.push('\\');
                if let Some(next) = characters.next() {
                    escaped.push(next);
                }
            }
            '{' | '}' => {
                escaped.push('\\');
                escaped.push(character);
            }
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Whether the first path components are `.app` and then `local` or `cache`, ignoring ASCII
/// case. Both trees hold device state and never sync, whatever the rest of the path says.
fn is_reserved(path: &str) -> bool {
    let mut components = path.split('/');
    let Some(app) = components.next() else {
        return false;
    };
    if !app.eq_ignore_ascii_case(".app") {
        return false;
    }
    let Some(area) = components.next() else {
        return false;
    };
    area.eq_ignore_ascii_case("local") || area.eq_ignore_ascii_case("cache")
}
