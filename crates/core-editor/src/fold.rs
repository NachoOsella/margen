//! Foldable blocks and the ones the user collapsed.
//!
//! [`compute_fold_ranges`] reads the note once and reports three kinds of block:
//!
//! - A heading runs to the line before the next heading of the same or a higher level, or to the
//!   end of the note. Trailing blank lines stay visible.
//! - A list item runs through the items nested under it and its indented continuation lines,
//!   including blank lines between them, and stops at an item outdented to its own level.
//! - A blockquote run of two or more contiguous `>` lines folds as one block.
//!
//! Ranges never treat text inside a fenced code block or the leading YAML block as structure: a
//! `#` comment in a shell snippet, a `- item` in a code sample or a `> quote` in a fence does not
//! open a section, and a top-level fence ends a list fold instead of being swallowed by it.
//!
//! [`FoldState`] keeps the start lines the user folded. It takes the ranges on every call, so
//! after an edit the caller recomputes them and the state follows; a folded start without a
//! matching range hides nothing.

use std::collections::BTreeSet;
use std::ops::Range;

use ropey::RopeSlice;

use crate::Buffer;
use crate::text::{
    Fence, FenceLine, classify_fence, fence_candidate, frontmatter_range, parse_line_start,
};

/// What a fold range holds.
///
/// ```
/// use core_editor::{FoldKind, FoldRange};
///
/// let range = FoldRange {
///     kind: FoldKind::Heading(2),
///     start_line: 4,
///     end_line: 9,
/// };
/// assert_eq!(range.start_line, 4);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FoldKind {
    /// A section that starts at a heading, with its level from 1 to 6.
    Heading(u8),
    /// A list item with its nested items and continuation lines.
    List,
    /// A blockquote block of at least two lines.
    Quote,
}

/// A block that can be folded, as inclusive 0-based lines.
///
/// Ranges reported by [`compute_fold_ranges`] always have `end_line` greater than `start_line`: a
/// heading at the end of the note, a list item without children and a single blockquote line have
/// nothing to hide and are not reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub kind: FoldKind,
    /// First line of the block.
    pub start_line: usize,
    /// Last line of the block, which a fold hides.
    pub end_line: usize,
}

/// Every block in `buffer` that can be folded, ordered by start line and then by end line.
///
/// Ranges may nest, as a subsection does inside its chapter or a nested item does inside its
/// parent. Lines inside fenced code and the leading YAML frontmatter are never scanned as
/// Markdown structure.
///
/// ```
/// use core_editor::{Buffer, FoldKind, compute_fold_ranges};
///
/// let buffer = Buffer::new("# Notas\n\ntexto\n\n## Detalle\n\nmás\n");
/// let ranges = compute_fold_ranges(&buffer);
/// assert_eq!(
///     ranges,
///     vec![
///         core_editor::FoldRange { kind: FoldKind::Heading(1), start_line: 0, end_line: 6 },
///         core_editor::FoldRange { kind: FoldKind::Heading(2), start_line: 4, end_line: 6 },
///     ]
/// );
/// ```
pub fn compute_fold_ranges(buffer: &Buffer) -> Vec<FoldRange> {
    let mut ranges = Vec::new();
    if buffer.is_empty() {
        return ranges;
    }
    let facts = scan_lines(buffer);
    heading_ranges(buffer, &facts, &mut ranges);
    list_ranges(buffer, &facts, &mut ranges);
    quote_ranges(&facts, &mut ranges);
    ranges.sort_by_key(|range| (range.start_line, range.end_line, range.kind));
    ranges
}

/// The start lines the user folded, ascending.
///
/// ```
/// use core_editor::{Buffer, FoldState, compute_fold_ranges};
///
/// let buffer = Buffer::new("# Uno\n\ntexto");
/// let ranges = compute_fold_ranges(&buffer);
/// let mut state = FoldState::default();
/// assert!(state.toggle(0, &ranges));
/// assert!(state.is_hidden(2, &ranges));
/// assert_eq!(state.visible_lines(buffer.line_count(), &ranges), vec![0]);
/// state.unfold_all();
/// assert!(!state.is_hidden(2, &ranges));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldState {
    folded: BTreeSet<usize>,
}

