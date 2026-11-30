use std::fmt;

use core_vault::VaultPath;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::error::{Result, SyncError};

/// Name of the ignore file at the vault root.
pub const SYNCIGNORE_PATH: &str = ".syncignore";

/// The `.syncignore` matcher for one vault.
///
/// Patterns use `.gitignore` syntax: comments, negation with `!`, directory-only names ending
/// in `/`, anchored names starting with `/`, and `**`. Braces are literal, as in Git, so
/// `draft{old,new}.md` matches only that filename and not an alternation. Malformed patterns are
/// skipped and reported in [`warnings`](Self::warnings), as Git ignores malformed rules; they
/// cannot re-include a file. As in Git, once a directory is excluded its children stay excluded;
/// a later `!` cannot re-include a file below it. The reserved `.app/local`, `.app/cache`,
/// `.git`, and `.trash` trees are checked before the patterns and matched ignoring ASCII case;
/// they are never synced in either direction. `.git` and `.trash` are reserved wherever they
/// appear as a path component.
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
    warnings: Vec<IgnoreWarning>,
}

/// A `.syncignore` line that Git would treat as malformed and never match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IgnoreWarning {
    /// The line as written.
    pub line: String,
    /// The parser's explanation.
    pub detail: String,
}

impl fmt::Display for IgnoreWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "skipped .syncignore line {:?}: {}",
            self.line, self.detail
        )
    }
}

impl SyncIgnore {
    /// A matcher with only the reserved trees.
    pub fn empty() -> Self {
        Self::build("").expect("an empty ignore file has no invalid patterns")
    }

    /// Reads `.syncignore` text.
    ///
    /// A malformed pattern is skipped, exactly as Git ignores a malformed rule, and reported by
    /// [`warnings`](Self::warnings). The rest of the file still applies, so a malformed negation
    /// cannot re-include a file another pattern excludes. A missing `.syncignore` is not an
    /// error and means [`SyncIgnore::empty`].
    ///
    /// # Errors
    ///
    /// Returns [`SyncError::Ignore`] only when the combined matcher cannot be built.
    pub fn parse(text: &str) -> Result<Self> {
        Self::build(text)
    }

    /// Pattern lines that were malformed and skipped.
    pub fn warnings(&self) -> &[IgnoreWarning] {
        &self.warnings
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
        builder.allow_unclosed_class(false);
        let mut warnings = Vec::new();
        // A UTF-8 BOM before the first rule is encoding metadata, not part of the pattern.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            if let Err(source) = builder.add_line(None, &escape_globset_only(line)) {
                warnings.push(IgnoreWarning {
                    line: line.to_owned(),
                    detail: source.to_string(),
                });
            }
        }
        let matcher = builder.build().map_err(SyncError::Ignore)?;
        Ok(Self { matcher, warnings })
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

/// Whether the path names device or repository state that never syncs.
///
/// `.app/local` and `.app/cache` are reserved at the vault root. `.git` and `.trash` are
/// reserved wherever they appear as a path component, so a nested repository or trash folder
/// cannot leak into the remote. All comparisons ignore ASCII case.
fn is_reserved(path: &str) -> bool {
    let mut components = path.split('/');
    let app = components.next().unwrap_or_default();
    let area = components.next();
    if app.eq_ignore_ascii_case(".app")
        && area.is_some_and(|area| {
            area.eq_ignore_ascii_case("local") || area.eq_ignore_ascii_case("cache")
        })
    {
        return true;
    }

    path.split('/').any(|component| {
        component.eq_ignore_ascii_case(".git") || component.eq_ignore_ascii_case(".trash")
    })
}
