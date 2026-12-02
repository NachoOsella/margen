//! Per-note version history: the commits that touched a note, one version's line diff against
//! the note as it is now, and a restore that never replaces unsaved editor changes.
//!
//! Every network and disk call here runs on a task thread. The panel keeps plain data: the commit
//! list, the selected version's [`core_sync::TextDiff`], and the historical bytes a restore would
//! write. [`NoteBytes`] redacts note text from `Debug`, so a test failure or a log line cannot
//! print a note.
//!
//! A restore is guarded twice. The shell refuses to start one while the open tab is dirty, in
//! flight or belongs to another note, and [`restore`] writes with the vault's replace-if
//! primitive using the bytes the tab last saved, so a note edited on disk in the meantime is
//! left alone. The displaced file is kept in the vault's trash by the storage contract.

use std::fmt;
use std::path::Path;

use core_github::{GithubClient, HttpClient, PathCommit, Repo, Token};
use core_sync::{TextDiff, diff_lines};
use core_vault::{LocalFs, Storage, VaultPath};

use crate::vault::block_on;

/// How many commits one history page asks for.
const HISTORY_PAGE: u32 = 50;

/// Unchanged lines kept on each side of a diff change.
const DIFF_CONTEXT: usize = 3;

/// Note bytes travelling between the panel and a worker.
///
/// The wrapper exists for its [`Debug`]: an effect or a test that prints its inputs reports the
/// length, never the note's text.
#[derive(Clone, PartialEq, Eq)]
pub struct NoteBytes(Vec<u8>);

impl NoteBytes {
    /// Wraps the bytes of a note or a historical version.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self(bytes.into())
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes as UTF-8 text, or [`VersionError::NotText`].
    pub fn to_text(&self) -> Result<String, VersionError> {
        String::from_utf8(self.0.clone()).map_err(|_| VersionError::NotText)
    }
}

impl fmt::Debug for NoteBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NoteBytes({} bytes)", self.0.len())
    }
}

/// One commit that touched a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    /// The commit SHA.
    pub sha: String,
    /// The commit message, as written.
    pub message: String,
    /// The Git author, when GitHub reported one.
    pub author: Option<String>,
    /// The author date, as the API's ISO 8601 timestamp.
    pub date: Option<String>,
}

impl HistoryEntry {
    /// Flattens the client's answer into the row the panel paints.
    pub fn from_commit(commit: PathCommit) -> Self {
        Self {
            sha: commit.sha,
            message: commit.message,
            author: commit.author_name,
            date: commit.date,
        }
    }

    /// The first seven characters of the SHA, or the whole SHA when it is shorter.
    pub fn short_sha(&self) -> &str {
        short_sha(&self.sha)
    }

    /// The commit message's first line.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }

    /// The date as `YYYY-MM-DD HH:MM`, or the API's text when it has another shape.
    pub fn date_label(&self) -> Option<String> {
        let date = self.date.as_deref()?.trim();
        if date.is_empty() {
            return None;
        }
        let Some((day, rest)) = date.split_once('T') else {
            return Some(date.to_owned());
        };
        let time = rest.get(..5).unwrap_or(rest);
        Some(format!("{day} {time}"))
    }
}

/// One historical version of a note, diffed against the current text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// The commit the bytes came from.
    pub sha: String,
    /// The historical bytes a restore would write.
    pub content: NoteBytes,
    /// The line diff from this version to the note as it is now.
    pub diff: TextDiff,
}

impl Version {
    /// The first seven characters of the SHA.
    pub fn short_sha(&self) -> &str {
        short_sha(&self.sha)
    }
}

/// The first seven characters of a commit SHA.
pub fn short_sha(sha: &str) -> &str {
    let end = sha.len().min(7);
    &sha[..end]
}

/// Why a historical version could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionError {
    /// The historical or current bytes are not UTF-8 text.
    NotText,
    /// The shell refused before asking GitHub, with an already localized message.
    Blocked(String),
    /// GitHub or the transport failed.
    Remote(String),
}

/// Why a restore did not write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// The note no longer holds the bytes the tab last saved.
    Changed,
    /// The file could not be read or replaced.
    Local(String),
}

/// Why the open tab cannot restore a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreBlocker {
    /// No note is open.
    NoNote,
    /// The open note is not the one the history belongs to.
    DifferentNote,
    /// The open tab has unsaved edits, a conflict or a save in flight.
    UnsavedChanges,
}

/// Whether `history_path` may restore now.
///
/// `open` is the active note's path and whether its tab is clean: no unsaved edits, no conflict
/// and no save in flight.
pub fn restore_blocker(history_path: &str, open: Option<(&str, bool)>) -> Option<RestoreBlocker> {
    match open {
        None => Some(RestoreBlocker::NoNote),
        Some((path, _)) if path != history_path => Some(RestoreBlocker::DifferentNote),
        Some((_, false)) => Some(RestoreBlocker::UnsavedChanges),
        Some((_, true)) => None,
    }
}

