//! Line diff for version history and conflict resolution.
//!
//! The engine is Myers' divide-and-conquer algorithm in linear space: it finds the middle snake
//! of the edit graph, splits the problem there, and repeats until the remaining slices share a
//! prefix or one side is empty. The result is a shortest edit script in `O((N + M)D)` time and
//! `O(N + M)` memory for `N` and `M` lines and edit distance `D`.
//!
//! The types are plain data: no Rune, no platform calls, and no dependency on the network or the
//! filesystem, so the module builds for native and `wasm32-unknown-unknown`. Line numbers are
//! 1-based, as an editor and a version history show them.
//!
//! ```
//! use core_sync::{DiffLine, diff_lines};
//!
//! let diff = diff_lines("one\ntwo\nthree\n", "one\nTWO\nthree\n", 1);
//! assert_eq!(diff.added, 1);
//! assert_eq!(diff.removed, 1);
//! let hunk = &diff.hunks[0];
//! assert_eq!(hunk.old_start, 1);
//! assert!(matches!(
//!     hunk.lines[1],
//!     DiffLine::Removed { old_line: 2, .. }
//! ));
//! assert!(matches!(
//!     hunk.lines[2],
//!     DiffLine::Added { new_line: 2, .. }
//! ));
//! ```
//!
//! Line terminators are not part of a line: `\n` and `\r\n` both end a line, and a missing final
//! newline does not show up as a change. Text is compared as UTF-8 `str`, so a multi-byte
//! character is never split.

/// One line of a hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLine {
    /// A line both versions share.
    Context {
        /// 1-based line number in the old text.
        old_line: usize,
        /// 1-based line number in the new text.
        new_line: usize,
        /// The line without its terminator.
        text: String,
    },
    /// A line only the new text has.
    Added {
        /// 1-based line number in the new text.
        new_line: usize,
        /// The line without its terminator.
        text: String,
    },
    /// A line only the old text has.
    Removed {
        /// 1-based line number in the old text.
        old_line: usize,
        /// The line without its terminator.
        text: String,
    },
}

impl DiffLine {
    /// The 1-based old line number, when the line exists in the old text.
    pub fn old_line(&self) -> Option<usize> {
        match self {
            Self::Context { old_line, .. } | Self::Removed { old_line, .. } => Some(*old_line),
            Self::Added { .. } => None,
        }
    }

    /// The 1-based new line number, when the line exists in the new text.
    pub fn new_line(&self) -> Option<usize> {
        match self {
            Self::Context { new_line, .. } | Self::Added { new_line, .. } => Some(*new_line),
            Self::Removed { .. } => None,
        }
    }

    /// The line without its terminator.
    pub fn text(&self) -> &str {
        match self {
            Self::Context { text, .. } | Self::Added { text, .. } | Self::Removed { text, .. } => {
                text
            }
        }
    }

    /// Whether the line was added.
    pub fn is_added(&self) -> bool {
        matches!(self, Self::Added { .. })
    }

    /// Whether the line was removed.
    pub fn is_removed(&self) -> bool {
        matches!(self, Self::Removed { .. })
    }

    /// Whether the line is unchanged context.
    pub fn is_context(&self) -> bool {
        matches!(self, Self::Context { .. })
    }
}

/// A contiguous group of changed lines with the context around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    /// 1-based line number where the hunk starts in the old text. A hunk that only inserts before
    /// the old text starts at the next old line, with [`old_lines`](Self::old_lines) equal to 0.
    pub old_start: usize,
    /// Number of old lines in the hunk: its context and removed lines.
    pub old_lines: usize,
    /// 1-based line number where the hunk starts in the new text.
    pub new_start: usize,
    /// Number of new lines in the hunk: its context and added lines.
    pub new_lines: usize,
    /// The lines in order, with a replacement shown as all removed lines before its added lines.
    pub lines: Vec<DiffLine>,
}