impl FoldState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start lines that are folded, ascending.
    pub fn folded_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.folded.iter().copied()
    }

    /// Whether no range is folded.
    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// Folds the range that starts at `line`. Returns whether the line now holds a fold.
    ///
    /// A line with no range to hide is left unfolded.
    pub fn fold(&mut self, line: usize, ranges: &[FoldRange]) -> bool {
        if hidden_end(line, ranges).is_none() {
            return false;
        }
        self.folded.insert(line);
        true
    }

    /// Removes the fold that starts at `line`. Returns whether it was folded.
    pub fn unfold(&mut self, line: usize) -> bool {
        self.folded.remove(&line)
    }

    /// Folds the range at `line`, or unfolds it. Returns whether the line is folded afterwards.
    pub fn toggle(&mut self, line: usize, ranges: &[FoldRange]) -> bool {
        if self.is_folded(line) {
            self.unfold(line);
            false
        } else {
            self.fold(line, ranges)
        }
    }

    /// Folds every range. Ranges that are already folded stay folded.
    pub fn fold_all(&mut self, ranges: &[FoldRange]) {
        self.folded.extend(
            ranges
                .iter()
                .filter(|range| range.end_line > range.start_line)
                .map(|range| range.start_line),
        );
    }

    /// Unfolds every range.
    pub fn unfold_all(&mut self) {
        self.folded.clear();
    }

    /// Whether the fold that starts at `line` is collapsed.
    pub fn is_folded(&self, line: usize) -> bool {
        self.folded.contains(&line)
    }

    /// Whether the line is hidden by a fold above it. The start line of a fold stays visible.
    ///
    /// Starts whose range no longer exists, because an edit removed its body, hide nothing.
    pub fn is_hidden(&self, line: usize, ranges: &[FoldRange]) -> bool {
        self.folded.iter().any(|&start| hides(start, line, ranges))
    }

    /// Every line of a note with `line_count` lines that a fold does not hide, ascending.
    pub fn visible_lines(&self, line_count: usize, ranges: &[FoldRange]) -> Vec<usize> {
        let mut hidden: Vec<Range<usize>> = self
            .folded
            .iter()
            .filter_map(|&start| hidden_end(start, ranges).map(|end| start + 1..end + 1))
            .collect();
        hidden.sort_by_key(|range| range.start);
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(hidden.len());
        for range in hidden {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        let mut visible = Vec::with_capacity(line_count);
        let mut next = 0;
        for line in 0..line_count {
            while next < merged.len() && merged[next].end <= line {
                next += 1;
            }
            if merged.get(next).is_some_and(|range| range.contains(&line)) {
                continue;
            }
            visible.push(line);
        }
        visible
    }

    /// Unfolds every fold that hides `target_line` so a jump to it lands on visible text.
    ///
    /// A nested fold inside an outer one is unfolded too when it still hides the target. Returns
    /// whether anything was unfolded.
    pub fn unfold_containing(&mut self, target_line: usize, ranges: &[FoldRange]) -> bool {
        let mut changed = false;
        loop {
            let hiding = self
                .folded
                .iter()
                .copied()
                .find(|&start| hides(start, target_line, ranges));
            let Some(start) = hiding else {
                return changed;
            };
            self.unfold(start);
            changed = true;
        }
    }

    /// Moves folds to follow an edit that replaced `old_lines` lines at `start_line` with
    /// `new_lines` lines.
    ///
    /// A fold at or after the replaced lines shifts by the line delta, and a fold whose own start
    /// line is replaced is dropped. A fold above the edit keeps its start: when the edit removes
    /// its whole body, the next [`compute_fold_ranges`] no longer reports it and the stale start
    /// hides nothing.
    pub fn adjust_for_edit(&mut self, start_line: usize, old_lines: usize, new_lines: usize) {
        let removed_end = start_line.saturating_add(old_lines);
        let delta = new_lines as isize - old_lines as isize;
        let folded = std::mem::take(&mut self.folded);
        self.folded = folded
            .into_iter()
            .filter_map(|fold| {
                if (start_line..removed_end).contains(&fold) {
                    return None;
                }
                if fold >= removed_end {
                    return Some(fold.saturating_add_signed(delta));
                }
                Some(fold)
            })
            .collect();
    }
}