/// Lists the commits that touched `path` on `branch`, newest first.
pub async fn list_commits<H: HttpClient>(
    http: H,
    token: Token,
    repo: &Repo,
    branch: &str,
    path: &str,
) -> Result<Vec<HistoryEntry>, String> {
    GithubClient::new(http, token)
        .list_path_commits(repo, branch, path, HISTORY_PAGE)
        .await
        .map(|commits| commits.into_iter().map(HistoryEntry::from_commit).collect())
        .map_err(|error| error.to_string())
}

/// Reads `path` at `sha` and diffs it against `current`.
///
/// The diff goes from the historical bytes to the current text, so an added line exists only in
/// the note as it is now and a removed line was dropped since that commit.
pub async fn version_at<H: HttpClient>(
    http: H,
    token: Token,
    repo: &Repo,
    path: &str,
    sha: &str,
    current: &NoteBytes,
) -> Result<Version, VersionError> {
    let bytes = GithubClient::new(http, token)
        .get_file_at_ref(repo, path, sha)
        .await
        .map_err(|error| VersionError::Remote(error.to_string()))?;
    let historical = NoteBytes::new(bytes);
    let diff = diff_text(&historical, current)?;
    Ok(Version {
        sha: sha.to_owned(),
        content: historical,
        diff,
    })
}

/// Diffs two notes as text.
pub fn diff_text(historical: &NoteBytes, current: &NoteBytes) -> Result<TextDiff, VersionError> {
    let old = historical.to_text()?;
    let new = current.to_text()?;
    Ok(diff_lines(&old, &new, DIFF_CONTEXT))
}

/// Writes `content` over `path` only when the file still holds `expected`.
///
/// The displaced original is kept in the vault's trash, and a note that changed on disk is
/// reported as [`RestoreError::Changed`] instead of being replaced.
pub fn restore(
    root: &Path,
    path: &str,
    expected: &[u8],
    content: &[u8],
) -> Result<(), RestoreError> {
    let fs = LocalFs::open(root).map_err(|error| RestoreError::Local(error.to_string()))?;
    let path = VaultPath::new(path).map_err(|error| RestoreError::Local(error.to_string()))?;
    match block_on(fs.replace_if(&path, expected, content)) {
        Ok(core_vault::ReplaceOutcome::Replaced) => Ok(()),
        Ok(core_vault::ReplaceOutcome::Changed) => Err(RestoreError::Changed),
        Err(error) => Err(RestoreError::Local(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_bytes_stay_out_of_debug_output() {
        let bytes = NoteBytes::new(b"private note text\n".to_vec());
        let debug = format!("{bytes:?}");
        assert!(!debug.contains("private note text"), "{debug}");
        assert!(debug.contains("18 bytes"), "{debug}");
    }

    #[test]
    fn the_short_sha_is_seven_characters_or_the_whole_value() {
        let entry = HistoryEntry {
            sha: "0123456789abcdef".to_owned(),
            message: String::new(),
            author: None,
            date: None,
        };
        assert_eq!(entry.short_sha(), "0123456");
        let short = HistoryEntry {
            sha: "abc".to_owned(),
            ..entry
        };
        assert_eq!(short.short_sha(), "abc");
    }

    #[test]
    fn dates_read_as_a_day_and_a_utc_time() {
        let entry = HistoryEntry {
            sha: "c1".to_owned(),
            message: "write the note".to_owned(),
            author: Some("Nacho".to_owned()),
            date: Some("2026-11-29T10:00:00Z".to_owned()),
        };
        assert_eq!(entry.subject(), "write the note");
        assert_eq!(entry.date_label().as_deref(), Some("2026-11-29 10:00"));

        let missing = HistoryEntry {
            date: None,
            ..entry
        };
        assert_eq!(missing.date_label(), None);
    }

    #[test]
    fn a_restore_waits_for_a_clean_matching_tab() {
        assert_eq!(
            restore_blocker("Notes/One.md", None),
            Some(RestoreBlocker::NoNote)
        );
        assert_eq!(
            restore_blocker("Notes/One.md", Some(("Notes/Two.md", true))),
            Some(RestoreBlocker::DifferentNote)
        );
        assert_eq!(
            restore_blocker("Notes/One.md", Some(("Notes/One.md", false))),
            Some(RestoreBlocker::UnsavedChanges)
        );
        assert_eq!(
            restore_blocker("Notes/One.md", Some(("Notes/One.md", true))),
            None
        );
    }

    #[test]
    fn a_diff_reports_context_added_and_removed_lines() {
        let historical = NoteBytes::new(b"one\ntwo\nthree\n".to_vec());
        let current = NoteBytes::new(b"one\nTWO\nthree\nfour\n".to_vec());
        let diff = diff_text(&historical, &current).expect("both sides are text");
        assert_eq!(diff.added, 2);
        assert_eq!(diff.removed, 1);
        assert_eq!(diff.hunks.len(), 1);
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.old_start, 1);
        assert!(hunk.lines.iter().any(|line| line.is_added()));
        assert!(hunk.lines.iter().any(|line| line.is_removed()));
    }

    #[test]
    fn a_binary_version_is_not_text() {
        let historical = NoteBytes::new(vec![0xff, 0xfe]);
        let current = NoteBytes::new(b"text\n".to_vec());
        assert_eq!(diff_text(&historical, &current), Err(VersionError::NotText));
    }
}
