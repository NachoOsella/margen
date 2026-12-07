//! Deterministic diffs and safety checks for the agent's edit and create proposals.
//!
//! Nothing here touches the disk. [`compute_edit_diff`] turns a `propose_edit_note` call into the
//! unified hunks a Diff Card shows, [`apply_edit_text`] produces the text and byte range the app
//! applies once the user confirms, and [`validate_new_note_path`] decides whether a proposed note
//! may be created. Errors describe what went wrong without quoting note contents.

use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;

use core_vault::VaultPath;

/// Lines of unchanged text kept around each change.
pub const CONTEXT_LINES: usize = 3;

/// Above this many line comparisons the diff falls back to "remove all, add all" for the
/// changed region instead of running the quadratic LCS.
const MAX_LCS_CELLS: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Removed,
    Added,
}

/// One line of a hunk. Line numbers are 1-based; `old_line` is `None` for added lines and
/// `new_line` is `None` for removed ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    /// The line without its line ending.
    pub text: String,
}

/// A unified-diff hunk. Starts are 1-based, following `@@ -old_start,old_count +new_start,new_count @@`
/// (a start is the line before the hunk when its count is 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<DiffLine>,
}

impl DiffHunk {
    /// The `@@ -a,b +c,d @@` header.
    pub fn header(&self) -> String {
        format!(
            "@@ -{},{} +{},{} @@",
            self.old_start, self.old_count, self.new_start, self.new_count
        )
    }
}

/// The reviewed form of an edit proposal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteDiff {
    pub path: String,
    pub hunks: Vec<DiffHunk>,
    pub added_lines: usize,
    pub removed_lines: usize,
    /// Byte range of `old_text` inside the original note.
    pub byte_range: Range<usize>,
}