/// Last line a fold starting at `start` hides, using the longest range with that start.
fn hidden_end(start: usize, ranges: &[FoldRange]) -> Option<usize> {
    ranges
        .iter()
        .filter(|range| range.start_line == start && range.end_line > start)
        .map(|range| range.end_line)
        .max()
}

fn hides(start: usize, line: usize, ranges: &[FoldRange]) -> bool {
    start < line && hidden_end(start, ranges).is_some_and(|end| line <= end)
}

/// What one line means to folding, read once for the three scans.
#[derive(Clone, Copy, Default)]
struct LineFacts {
    /// The line belongs to a fenced code block, markers included.
    in_code: bool,
    /// Quote markers that belong to the document structure. Inside a fence opened in a
    /// blockquote the `>` prefix belongs to the quote, not to the code.
    quote_depth: usize,
    /// Byte offset of the content after indentation and quote markers.
    content_start: usize,
    /// The content starts with a bullet or an ordered marker.
    list_candidate: bool,
    /// The line belongs to the leading YAML frontmatter block.
    frontmatter: bool,
}

fn scan_lines(buffer: &Buffer) -> Vec<LineFacts> {
    let frontmatter = frontmatter_range(buffer);
    let mut facts = Vec::with_capacity(buffer.line_count());
    let mut fence = Fence::default();
    let mut fence_quotes = 0usize;
    for (line, slice) in buffer.line_slices().enumerate() {
        if frontmatter
            .as_ref()
            .is_some_and(|range| range.contains(&line))
        {
            facts.push(LineFacts {
                frontmatter: true,
                ..LineFacts::default()
            });
            fence = Fence::default();
            fence_quotes = 0;
            continue;
        }
        let prefix = prefix_of(slice);
        let inside = fence.is_inside();
        // Outside a fence only marker-like lines can change the state. Inside one every line must
        // be checked: a line that drops the blockquote depth ends the fence.
        let (fence_line, next) = if inside || fence_candidate(slice) {
            classify_fence(&slice.to_string(), fence)
        } else {
            (FenceLine::default(), fence)
        };
        let in_code = fence_line.in_code;
        facts.push(LineFacts {
            in_code,
            quote_depth: if in_code && inside {
                fence_quotes
            } else {
                prefix.quotes
            },
            content_start: prefix.content_start,
            list_candidate: prefix.list,
            frontmatter: false,
        });
        if !inside && fence_line.is_fence && next.is_inside() {
            fence_quotes = prefix.quotes;
        }
        if !next.is_inside() {
            fence_quotes = 0;
        }
        fence = next;
    }
    facts
}

/// Indentation, quote markers and list-marker lookahead of a line, without allocating.
struct Prefix {
    quotes: usize,
    content_start: usize,
    list: bool,
}

fn prefix_of(slice: RopeSlice<'_>) -> Prefix {
    let chars = slice.len_chars();
    let mut at = 0;
    while at < chars && matches!(slice.char(at), ' ' | '\t') {
        at += 1;
    }
    let mut quotes = 0;
    // A quote marker may be followed by one space and repeat: `> > text`.
    loop {
        let mut probe = at;
        while probe < chars && matches!(slice.char(probe), ' ' | '\t') {
            probe += 1;
        }
        if probe < chars && slice.char(probe) == '>' {
            quotes += 1;
            at = probe + 1;
            if at < chars && matches!(slice.char(at), ' ' | '\t') {
                at += 1;
            }
        } else {
            break;
        }
    }
    // Spaces between the quote markers and the content are item indentation, so the content
    // column is where a nested item or continuation line has to start.
    while at < chars && matches!(slice.char(at), ' ' | '\t') {
        at += 1;
    }
    Prefix {
        quotes,
        content_start: slice.char_to_byte(at),
        list: list_candidate(slice, at),
    }
}