/// The line diff between two texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextDiff {
    /// Hunks in text order. Empty when the texts match line for line.
    pub hunks: Vec<DiffHunk>,
    /// Total added lines across every hunk.
    pub added: usize,
    /// Total removed lines across every hunk.
    pub removed: usize,
}

impl TextDiff {
    /// Whether the texts match line for line.
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty()
    }
}

/// Diffs `old` against `new`, keeping `context` unchanged lines on each side of every change.
///
/// A run of changes separated from the next by at most `2 * context` unchanged lines stays in one
/// hunk. A larger gap starts a new hunk, which is what a version history view needs to collapse
/// unchanged regions independently. `context == 0` shows only the changed lines.
///
/// ```
/// use core_sync::diff_lines;
///
/// let diff = diff_lines("a\nb\nc\n", "a\nB\nc\n", 1);
/// assert_eq!(diff.hunks.len(), 1);
/// assert_eq!(diff.hunks[0].old_start, 1);
/// assert_eq!(diff.hunks[0].new_start, 1);
/// ```
pub fn diff_lines(old: &str, new: &str, context: usize) -> TextDiff {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let ranges = myers::diff(&old_lines, &new_lines);
    build_diff(&old_lines, &new_lines, &ranges, context)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditRange {
    /// An unchanged run starting at both line indexes.
    Equal { old: usize, new: usize, len: usize },
    /// Lines only the new text has, starting at its line index.
    Added { new: usize, len: usize },
    /// Lines only the old text has, starting at its line index.
    Removed { old: usize, len: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Context,
    Added,
    Removed,
}

struct FlatLine<'a> {
    kind: Kind,
    old_index: Option<usize>,
    new_index: Option<usize>,
    text: &'a str,
}

fn build_diff(old: &[&str], new: &[&str], ranges: &[EditRange], context: usize) -> TextDiff {
    let mut flat = Vec::new();
    for range in ranges {
        match *range {
            EditRange::Equal {
                old: old_start,
                new: new_start,
                len,
            } => {
                for index in 0..len {
                    flat.push(FlatLine {
                        kind: Kind::Context,
                        old_index: Some(old_start + index),
                        new_index: Some(new_start + index),
                        text: old[old_start + index],
                    });
                }
            }
            EditRange::Removed { old: start, len } => {
                for index in 0..len {
                    flat.push(FlatLine {
                        kind: Kind::Removed,
                        old_index: Some(start + index),
                        new_index: None,
                        text: old[start + index],
                    });
                }
            }
            EditRange::Added { new: start, len } => {
                for index in 0..len {
                    flat.push(FlatLine {
                        kind: Kind::Added,
                        old_index: None,
                        new_index: Some(start + index),
                        text: new[start + index],
                    });
                }
            }
        }
    }
    normalize_replacements(&mut flat);

    let added = flat.iter().filter(|line| line.kind == Kind::Added).count();
    let removed = flat
        .iter()
        .filter(|line| line.kind == Kind::Removed)
        .count();
    let hunks = build_hunks(&flat, context);

    TextDiff {
        hunks,
        added,
        removed,
    }
}

/// Shows a replacement as its removed lines followed by its added lines. Myers can emit the two
/// runs in either order, and a reader expects the old side first.
fn normalize_replacements(flat: &mut [FlatLine<'_>]) {
    let mut start = 0;
    while start < flat.len() {
        if flat[start].kind == Kind::Context {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < flat.len() && flat[end].kind != Kind::Context {
            end += 1;
        }
        flat[start..end].sort_by_key(|line| match line.kind {
            Kind::Removed => 0,
            Kind::Added => 1,
            Kind::Context => 2,
        });
        start = end;
    }
}

fn build_hunks(flat: &[FlatLine<'_>], context: usize) -> Vec<DiffHunk> {
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    for (index, line) in flat.iter().enumerate() {
        if line.kind == Kind::Context {
            continue;
        }
        match blocks.last_mut() {
            Some(last) if last.1 == index => last.1 = index + 1,
            _ => blocks.push((index, index + 1)),
        }
    }
    if blocks.is_empty() {
        return Vec::new();
    }

    // Two changes closer than two context windows read as one hunk; a larger gap can collapse.
    let merge_gap = context.saturating_mul(2);
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for block in blocks {
        match groups.last_mut() {
            Some(last) if block.0 - last.1 <= merge_gap => last.1 = block.1,
            _ => groups.push(block),
        }
    }

    let mut hunks = Vec::with_capacity(groups.len());
    let mut old_consumed = 0;
    let mut new_consumed = 0;
    let mut cursor = 0;
    for (block_start, block_end) in groups {
        let mut start = block_start;
        let mut remaining = context;
        while start > 0 && remaining > 0 && flat[start - 1].kind == Kind::Context {
            start -= 1;
            remaining -= 1;
        }
        let mut end = block_end;
        let mut remaining = context;
        while end < flat.len() && remaining > 0 && flat[end].kind == Kind::Context {
            end += 1;
            remaining -= 1;
        }

        for line in &flat[cursor..start] {
            if line.old_index.is_some() {
                old_consumed += 1;
            }
            if line.new_index.is_some() {
                new_consumed += 1;
            }
        }
        let old_start = old_consumed + 1;
        let new_start = new_consumed + 1;
        let mut old_lines = 0;
        let mut new_lines = 0;
        let mut lines = Vec::with_capacity(end - start);
        for line in &flat[start..end] {
            match line.kind {
                Kind::Context => {
                    let old_line = line.old_index.expect("context lines have an old line") + 1;
                    let new_line = line.new_index.expect("context lines have a new line") + 1;
                    old_lines += 1;
                    new_lines += 1;
                    lines.push(DiffLine::Context {
                        old_line,
                        new_line,
                        text: line.text.to_owned(),
                    });
                }
                Kind::Removed => {
                    let old_line = line.old_index.expect("removed lines have an old line") + 1;
                    old_lines += 1;
                    lines.push(DiffLine::Removed {
                        old_line,
                        text: line.text.to_owned(),
                    });
                }
                Kind::Added => {
                    let new_line = line.new_index.expect("added lines have a new line") + 1;
                    new_lines += 1;
                    lines.push(DiffLine::Added {
                        new_line,
                        text: line.text.to_owned(),
                    });
                }
            }
        }
        old_consumed += old_lines;
        new_consumed += new_lines;
        cursor = end;

        hunks.push(DiffHunk {
            old_start,
            old_lines,
            new_start,
            new_lines,
            lines,
        });
    }
    hunks
}

/// Myers' algorithm, adapted to line slices.
mod myers {
    use super::EditRange;

    /// Furthest-reaching endpoints of the `D`-paths, one per diagonal `k`, offset so a negative
    /// `k` maps to a slot.
    struct V {
        offset: isize,
        slots: Vec<usize>,
    }

    impl V {
        fn new(max_d: usize) -> Self {
            Self {
                offset: max_d as isize,
                slots: vec![0; 2 * max_d],
            }
        }

        fn get(&self, k: isize) -> usize {
            self.slots[(k + self.offset) as usize]
        }

        fn set(&mut self, k: isize, value: usize) {
            self.slots[(k + self.offset) as usize] = value;
        }
    }

    pub(super) fn diff(old: &[&str], new: &[&str]) -> Vec<EditRange> {
        let max_d = max_d(old.len(), new.len());
        let mut vf = V::new(max_d);
        let mut vb = V::new(max_d);
        let mut ranges = Vec::new();
        conquer(old, new, 0, 0, &mut vf, &mut vb, &mut ranges);
        ranges
    }

    fn max_d(old_len: usize, new_len: usize) -> usize {
        (old_len + new_len).div_ceil(2) + 1
    }

    fn common_prefix_len(left: &[&str], right: &[&str]) -> usize {
        left.iter().zip(right).take_while(|(a, b)| a == b).count()
    }

    fn common_suffix_len(left: &[&str], right: &[&str]) -> usize {
        left.iter()
            .rev()
            .zip(right.iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
    }

    /// Finds the middle snake of the edit graph and returns its start in the forward direction.
    fn find_middle_snake(old: &[&str], new: &[&str], vf: &mut V, vb: &mut V) -> (usize, usize) {
        let n = old.len();
        let m = new.len();
        let delta = n as isize - m as isize;
        let odd = delta & 1 == 1;
        let d_max = max_d(n, m);

        // The initial points at (0, -1) and (N, M+1).
        vf.set(1, 0);
        vb.set(1, 0);

        for d in 0..d_max as isize {
            for k in (-d..=d).rev().step_by(2) {
                let mut x = if k == -d || (k != d && vf.get(k - 1) < vf.get(k + 1)) {
                    vf.get(k + 1)
                } else {
                    vf.get(k - 1) + 1
                };
                let y = (x as isize - k) as usize;
                let (x_start, y_start) = (x, y);

                if x < n && y < m {
                    let advance = common_prefix_len(&old[x..], &new[y..]);
                    x += advance;
                }
                vf.set(k, x);

                // With an odd delta, a forward path can meet a reverse one on this diagonal.
                if odd && (k - delta).abs() < d && vf.get(k) + vb.get(-(k - delta)) >= n {
                    return (x_start, y_start);
                }
            }

            for k in (-d..=d).rev().step_by(2) {
                let mut x = if k == -d || (k != d && vb.get(k - 1) < vb.get(k + 1)) {
                    vb.get(k + 1)
                } else {
                    vb.get(k - 1) + 1
                };
                let mut y = (x as isize - k) as usize;

                if x < n && y < m {
                    let advance = common_suffix_len(&old[..n - x], &new[..m - y]);
                    x += advance;
                    y += advance;
                }
                vb.set(k, x);

                if !odd && (k - delta).abs() <= d && vb.get(k) + vf.get(-(k - delta)) >= n {
                    return (n - x, m - y);
                }
            }
        }

        unreachable!("the edit graph always has a middle snake")
    }

    #[allow(clippy::too_many_arguments)]
    fn conquer(
        mut old: &[&str],
        mut new: &[&str],
        mut old_offset: usize,
        mut new_offset: usize,
        vf: &mut V,
        vb: &mut V,
        ranges: &mut Vec<EditRange>,
    ) {
        let prefix = common_prefix_len(old, new);
        if prefix > 0 {
            ranges.push(EditRange::Equal {
                old: old_offset,
                new: new_offset,
                len: prefix,
            });
        }
        old = &old[prefix..];
        new = &new[prefix..];
        old_offset += prefix;
        new_offset += prefix;

        let suffix = common_suffix_len(old, new);
        let old_end = old.len() - suffix;
        let new_end = new.len() - suffix;
        let old_mid = &old[..old_end];
        let new_mid = &new[..new_end];

        if old_mid.is_empty() && new_mid.is_empty() {
            // The slices are equal; the suffix below covers them.
        } else if old_mid.is_empty() {
            ranges.push(EditRange::Added {
                new: new_offset,
                len: new_mid.len(),
            });
        } else if new_mid.is_empty() {
            ranges.push(EditRange::Removed {
                old: old_offset,
                len: old_mid.len(),
            });
        } else {
            let (x, y) = find_middle_snake(old_mid, new_mid, vf, vb);
            conquer(
                &old_mid[..x],
                &new_mid[..y],
                old_offset,
                new_offset,
                vf,
                vb,
                ranges,
            );
            conquer(
                &old_mid[x..],
                &new_mid[y..],
                old_offset + x,
                new_offset + y,
                vf,
                vb,
                ranges,
            );
        }

        if suffix > 0 {
            ranges.push(EditRange::Equal {
                old: old_offset + old_end,
                new: new_offset + new_end,
                len: suffix,
            });
        }
    }
}