impl NoteDiff {
    /// The diff as unified text (hunks only, no file headers).
    pub fn to_unified(&self) -> String {
        let mut out = String::new();
        for hunk in &self.hunks {
            out.push_str(&hunk.header());
            out.push('\n');
            for line in &hunk.lines {
                out.push(match line.kind {
                    DiffLineKind::Context => ' ',
                    DiffLineKind::Removed => '-',
                    DiffLineKind::Added => '+',
                });
                out.push_str(&line.text);
                out.push('\n');
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffError {
    /// `old_text` is empty, so there is nothing to anchor the edit to.
    EmptyOldText,
    /// `old_text` does not occur in the note.
    NotFound,
    /// `old_text` occurs more than once.
    Ambiguous { matches: usize },
    /// `old_text` and `new_text` are identical.
    NoChange,
    /// The path cannot hold a new note; the string says why.
    InvalidPath(String),
    /// A note already exists at the path (compared case-insensitively).
    AlreadyExists(String),
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyOldText => f.write_str("old_text is empty"),
            Self::NotFound => f.write_str("old_text was not found in the note"),
            Self::Ambiguous { matches } => {
                write!(f, "old_text matches {matches} places in the note")
            }
            Self::NoChange => f.write_str("old_text and new_text are identical"),
            Self::InvalidPath(reason) => write!(f, "invalid note path: {reason}"),
            Self::AlreadyExists(path) => write!(f, "a note already exists at {path}"),
        }
    }
}

impl std::error::Error for DiffError {}

/// Finds the unique byte range of `old_text` in `original`, counting overlapping matches so
/// `"aa"` in `"aaa"` is ambiguous.
fn unique_match(original: &str, old_text: &str) -> Result<Range<usize>, DiffError> {
    if old_text.is_empty() {
        return Err(DiffError::EmptyOldText);
    }
    let mut first = None;
    let mut matches = 0;
    let mut from = 0;
    while let Some(offset) = original[from..].find(old_text) {
        let start = from + offset;
        matches += 1;
        first.get_or_insert(start);
        // Advance one character so overlapping matches are counted.
        let step = original[start..].chars().next().map_or(1, char::len_utf8);
        from = start + step;
        if from > original.len() {
            break;
        }
    }
    match (matches, first) {
        (0, _) | (_, None) => Err(DiffError::NotFound),
        (1, Some(start)) => Ok(start..start + old_text.len()),
        (matches, _) => Err(DiffError::Ambiguous { matches }),
    }
}

/// Validates that `old_text` occurs exactly once and returns the edited note and the byte range
/// `old_text` occupied in `original`.
pub fn apply_edit_text(
    original: &str,
    old_text: &str,
    new_text: &str,
) -> Result<(String, Range<usize>), DiffError> {
    if old_text.is_empty() {
        return Err(DiffError::EmptyOldText);
    }
    if old_text == new_text {
        return Err(DiffError::NoChange);
    }
    let range = unique_match(original, old_text)?;
    let mut edited = String::with_capacity(original.len() - old_text.len() + new_text.len());
    edited.push_str(&original[..range.start]);
    edited.push_str(new_text);
    edited.push_str(&original[range.end..]);
    Ok((edited, range))
}

/// Builds the unified diff of replacing the unique occurrence of `old_text` with `new_text`.
pub fn compute_edit_diff(
    path: &str,
    original: &str,
    old_text: &str,
    new_text: &str,
) -> Result<NoteDiff, DiffError> {
    let (edited, byte_range) = apply_edit_text(original, old_text, new_text)?;
    let old_lines = split_lines(original);
    let new_lines = split_lines(&edited);
    let ops = line_ops(&old_lines, &new_lines);
    let added_lines = ops.iter().filter(|op| matches!(op, Op::Added(_))).count();
    let removed_lines = ops.iter().filter(|op| matches!(op, Op::Removed(_))).count();
    let hunks = build_hunks(&ops, &old_lines, &new_lines);
    Ok(NoteDiff {
        path: path.to_string(),
        hunks,
        added_lines,
        removed_lines,
        byte_range,
    })
}

/// Lines without their endings. A trailing newline does not start an extra empty line.
fn split_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n')
        .map(|line| {
            let line = line.strip_suffix('\n').unwrap_or(line);
            line.strip_suffix('\r').unwrap_or(line)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// Old index, new index.
    Same(usize, usize),
    Removed(usize),
    Added(usize),
}

/// Line operations turning `old` into `new`: common prefix and suffix, then an LCS of the middle.
fn line_ops(old: &[&str], new: &[&str]) -> Vec<Op> {
    let prefix = old
        .iter()
        .zip(new)
        .take_while(|(left, right)| left == right)
        .count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max_suffix)
        .take_while(|(left, right)| left == right)
        .count();

    let mut ops: Vec<Op> = (0..prefix).map(|index| Op::Same(index, index)).collect();
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    ops.extend(middle_ops(old_mid, new_mid).into_iter().map(|op| match op {
        Op::Same(o, n) => Op::Same(o + prefix, n + prefix),
        Op::Removed(o) => Op::Removed(o + prefix),
        Op::Added(n) => Op::Added(n + prefix),
    }));
    for offset in 0..suffix {
        ops.push(Op::Same(
            old.len() - suffix + offset,
            new.len() - suffix + offset,
        ));
    }
    ops
}

fn middle_ops(old: &[&str], new: &[&str]) -> Vec<Op> {
    let (n, m) = (old.len(), new.len());
    if n == 0 || m == 0 || (n + 1).saturating_mul(m + 1) > MAX_LCS_CELLS {
        let mut ops: Vec<Op> = (0..n).map(Op::Removed).collect();
        ops.extend((0..m).map(Op::Added));
        return ops;
    }
    // lcs[i][j] = LCS length of old[i..] and new[j..].
    let width = m + 1;
    let mut lcs = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * width + j] = if old[i] == new[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let mut ops = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            ops.push(Op::Same(i, j));
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
            // Removals before additions reads better in a diff.
            ops.push(Op::Removed(i));
            i += 1;
        } else {
            ops.push(Op::Added(j));
            j += 1;
        }
    }
    ops.extend((i..n).map(Op::Removed));
    ops.extend((j..m).map(Op::Added));
    ops
}