/// Whether the content at `at` starts like a list item. The exact marker is parsed later; this
/// only keeps the scan from decoding every paragraph line.
fn list_candidate(slice: RopeSlice<'_>, at: usize) -> bool {
    let chars = slice.len_chars();
    if at >= chars {
        return false;
    }
    match slice.char(at) {
        '-' | '*' | '+' => at + 1 < chars && matches!(slice.char(at + 1), ' ' | '\t'),
        _ => {
            let mut digits = 0;
            while digits < 9 && at + digits < chars && slice.char(at + digits).is_ascii_digit() {
                digits += 1;
            }
            digits > 0
                && at + digits + 1 < chars
                && matches!(slice.char(at + digits), '.' | ')')
                && matches!(slice.char(at + digits + 1), ' ' | '\t')
        }
    }
}

/// Heading level of a line: up to three spaces, one to six `#`, then a space or the line end.
fn heading_level(slice: RopeSlice<'_>) -> Option<u8> {
    let chars = slice.len_chars();
    let mut at = 0;
    while at < chars && at < 3 && slice.char(at) == ' ' {
        at += 1;
    }
    let mut hashes = 0;
    while hashes < 7 && at + hashes < chars && slice.char(at + hashes) == '#' {
        hashes += 1;
    }
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = at + hashes;
    if after < chars && !matches!(slice.char(after), ' ' | '\t' | '\n' | '\r') {
        return None;
    }
    u8::try_from(hashes).ok()
}

fn is_blank(slice: RopeSlice<'_>) -> bool {
    slice.chars().all(char::is_whitespace)
}

fn heading_ranges(buffer: &Buffer, facts: &[LineFacts], ranges: &mut Vec<FoldRange>) {
    let headings: Vec<(usize, u8)> = facts
        .iter()
        .enumerate()
        .filter(|(_, fact)| !fact.in_code && !fact.frontmatter)
        .filter_map(|(line, _)| heading_level(buffer.line_slice(line)).map(|level| (line, level)))
        .collect();
    let last_content = buffer.last_content_line();
    for (index, &(line, level)) in headings.iter().enumerate() {
        let next = headings[index + 1..]
            .iter()
            .find(|(_, candidate)| *candidate <= level)
            .map_or(last_content, |&(next, _)| next.saturating_sub(1));
        let mut end = next.min(last_content);
        while end > line && is_blank(buffer.line_slice(end)) {
            end -= 1;
        }
        if end > line {
            ranges.push(FoldRange {
                kind: FoldKind::Heading(level),
                start_line: line,
                end_line: end,
            });
        }
    }
}

fn list_ranges(buffer: &Buffer, facts: &[LineFacts], ranges: &mut Vec<FoldRange>) {
    for (line, facts_line) in facts.iter().enumerate() {
        if facts_line.in_code || facts_line.frontmatter || !facts_line.list_candidate {
            continue;
        }
        let start = parse_line_start(&buffer.line(line));
        let Some(list) = &start.list else {
            continue;
        };
        // Children start at the column of the item content, as in CommonMark: a wider marker moves
        // the column. A task box is inline content, so its own item nests at the box.
        let content = list.task_span.as_ref().map_or(list.end, |span| span.start);
        let mut last = line;
        let mut in_child_fence = false;
        let mut index = line + 1;
        while let Some(child) = facts.get(index) {
            if child.frontmatter {
                break;
            }
            if in_child_fence {
                last = index;
                if !facts.get(index + 1).is_some_and(|next| next.in_code) {
                    in_child_fence = false;
                }
                index += 1;
                continue;
            }
            if child.in_code {
                // A fence that opens at the item column or deeper belongs to the item; one at or
                // before the item column is a new block and ends the fold.
                if child.content_start < content {
                    break;
                }
                in_child_fence = true;
                last = index;
                index += 1;
                continue;
            }
            if is_blank(buffer.line_slice(index)) {
                // Blank lines stay in the fold only when an indented line follows them; `last`
                // tracks the final one, so trailing blanks fall outside.
                index += 1;
                continue;
            }
            if child.content_start < content {
                break;
            }
            last = index;
            index += 1;
        }
        if last > line {
            ranges.push(FoldRange {
                kind: FoldKind::List,
                start_line: line,
                end_line: last,
            });
        }
    }
}

fn quote_ranges(facts: &[LineFacts], ranges: &mut Vec<FoldRange>) {
    let mut run_start: Option<usize> = None;
    for (line, fact) in facts.iter().enumerate() {
        if fact.quote_depth > 0 && !fact.frontmatter {
            run_start.get_or_insert(line);
            continue;
        }
        if let Some(start) = run_start.take()
            && line > start + 1
        {
            ranges.push(FoldRange {
                kind: FoldKind::Quote,
                start_line: start,
                end_line: line - 1,
            });
        }
    }
    if let Some(start) = run_start
        && facts.len() > start + 1
    {
        ranges.push(FoldRange {
            kind: FoldKind::Quote,
            start_line: start,
            end_line: facts.len() - 1,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{FoldKind, FoldRange, FoldState, compute_fold_ranges};
    use crate::Buffer;

    fn kinds(ranges: &[FoldRange]) -> Vec<(FoldKind, usize, usize)> {
        ranges
            .iter()
            .map(|range| (range.kind, range.start_line, range.end_line))
            .collect()
    }

    #[test]
    fn headings_fold_to_the_next_equal_or_higher_level() {
        let buffer =
            Buffer::new("# Uno\n\ntexto\n\n## Dos\n\nmás\n\n### Tres\n\nfin\n\n# Otro\n\nfinal\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![
                (FoldKind::Heading(1), 0, 10),
                (FoldKind::Heading(2), 4, 10),
                (FoldKind::Heading(3), 8, 10),
                (FoldKind::Heading(1), 12, 14),
            ]
        );
    }

    #[test]
    fn a_heading_without_a_body_has_no_range() {
        let buffer = Buffer::new("texto\n\n## Vacío\n\n# Siguiente\n");
        assert!(compute_fold_ranges(&buffer).is_empty());
    }

    #[test]
    fn hashes_inside_fences_and_frontmatter_are_not_headings() {
        let source = "---\ntitle: \"# no es título\"\n---\n\n# Real\n\n```sh\n# comentario\n# tampoco\n```\n\n~~~\n## ni aquí\n~~~\n\n## Sub\n\ntexto\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![
                (FoldKind::Heading(1), 4, 17),
                (FoldKind::Heading(2), 15, 17),
            ]
        );
    }

    #[test]
    fn a_shorter_fence_run_does_not_close_a_longer_one() {
        let buffer = Buffer::new("````\n# no\n```\n# tampoco\n````\n# sí\ntexto\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 5, 6)]
        );
    }

    #[test]
    fn a_hash_after_a_fence_counts_again() {
        let buffer = Buffer::new("```\n# no\n```\n# sí\ntexto\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 3, 4)]
        );
    }

    #[test]
    fn incomplete_frontmatter_is_body_text() {
        let buffer = Buffer::new("---\n# heading\ntexto\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 1, 2)]
        );
    }

    #[test]
    fn list_items_fold_nested_items_and_continuations() {
        let source = "- uno\n  - uno a\n    texto\n  - uno b\n- dos\n  1. pasa\n  2) sigue\n- tres\n* estrella\n  + dentro\n  * hermano\n+ más\n  * dentro dos\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![
                (FoldKind::List, 0, 3),
                (FoldKind::List, 1, 2),
                (FoldKind::List, 4, 6),
                (FoldKind::List, 8, 10),
                (FoldKind::List, 11, 12),
            ]
        );
    }

    #[test]
    fn tasks_fold_the_same_as_other_items() {
        let source = "- [ ] pendiente\n  - [x] hecha\n    detalle\n- fuera\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::List, 0, 2), (FoldKind::List, 1, 2)]
        );
    }

    #[test]
    fn blank_lines_stay_inside_a_list_but_not_at_its_end() {
        let source = "- item\n  continuación\n\n  más\n\n- fuera\n\n- otro\n  cuerpo\n\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::List, 0, 3), (FoldKind::List, 7, 8)]
        );
    }

    #[test]
    fn a_fence_inside_an_item_folds_with_it_but_a_top_level_fence_ends_it() {
        let nested = Buffer::new("- item\n  ```\n  código\n  ```\n  después\n- siguiente\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&nested)),
            vec![(FoldKind::List, 0, 4)]
        );

        let outdented = Buffer::new("- item\n```\n# no es título\n```\n- siguiente\n");
        assert!(compute_fold_ranges(&outdented).is_empty());
    }

    #[test]
    fn lists_inside_blockquotes_fold_their_children() {
        let buffer = Buffer::new("> - padre\n>   - hijo\n>     texto\n> fuera de la lista\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![
                (FoldKind::List, 0, 2),
                (FoldKind::Quote, 0, 3),
                (FoldKind::List, 1, 2),
            ]
        );
    }

    #[test]
    fn blockquotes_fold_contiguous_runs_of_two_or_more_lines() {
        let source = "> uno\n> dos\n\n> tres\n\n> cuatro\n> cinco\n> seis\nfuera\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Quote, 0, 1), (FoldKind::Quote, 5, 7)]
        );
    }

    #[test]
    fn quoted_fences_stay_one_blockquote_run() {
        let buffer = Buffer::new("> ```\n> código\n> ```\n> más\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Quote, 0, 3)]
        );
    }

    #[test]
    fn quote_markers_inside_a_fence_are_code() {
        let buffer = Buffer::new("```\n> no es cita\n> tampoco\n```\n> sí\n> también\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Quote, 4, 5)]
        );
    }

    #[test]
    fn ranges_nest_across_kinds() {
        let source = "# Sección\n\n> cita uno\n> cita dos\n\n- item\n  - hijo\n";
        let buffer = Buffer::new(source);
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![
                (FoldKind::Heading(1), 0, 6),
                (FoldKind::Quote, 2, 3),
                (FoldKind::List, 5, 6),
            ]
        );
    }

    #[test]
    fn frontmatter_can_close_with_dots() {
        let buffer = Buffer::new("---\n# no\ntitle: x\n...\n# sí\ncuerpo\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 4, 5)]
        );
    }

    #[test]
    fn multibyte_text_and_crlf_keep_line_indices() {
        let buffer =
            Buffer::new("# Añadido 🙂\r\n\r\ntexto 😀\r\n\r\n- café\r\n  continuación\r\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 0, 5), (FoldKind::List, 4, 5)]
        );
    }

    #[test]
    fn indented_hash_and_hashes_without_a_space_are_text() {
        let buffer = Buffer::new("#no\n    # tampoco\n####### siete\n\n# sí\ncuerpo\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Heading(1), 4, 5)]
        );
    }

    #[test]
    fn a_hash_inside_a_quote_is_not_a_heading() {
        let buffer = Buffer::new("> # no\n> texto\n> más\n");
        assert_eq!(
            kinds(&compute_fold_ranges(&buffer)),
            vec![(FoldKind::Quote, 0, 2)]
        );
    }

    #[test]
    fn fold_state_folds_unfolds_and_reports_visible_lines() {
        let buffer = Buffer::new("# Uno\ntexto\n## Dos\nmás\n");
        let ranges = compute_fold_ranges(&buffer);
        let mut state = FoldState::default();
        assert_eq!(
            kinds(&ranges),
            vec![(FoldKind::Heading(1), 0, 3), (FoldKind::Heading(2), 2, 3)]
        );
        assert!(!state.fold(1, &ranges));
        assert!(state.fold(0, &ranges));
        assert!(state.is_folded(0));
        assert!(state.is_hidden(1, &ranges));
        assert!(state.is_hidden(3, &ranges));
        assert!(!state.is_hidden(0, &ranges));
        assert_eq!(state.visible_lines(4, &ranges), vec![0]);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![0]);

        assert!(!state.toggle(0, &ranges));
        assert!(!state.is_folded(0));
        assert!(!state.unfold(0));
        assert_eq!(state.visible_lines(4, &ranges), vec![0, 1, 2, 3]);
    }

    #[test]
    fn fold_all_and_unfold_all_cover_nested_ranges() {
        let buffer = Buffer::new("# A\n## B\ntexto\n\n> uno\n> dos\n");
        let ranges = compute_fold_ranges(&buffer);
        let mut state = FoldState::default();
        state.fold_all(&ranges);
        assert_eq!(
            state.folded_lines().collect::<Vec<_>>(),
            ranges
                .iter()
                .map(|range| range.start_line)
                .collect::<Vec<_>>()
        );
        assert_eq!(state.visible_lines(6, &ranges), vec![0]);
        state.unfold_all();
        assert!(state.is_empty());
        assert_eq!(state.visible_lines(6, &ranges), vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn unfold_containing_reveals_a_jump_target_through_nested_folds() {
        let buffer = Buffer::new("# A\n## B\ntexto\nmás\n");
        let ranges = compute_fold_ranges(&buffer);
        let mut state = FoldState::default();
        state.fold_all(&ranges);
        assert!(state.is_hidden(3, &ranges));
        assert!(!state.unfold_containing(0, &ranges));
        assert!(state.unfold_containing(2, &ranges));
        assert!(!state.is_hidden(2, &ranges));
        assert_eq!(state.folded_lines().count(), 0);
    }

    #[test]
    fn unfold_containing_leaves_folds_that_do_not_hide_the_target() {
        let buffer = Buffer::new("# A\ntexto\n\n# B\nmás\n");
        let ranges = compute_fold_ranges(&buffer);
        let mut state = FoldState::default();
        state.fold_all(&ranges);
        assert!(state.unfold_containing(4, &ranges));
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![0]);
        assert!(state.is_hidden(1, &ranges));
    }

    #[test]
    fn edits_shift_folds_and_drop_the_ones_whose_start_was_replaced() {
        let mut state = FoldState::default();
        state.fold_all(&[
            FoldRange {
                kind: FoldKind::Heading(1),
                start_line: 2,
                end_line: 5,
            },
            FoldRange {
                kind: FoldKind::Heading(1),
                start_line: 10,
                end_line: 12,
            },
        ]);

        state.adjust_for_edit(0, 0, 2);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![4, 12]);

        state.adjust_for_edit(4, 1, 1);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![12]);

        state.adjust_for_edit(1, 3, 0);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![9]);

        state.adjust_for_edit(9, 2, 0);
        assert!(state.is_empty());
    }

    #[test]
    fn an_edit_inside_a_fold_keeps_its_start() {
        let mut state = FoldState::default();
        state.fold_all(&[FoldRange {
            kind: FoldKind::Heading(1),
            start_line: 0,
            end_line: 6,
        }]);
        state.adjust_for_edit(2, 1, 4);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![0]);
        state.adjust_for_edit(5, 3, 0);
        assert_eq!(state.folded_lines().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn a_stale_fold_start_hides_nothing() {
        let mut state = FoldState::default();
        state.fold_all(&[FoldRange {
            kind: FoldKind::Heading(1),
            start_line: 0,
            end_line: 3,
        }]);
        let ranges = compute_fold_ranges(&Buffer::new("# A\n"));
        assert!(!state.is_hidden(1, &ranges));
        assert_eq!(state.visible_lines(2, &ranges), vec![0, 1]);
    }

    #[test]
    fn large_documents_fold_every_block() {
        let mut source = String::new();
        for index in 0..2_000 {
            source.push_str("# Sección ");
            source.push_str(&index.to_string());
            source.push_str("\n\n- item\n  - anidado\n\n> cita\n> más\n\ntexto\n\n");
        }
        let buffer = Buffer::new(&source);
        let ranges = compute_fold_ranges(&buffer);
        assert_eq!(ranges.len(), 2_000 * 3);
        for range in &ranges {
            assert!(range.start_line < range.end_line);
            assert!(range.end_line < buffer.line_count());
        }
        assert!(
            ranges
                .windows(2)
                .all(|pair| (pair[0].start_line, pair[0].end_line)
                    <= (pair[1].start_line, pair[1].end_line))
        );

        let mut state = FoldState::default();
        state.fold_all(&ranges);
        let visible = state.visible_lines(buffer.line_count(), &ranges);
        // Each heading hides its body, so the heading line and the blank after it stay, plus
        // the empty line a trailing newline leaves at the end.
        assert_eq!(visible.len(), 2_000 * 2 + 1);
        assert_eq!(state.folded_lines().count(), ranges.len());
    }
}