fn build_hunks(ops: &[Op], old: &[&str], new: &[&str]) -> Vec<DiffHunk> {
    let changes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| !matches!(op, Op::Same(..)))
        .map(|(index, _)| index)
        .collect();
    let Some(&first) = changes.first() else {
        return Vec::new();
    };

    // Group changes whose separating context fits in two context windows.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut end) = (first, first);
    for &index in &changes[1..] {
        if index - end - 1 <= 2 * CONTEXT_LINES {
            end = index;
        } else {
            groups.push((start, end));
            start = index;
            end = index;
        }
    }
    groups.push((start, end));

    groups
        .into_iter()
        .map(|(start, end)| {
            let from = start.saturating_sub(CONTEXT_LINES);
            let to = (end + CONTEXT_LINES + 1).min(ops.len());
            hunk(&ops[from..to], ops, from, old, new)
        })
        .collect()
}

/// Old and new 0-based cursors before `ops[at]`.
fn cursors_before(ops: &[Op], at: usize) -> (usize, usize) {
    ops[..at].iter().fold((0, 0), |(o, n), op| match op {
        Op::Same(..) => (o + 1, n + 1),
        Op::Removed(_) => (o + 1, n),
        Op::Added(_) => (o, n + 1),
    })
}

fn hunk(slice: &[Op], all: &[Op], from: usize, old: &[&str], new: &[&str]) -> DiffHunk {
    let (old_cursor, new_cursor) = cursors_before(all, from);
    let mut lines = Vec::with_capacity(slice.len());
    let (mut old_count, mut new_count) = (0, 0);
    for op in slice {
        let line = match *op {
            Op::Same(o, n) => {
                old_count += 1;
                new_count += 1;
                DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(o + 1),
                    new_line: Some(n + 1),
                    text: old[o].to_string(),
                }
            }
            Op::Removed(o) => {
                old_count += 1;
                DiffLine {
                    kind: DiffLineKind::Removed,
                    old_line: Some(o + 1),
                    new_line: None,
                    text: old[o].to_string(),
                }
            }
            Op::Added(n) => {
                new_count += 1;
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(n + 1),
                    text: new[n].to_string(),
                }
            }
        };
        lines.push(line);
    }
    let start = |cursor: usize, count: usize| if count == 0 { cursor } else { cursor + 1 };
    DiffHunk {
        old_start: start(old_cursor, old_count),
        old_count,
        new_start: start(new_cursor, new_count),
        new_count,
        lines,
    }
}

/// Validates the path of a proposed new note and returns it normalized.
///
/// Rejects empty and absolute paths, `..`, hidden segments (which covers `.app/` and `.git/`),
/// characters vault paths forbid, non-Markdown files, and paths that already exist in
/// `existing_paths`, compared case-insensitively so the note also works on case-insensitive
/// file systems.
pub fn validate_new_note_path(
    path: &str,
    existing_paths: &BTreeSet<String>,
) -> Result<VaultPath, DiffError> {
    let invalid = |reason: &str| Err(DiffError::InvalidPath(reason.to_string()));
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return invalid("the path is empty");
    }
    if trimmed != path {
        return invalid("the path starts or ends with whitespace");
    }
    if path.starts_with('/') {
        return invalid("paths are relative to the vault root");
    }
    if path.chars().any(char::is_control) {
        return invalid("the path contains control characters");
    }
    if path.split(['/', '\\']).any(|segment| segment == "..") {
        return invalid("'..' would leave the vault");
    }
    if path
        .split('/')
        .any(|segment| segment.starts_with('.') && segment != ".")
    {
        return invalid("hidden and app folders such as .app/ and .git/ are off limits");
    }
    if path.split('/').any(|segment| segment != segment.trim()) {
        return invalid("a folder or file name starts or ends with whitespace");
    }
    let normalized =
        VaultPath::new(path).map_err(|error| DiffError::InvalidPath(error.to_string()))?;
    if !normalized.is_markdown() {
        return invalid("new notes must be Markdown files ending in .md");
    }
    let key = normalized.as_str().to_lowercase();
    let exists = existing_paths.iter().any(|existing| {
        let existing = VaultPath::new(existing)
            .map(|path| path.as_str().to_lowercase())
            .unwrap_or_else(|_| existing.to_lowercase());
        existing == key
    });
    if exists {
        return Err(DiffError::AlreadyExists(normalized.as_str().to_string()));
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(hunk: &DiffHunk) -> Vec<(DiffLineKind, &str)> {
        hunk.lines
            .iter()
            .map(|line| (line.kind, line.text.as_str()))
            .collect()
    }

    #[test]
    fn apply_replaces_unique_match_and_reports_range() {
        let (text, range) = apply_edit_text("alpha beta gamma", "beta", "BETA").unwrap();
        assert_eq!(text, "alpha BETA gamma");
        assert_eq!(range, 6..10);
    }

    #[test]
    fn apply_rejects_empty_identical_missing_and_ambiguous() {
        assert_eq!(
            apply_edit_text("abc", "", "x"),
            Err(DiffError::EmptyOldText)
        );
        assert_eq!(apply_edit_text("abc", "b", "b"), Err(DiffError::NoChange));
        assert_eq!(apply_edit_text("abc", "z", "y"), Err(DiffError::NotFound));
        assert_eq!(
            apply_edit_text("one two one", "one", "1"),
            Err(DiffError::Ambiguous { matches: 2 })
        );
    }

    #[test]
    fn overlapping_matches_are_ambiguous() {
        assert_eq!(
            apply_edit_text("aaa", "aa", "b"),
            Err(DiffError::Ambiguous { matches: 2 })
        );
    }

    #[test]
    fn multibyte_text_keeps_char_boundaries() {
        let (text, range) = apply_edit_text("año ñandú ñu", "ñandú", "avestruz").unwrap();
        assert_eq!(text, "año avestruz ñu");
        assert_eq!(&"año ñandú ñu"[range], "ñandú");
        assert_eq!(
            apply_edit_text("ññ", "ñ", "n"),
            Err(DiffError::Ambiguous { matches: 2 })
        );
    }

    #[test]
    fn diff_single_line_change_has_context() {
        let original = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\n";
        let diff = compute_edit_diff("N.md", original, "l5", "five").unwrap();
        assert_eq!(diff.path, "N.md");
        assert_eq!(diff.added_lines, 1);
        assert_eq!(diff.removed_lines, 1);
        assert_eq!(diff.hunks.len(), 1);
        let hunk = &diff.hunks[0];
        assert_eq!(hunk.header(), "@@ -2,7 +2,7 @@");
        assert_eq!(
            kinds(hunk),
            vec![
                (DiffLineKind::Context, "l2"),
                (DiffLineKind::Context, "l3"),
                (DiffLineKind::Context, "l4"),
                (DiffLineKind::Removed, "l5"),
                (DiffLineKind::Added, "five"),
                (DiffLineKind::Context, "l6"),
                (DiffLineKind::Context, "l7"),
                (DiffLineKind::Context, "l8"),
            ]
        );
        assert_eq!(hunk.lines[3].old_line, Some(5));
        assert_eq!(hunk.lines[4].new_line, Some(5));
        assert_eq!(&original[diff.byte_range.clone()], "l5");
    }

    #[test]
    fn diff_multiline_replacement_keeps_unchanged_lines_as_context() {
        let original = "# T\n\nkeep a\nold b\nkeep c\nold d\nkeep e\n";
        let old = "keep a\nold b\nkeep c\nold d\nkeep e";
        let new = "keep a\nnew b\nkeep c\nnew d\nkeep e";
        let diff = compute_edit_diff("N.md", original, old, new).unwrap();
        assert_eq!(diff.added_lines, 2);
        assert_eq!(diff.removed_lines, 2);
        assert_eq!(diff.hunks.len(), 1);
        let rendered = diff.to_unified();
        assert!(rendered.contains(" keep c\n"));
        assert!(rendered.contains("-old b\n+new b\n"));
        assert!(rendered.contains("-old d\n+new d\n"));
    }

    #[test]
    fn distant_changes_split_into_hunks() {
        let lines: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
        let original = lines.join("\n") + "\n";
        let old = lines[2..28].join("\n");
        let mut changed = lines[2..28].to_vec();
        changed[0] = "first".into();
        changed[25] = "last".into();
        let diff = compute_edit_diff("N.md", &original, &old, &changed.join("\n")).unwrap();
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.hunks[0].old_start, 1);
        assert_eq!(diff.hunks[1].lines.last().unwrap().text, "line 30");
    }

    #[test]
    fn pure_insertion_and_deletion_counts() {
        let original = "a\nb\nc\n";
        let inserted = compute_edit_diff("N.md", original, "b\n", "b\nnew\n").unwrap();
        assert_eq!((inserted.added_lines, inserted.removed_lines), (1, 0));
        let hunk = &inserted.hunks[0];
        assert_eq!(hunk.old_count, 3);
        assert_eq!(hunk.new_count, 4);

        let deleted = compute_edit_diff("N.md", original, "b\n", "").unwrap();
        assert_eq!((deleted.added_lines, deleted.removed_lines), (0, 1));
    }

    #[test]
    fn insertion_into_empty_region_uses_unified_start_convention() {
        let original = "x";
        let diff = compute_edit_diff("N.md", original, "x", "").unwrap();
        let hunk = &diff.hunks[0];
        assert_eq!((hunk.old_start, hunk.old_count), (1, 1));
        assert_eq!((hunk.new_start, hunk.new_count), (0, 0));
    }

    #[test]
    fn intra_line_edit_on_crlf_note() {
        let original = "one\r\ntwo\r\nthree\r\n";
        let diff = compute_edit_diff("N.md", original, "two", "2").unwrap();
        assert_eq!(diff.hunks[0].lines[1].text, "two");
        assert_eq!(diff.hunks[0].lines[2].text, "2");
    }

    #[test]
    fn diff_errors_do_not_quote_contents() {
        let secret = "my secret diary entry";
        let error = compute_edit_diff("N.md", secret, "missing words", "x").unwrap_err();
        assert_eq!(error, DiffError::NotFound);
        assert!(!error.to_string().contains("secret"));
        assert!(!error.to_string().contains("missing"));
    }

    fn existing(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn new_note_path_accepts_and_normalizes() {
        let path = validate_new_note_path("Biology/./Cells.md", &existing(&[])).unwrap();
        assert_eq!(path.as_str(), "Biology/Cells.md");
        assert!(validate_new_note_path("Notas/Año.MD", &existing(&[])).is_ok());
    }

    #[test]
    fn new_note_path_rejects_unsafe_paths() {
        let none = existing(&[]);
        for bad in [
            "",
            "   ",
            "/abs.md",
            "../up.md",
            "a/../b.md",
            "a\\..\\b.md",
            ".app/x.md",
            ".git/config.md",
            "Folder/.hidden.md",
            "notes.txt",
            "Folder/",
            ".md",
            "C:/x.md",
            "a\0b.md",
            " lead.md",
            "Folder /x.md",
        ] {
            assert!(
                matches!(
                    validate_new_note_path(bad, &none),
                    Err(DiffError::InvalidPath(_))
                ),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn new_note_path_rejects_existing_case_insensitively() {
        let paths = existing(&["Biology/Cells.md"]);
        assert_eq!(
            validate_new_note_path("biology/cells.MD", &paths),
            Err(DiffError::AlreadyExists("biology/cells.MD".into()))
        );
        assert_eq!(
            validate_new_note_path("Biology//Cells.md", &paths),
            Err(DiffError::AlreadyExists("Biology/Cells.md".into()))
        );
        assert!(validate_new_note_path("Biology/Cells 2.md", &paths).is_ok());
    }
}
