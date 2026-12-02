use std::ops::Range;

use ropey::RopeSlice;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

use crate::Buffer;

/// Whether `c` belongs to a word for word-wise deletion, double-click and word commands.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts_word(buffer: &Buffer, range: &Range<usize>) -> bool {
    buffer.char_at(range.start).is_some_and(is_word_char)
}

fn is_space(buffer: &Buffer, range: &Range<usize>) -> bool {
    buffer.char_at(range.start).is_some_and(char::is_whitespace)
}

/// A line's rope chunks with their byte start, for grapheme cursors and byte runs.
fn slice_chunks(slice: RopeSlice<'_>) -> Vec<(usize, &str)> {
    let mut chunks = Vec::new();
    let mut start = 0;
    for chunk in slice.chunks() {
        chunks.push((start, chunk));
        start += chunk.len();
    }
    chunks
}

fn chunk_index(chunks: &[(usize, &str)], at: usize) -> usize {
    chunks
        .partition_point(|(start, _)| *start <= at)
        .saturating_sub(1)
}

fn byte_before(chunks: &[(usize, &str)], at: usize) -> Option<u8> {
    if at == 0 {
        return None;
    }
    let index = chunk_index(chunks, at - 1);
    let offset = at - chunks[index].0;
    chunks[index].1.as_bytes().get(offset - 1).copied()
}

fn provide_pre_context(cursor: &mut GraphemeCursor, chunks: &[(usize, &str)], offset: usize) {
    if let Some((start, chunk)) = chunks
        .iter()
        .rev()
        .find(|(start, chunk)| *start + chunk.len() == offset)
    {
        cursor.provide_context(chunk, *start);
    }
}

/// The extended grapheme cluster that ends at `pos`, if any.
///
/// The cursor walks the rope chunks, so a long prefix is never copied.
pub(crate) fn grapheme_before(buffer: &Buffer, pos: usize) -> Option<Range<usize>> {
    if pos == 0 || buffer.is_empty() {
        return None;
    }
    let pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    if pos == 0 {
        return None;
    }
    let line = buffer.byte_to_line(pos);
    let line_start = buffer.line_start(line);
    if pos == line_start {
        let range = buffer.line_end(line - 1)..pos;
        if range.start >= range.end {
            debug_assert!(false, "grapheme_before({pos}) made no progress: {range:?}");
            return None;
        }
        return Some(range);
    }
    let slice = buffer.line_slice(line);
    let local = pos - line_start;
    let chunks = slice_chunks(slice);
    let mut cursor = GraphemeCursor::new(local, slice.len_bytes(), true);
    let mut index = chunk_index(&chunks, local.saturating_sub(1));
    let attempts = chunks.len() + 2;
    for _ in 0..attempts {
        match cursor.prev_boundary(chunks[index].1, chunks[index].0) {
            Ok(Some(start)) => {
                let range = line_start + start..pos;
                if range.start >= range.end {
                    debug_assert!(false, "grapheme_before({pos}) made no progress: {range:?}");
                    return None;
                }
                return Some(range);
            }
            Ok(None) => return None,
            Err(GraphemeIncomplete::PrevChunk) => {
                if index == 0 {
                    debug_assert!(
                        false,
                        "grapheme_before({pos}) needs a chunk before the line"
                    );
                    return None;
                }
                index -= 1;
            }
            Err(GraphemeIncomplete::PreContext(offset)) => {
                provide_pre_context(&mut cursor, &chunks, offset);
            }
            Err(_) => return None,
        }
    }
    None
}

/// The extended grapheme cluster that starts at `pos`, if any.
pub(crate) fn grapheme_after(buffer: &Buffer, pos: usize) -> Option<Range<usize>> {
    let pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    if pos >= buffer.len_bytes() {
        return None;
    }
    let line = buffer.byte_to_line(pos);
    let line_start = buffer.line_start(line);
    let line_end = buffer.line_end(line);
    if pos >= line_end {
        let range = pos..buffer.line_start(line + 1);
        if range.start >= range.end {
            debug_assert!(false, "grapheme_after({pos}) made no progress: {range:?}");
            return None;
        }
        return Some(range);
    }
    let slice = buffer.line_slice(line);
    let local = pos - line_start;
    let chunks = slice_chunks(slice);
    let mut cursor = GraphemeCursor::new(local, slice.len_bytes(), true);
    let mut index = chunk_index(&chunks, local);
    let attempts = chunks.len() + 2;
    for _ in 0..attempts {
        match cursor.next_boundary(chunks[index].1, chunks[index].0) {
            Ok(Some(end)) => {
                let range = pos..line_start + end;
                if range.start >= range.end {
                    debug_assert!(false, "grapheme_after({pos}) made no progress: {range:?}");
                    return None;
                }
                return Some(range);
            }
            Ok(None) => return None,
            Err(GraphemeIncomplete::NextChunk) => {
                index += 1;
                if index >= chunks.len() {
                    debug_assert!(false, "grapheme_after({pos}) needs a chunk past the line");
                    return None;
                }
            }
            Err(GraphemeIncomplete::PreContext(offset)) => {
                provide_pre_context(&mut cursor, &chunks, offset);
            }
            Err(_) => return None,
        }
    }
    None
}

/// One grapheme step backward that must move the position.
fn step_back(buffer: &Buffer, pos: usize) -> Option<Range<usize>> {
    let range = grapheme_before(buffer, pos)?;
    if range.end != pos || range.start >= pos {
        debug_assert!(false, "backward step at {pos} did not progress: {range:?}");
        return None;
    }
    Some(range)
}

/// One grapheme step forward that must move the position.
fn step_forward(buffer: &Buffer, pos: usize) -> Option<Range<usize>> {
    let range = grapheme_after(buffer, pos)?;
    if range.start != pos || range.end <= pos {
        debug_assert!(false, "forward step at {pos} did not progress: {range:?}");
        return None;
    }
    Some(range)
}

/// The word under or next to `pos`, in bytes. Empty when the caret is between non-word characters.
pub fn word_range(buffer: &Buffer, pos: usize) -> Range<usize> {
    let pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    let at = grapheme_after(buffer, pos).filter(|g| starts_word(buffer, g));
    let before = grapheme_before(buffer, pos).filter(|g| starts_word(buffer, g));
    let anchor = match (at, before) {
        (Some(g), _) => g.start,
        (None, Some(g)) => g.end,
        (None, None) => return pos..pos,
    };
    let mut start = anchor;
    while let Some(g) = step_back(buffer, start) {
        if !starts_word(buffer, &g) {
            break;
        }
        start = g.start;
    }
    let mut end = anchor;
    while let Some(g) = step_forward(buffer, end) {
        if !starts_word(buffer, &g) {
            break;
        }
        end = g.end;
    }
    start..end
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn ascii_run_back(chunks: &[(usize, &str)], at: usize, class: impl Fn(u8) -> bool) -> usize {
    if at == 0 {
        return 0;
    }
    let mut index = chunk_index(chunks, at - 1);
    let mut offset = at - chunks[index].0;
    loop {
        let bytes = chunks[index].1.as_bytes();
        while offset > 0 {
            let byte = bytes[offset - 1];
            if byte < 0x80 && class(byte) {
                offset -= 1;
            } else {
                return chunks[index].0 + offset;
            }
        }
        if index == 0 {
            return 0;
        }
        index -= 1;
        offset = chunks[index].1.len();
    }
}

/// Start of the word deleted by a backward word deletion at `pos`.
///
/// ASCII runs are scanned over the rope chunks directly; combining marks and other non-ASCII
/// clusters go through the grapheme cursor. A line start falls back to the grapheme walk so the
/// deletion can join the previous line.
pub(crate) fn word_start_before(buffer: &Buffer, pos: usize) -> usize {
    let pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    if pos == 0 {
        return 0;
    }
    let line = buffer.byte_to_line(pos);
    let line_start = buffer.line_start(line);
    let slice = buffer.line_slice(line);
    let chunks = slice_chunks(slice);
    let mut at = pos - line_start;

    loop {
        at = ascii_run_back(&chunks, at, |byte| byte.is_ascii_whitespace());
        if at == 0 {
            return word_start_before_graphemes(buffer, line_start);
        }
        let Some(byte) = byte_before(&chunks, at) else {
            return 0;
        };
        if byte < 0x80 {
            break;
        }
        let Some(g) = grapheme_before(buffer, line_start + at) else {
            break;
        };
        if !is_space(buffer, &g) {
            break;
        }
        at = g.start - line_start;
        if at == 0 {
            return word_start_before_graphemes(buffer, line_start);
        }
    }

    let Some(previous) = byte_before(&chunks, at) else {
        return line_start;
    };
    let word = if previous < 0x80 {
        is_word_byte(previous)
    } else {
        let Some(g) = grapheme_before(buffer, line_start + at) else {
            return line_start + at;
        };
        starts_word(buffer, &g)
    };

    loop {
        at = ascii_run_back(&chunks, at, |byte| {
            if word {
                is_word_byte(byte)
            } else {
                !byte.is_ascii_whitespace() && !is_word_byte(byte)
            }
        });
        if at == 0 {
            break;
        }
        let Some(byte) = byte_before(&chunks, at) else {
            break;
        };
        if byte < 0x80 {
            break;
        }
        let Some(g) = grapheme_before(buffer, line_start + at) else {
            break;
        };
        let matches = if word {
            starts_word(buffer, &g)
        } else {
            !starts_word(buffer, &g) && !is_space(buffer, &g)
        };
        if !matches {
            break;
        }
        at = g.start - line_start;
    }
    line_start + at
}

fn word_start_before_graphemes(buffer: &Buffer, pos: usize) -> usize {
    let mut pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    while let Some(g) = step_back(buffer, pos) {
        if !is_space(buffer, &g) {
            break;
        }
        pos = g.start;
    }
    let Some(first) = grapheme_before(buffer, pos) else {
        return 0;
    };
    let word = starts_word(buffer, &first);
    let mut boundary = pos;
    while let Some(g) = step_back(buffer, boundary) {
        let matches = if word {
            starts_word(buffer, &g)
        } else {
            !starts_word(buffer, &g) && !is_space(buffer, &g)
        };
        if !matches {
            break;
        }
        boundary = g.start;
    }
    boundary
}

/// End of the word deleted by a forward word deletion at `pos`.
///
/// Consumes the word or punctuation run at the caret and the whitespace after it, so deleting
/// from the start of a word leaves the next word at the caret.
pub(crate) fn word_end_after(buffer: &Buffer, pos: usize) -> usize {
    let pos = buffer.clamp_boundary(pos.min(buffer.len_bytes()));
    let Some(first) = grapheme_after(buffer, pos) else {
        return pos;
    };
    let mut end = pos;
    if is_space(buffer, &first) {
        while let Some(g) = step_forward(buffer, end) {
            if !is_space(buffer, &g) {
                break;
            }
            end = g.end;
        }
        return end;
    }
    let word = starts_word(buffer, &first);
    while let Some(g) = step_forward(buffer, end) {
        let matches = if word {
            starts_word(buffer, &g)
        } else {
            !starts_word(buffer, &g) && !is_space(buffer, &g)
        };
        if !matches {
            break;
        }
        end = g.end;
    }
    while let Some(g) = step_forward(buffer, end) {
        if !is_space(buffer, &g) {
            break;
        }
        end = g.end;
    }
    end
}

/// Structural prefix of a line: indentation, quote markers and a list item marker.
///
/// All offsets are byte offsets relative to the start of the line. Commands use this to continue a
/// list, end an empty item or add a checkbox without re-deriving Markdown rules at each call site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineStart {
    /// Leading spaces and tabs before any quote marker.
    pub indent_end: usize,
    /// First `>` of the quote prefix, or `indent_end` when there is none.
    pub quote_start: usize,
    /// Just past the last quote marker and the space that follows it.
    pub quote_end: usize,
    /// Start of the innermost `>` marker.
    pub last_quote_start: usize,
    /// Number of `>` markers.
    pub quotes: usize,
    /// Start of the block content: after indentation and quote markers.
    pub content_start: usize,
    /// Start of the item text: after a list marker and its trailing spaces.
    pub rest_start: usize,
    pub list: Option<ListMarker>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListMarker {
    /// First byte of the bullet or number.
    pub start: usize,
    /// Just past the bullet or number token, before its trailing spaces.
    pub token_end: usize,
    /// Just past the whole marker, including a task box and trailing spaces.
    pub end: usize,
    /// `-`, `*` or `+` for an unordered item.
    pub bullet: Option<char>,
    /// The first number of an ordered item.
    pub number: Option<u64>,
    /// `.` or `)` for an ordered item, the bullet otherwise.
    pub delimiter: char,
    /// The character inside `[ ]`: a space when unchecked, `x` or `X` when checked.
    pub task: Option<char>,
    /// The `[ ]` or `[x]` box, brackets included.
    pub task_span: Option<Range<usize>>,
}

fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

pub(crate) fn parse_line_start(text: &str) -> LineStart {
    let bytes = text.as_bytes();
    let len = bytes.len();

    let mut i = 0;
    while i < len && is_space_byte(bytes[i]) {
        i += 1;
    }
    let indent_end = i;

    let mut quote_start = indent_end;
    let mut quote_end = indent_end;
    let mut last_quote_start = indent_end;
    let mut quotes = 0;
    // A quote marker may be followed by one space and repeats: `> > text`.
    loop {
        let mut j = quote_end;
        while j < len && is_space_byte(bytes[j]) {
            j += 1;
        }
        if j < len && bytes[j] == b'>' {
            if quotes == 0 {
                quote_start = j;
            }
            last_quote_start = j;
            quotes += 1;
            j += 1;
            if j < len && is_space_byte(bytes[j]) {
                j += 1;
            }
            quote_end = j;
        } else {
            break;
        }
    }

    let content_start = quote_end;
    let mut at = content_start;
    // Spaces between a quote marker and a list marker are item indentation.
    while at < len && is_space_byte(bytes[at]) {
        at += 1;
    }

    let mut list = None;
    if at < len {
        let token_start = at;
        let bullet = match bytes[at] {
            b @ (b'-' | b'*' | b'+') => Some(char::from(b)),
            _ => None,
        };
        let mut number = None;
        let mut delimiter = ' ';
        let mut token_end = at;
        let mut ordered = false;
        if let Some(bullet) = bullet {
            if at + 1 < len && is_space_byte(bytes[at + 1]) {
                delimiter = bullet;
                token_end = at + 1;
            } else {
                token_end = 0;
            }
        } else {
            let mut digits = 0;
            while at + digits < len && bytes[at + digits].is_ascii_digit() {
                digits += 1;
            }
            if (1..=9).contains(&digits)
                && at + digits < len
                && matches!(bytes[at + digits], b'.' | b')')
            {
                let after = at + digits + 1;
                if after < len && is_space_byte(bytes[after]) {
                    number = text[at..at + digits].parse().ok();
                    delimiter = char::from(bytes[at + digits]);
                    token_end = after;
                    ordered = true;
                }
            }
        }

        if (ordered || bullet.is_some()) && token_end > token_start {
            let mut end = token_end;
            while end < len && is_space_byte(bytes[end]) {
                end += 1;
            }
            let mut task = None;
            let mut task_span = None;
            if end + 2 < len
                && bytes[end] == b'['
                && matches!(bytes[end + 1], b' ' | b'x' | b'X')
                && bytes[end + 2] == b']'
                && (end + 3 == len || is_space_byte(bytes[end + 3]))
            {
                task = Some(char::from(bytes[end + 1]));
                task_span = Some(end..end + 3);
                end = (end + 3).min(len);
                while end < len && is_space_byte(bytes[end]) {
                    end += 1;
                }
            }
            list = Some(ListMarker {
                start: token_start,
                token_end,
                end,
                bullet: if ordered { None } else { bullet },
                number,
                delimiter,
                task,
                task_span,
            });
        }
    }

    let rest_start = list.as_ref().map_or(content_start, |list| list.end);
    LineStart {
        indent_end,
        quote_start,
        quote_end,
        last_quote_start,
        quotes,
        content_start,
        rest_start,
        list,
    }
}

/// Whether a line opens, closes or sits inside a fenced code block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fence {
    marker: Option<(char, usize)>,
    quotes: usize,
}

impl Fence {
    pub fn is_inside(&self) -> bool {
        self.marker.is_some()
    }
}

/// Where a line sits relative to a fence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FenceLine {
    /// The line is an opening or closing fence marker.
    pub is_fence: bool,
    /// The line belongs to a fenced code block, markers included.
    pub in_code: bool,
}

/// Parses the quote markers at the start of a line: depth and the byte after the markers.
fn quote_prefix(bytes: &[u8]) -> (usize, usize) {
    let mut i = 0;
    let mut depth = 0;
    loop {
        let mut j = i;
        while j < bytes.len() && j - i < 4 && bytes[j] == b' ' {
            j += 1;
        }
        if j - i > 3 || j >= bytes.len() || bytes[j] != b'>' {
            break;
        }
        depth += 1;
        i = j + 1;
        if i < bytes.len() && is_space_byte(bytes[i]) {
            i += 1;
        }
    }
    if depth == 0 { (0, 0) } else { (depth, i) }
}

/// Classifies one line against the fence state at its start and reports the state after it.
///
/// A fence starts with three or more backticks or tildes indented at most three spaces, inside
/// any number of blockquote markers. It closes with the same character and at least as many of
/// them, and nothing but spaces after. A line that leaves the quote also leaves the fence.
pub(crate) fn classify_fence(text: &str, state: Fence) -> (FenceLine, Fence) {
    let bytes = text.as_bytes();
    let (quotes, quote_end) = quote_prefix(bytes);
    if state.marker.is_some() && quotes < state.quotes {
        return (FenceLine::default(), Fence::default());
    }
    let mut i = quote_end;
    while i < bytes.len() && i - quote_end < 3 && bytes[i] == b' ' {
        i += 1;
    }
    let marker = bytes.get(i).copied();
    let marker = match marker {
        Some(b @ (b'`' | b'~')) => Some(b),
        _ => None,
    };
    let Some(marker) = marker else {
        let in_code = state.is_inside();
        return (
            FenceLine {
                is_fence: false,
                in_code,
            },
            state,
        );
    };
    let mut run = 0;
    while i + run < bytes.len() && bytes[i + run] == marker {
        run += 1;
    }
    if run < 3 {
        let in_code = state.is_inside();
        return (
            FenceLine {
                is_fence: false,
                in_code,
            },
            state,
        );
    }
    let rest = &bytes[i + run..];
    let closes = state.marker.is_some_and(|(open, width)| {
        open == char::from(marker) && run >= width && rest.iter().all(|b| b.is_ascii_whitespace())
    });
    if closes {
        return (
            FenceLine {
                is_fence: true,
                in_code: true,
            },
            Fence::default(),
        );
    }
    if state.is_inside() {
        (
            FenceLine {
                is_fence: false,
                in_code: true,
            },
            state,
        )
    } else {
        (
            FenceLine {
                is_fence: true,
                in_code: true,
            },
            Fence {
                marker: Some((char::from(marker), run)),
                quotes,
            },
        )
    }
}

/// A cheap pre-check before decoding a line for a fence.
///
/// Most lines are list items or paragraphs and fail after one character lookup. It walks a rope
/// slice directly, so a fence scan over a long note does not allocate or resolve a byte offset
/// per line.
pub(crate) fn fence_candidate(slice: ropey::RopeSlice<'_>) -> bool {
    let chars = slice.len_chars();
    if chars == 0 {
        return false;
    }
    let first = slice
        .chunks()
        .next()
        .and_then(|chunk| chunk.as_bytes().first())
        .copied();
    match first {
        Some(b' ' | b'\t' | b'>' | b'`' | b'~') => {}
        _ => return false,
    }
    let mut at = 0;
    loop {
        let mut spaces = 0;
        while at < chars && spaces < 4 && slice.char(at) == ' ' {
            at += 1;
            spaces += 1;
        }
        if spaces > 3 || at >= chars || slice.char(at) != '>' {
            break;
        }
        at += 1;
        if at < chars && matches!(slice.char(at), ' ' | '\t') {
            at += 1;
        }
    }
    let mut spaces = 0;
    while at < chars && spaces < 4 && slice.char(at) == ' ' {
        at += 1;
        spaces += 1;
    }
    at < chars && matches!(slice.char(at), '`' | '~')
}

/// The leading YAML block, `---` included. It is shown as source and never scanned as prose.
pub(crate) fn frontmatter_range(buffer: &Buffer) -> Option<Range<usize>> {
    let first = buffer.line(0);
    let first = first.strip_prefix('\u{feff}').unwrap_or(&first);
    if first.trim_end() != "---" {
        return None;
    }
    for line in 1..buffer.line_count() {
        let text = buffer.line(line);
        let trimmed = text.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return Some(0..line + 1);
        }
    }
    // An unterminated block is body text, as in core-markdown.
    None
}

#[cfg(test)]
mod tests {
    use super::{
        Fence, LineStart, ListMarker, classify_fence, parse_line_start, word_start_before,
    };
    use crate::Buffer;

    #[test]
    fn word_boundaries_cover_accents_and_underscores() {
        let buffer = Buffer::new("hola mundo_2, otra");
        assert_eq!(super::word_range(&buffer, 7), 5..12);
        assert_eq!(super::word_range(&buffer, 12), 5..12);
        assert_eq!(super::word_range(&buffer, 13), 13..13);
        assert_eq!(super::word_range(&buffer, 14), 14..18);
        assert_eq!(word_start_before(&buffer, 10), 5);
        assert_eq!(word_start_before(&buffer, 12), 5);

        let accents = Buffer::new("café au lait");
        assert_eq!(super::word_range(&accents, 1), 0..5);
        assert_eq!(super::word_range(&accents, 7), 6..8);
    }

    #[test]
    fn graphemes_stay_whole_and_cross_line_endings_as_one_unit() {
        let buffer = Buffer::new("a\r\n👨‍👩‍👧🇪🇸e\u{301}");
        let family = 4 + 3 + 4 + 3 + 4;
        let flag = 8;
        assert_eq!(
            super::grapheme_before(&buffer, 3),
            Some(1..3),
            "CRLF is one cluster"
        );
        assert_eq!(super::grapheme_after(&buffer, 3), Some(3..3 + family));
        assert_eq!(
            super::grapheme_after(&buffer, 3 + family),
            Some(3 + family..3 + family + flag)
        );
        let accent = 3 + family + flag;
        assert_eq!(
            super::grapheme_after(&buffer, accent),
            Some(accent..buffer.len_bytes())
        );
        assert_eq!(
            super::grapheme_before(&buffer, buffer.len_bytes()),
            Some(accent..buffer.len_bytes())
        );
    }

    #[test]
    fn parses_quote_and_task_prefixes() {
        let start = parse_line_start("  >  - [x] tarea");
        assert_eq!(start.indent_end, 2);
        assert_eq!(start.quotes, 1);
        assert_eq!(start.quote_start, 2);
        assert_eq!(start.quote_end, 4);
        assert_eq!(start.content_start, 4);
        assert_eq!(
            start.list,
            Some(ListMarker {
                start: 5,
                token_end: 6,
                end: 11,
                bullet: Some('-'),
                number: None,
                delimiter: '-',
                task: Some('x'),
                task_span: Some(7..10),
            })
        );
        assert_eq!(start.rest_start, 11);
    }

    #[test]
    fn plain_lines_have_no_prefix() {
        #[allow(clippy::default_trait_access)]
        let expected = LineStart::default();
        assert_eq!(parse_line_start("texto"), expected);
        assert_eq!(parse_line_start(""), expected);
        assert_eq!(parse_line_start("-sin espacio").list, None);
        assert_eq!(parse_line_start("1. uno").list.unwrap().number, Some(1));
    }

    #[test]
    fn fences_track_their_marker_width_and_quote_depth() {
        let (line, state) = classify_fence("```rust", Fence::default());
        assert!(line.is_fence && line.in_code);
        assert!(state.is_inside());
        let (line, state) = classify_fence("~~~", state);
        assert!(!line.is_fence);
        assert!(line.in_code);
        assert!(state.is_inside());
        let (line, state) = classify_fence("```", state);
        assert!(line.is_fence);
        assert!(!state.is_inside());
        assert!(!classify_fence("    ```", Fence::default()).0.in_code);

        let (line, state) = classify_fence("> ```rust", Fence::default());
        assert!(line.is_fence && line.in_code);
        let (line, state) = classify_fence("> code", state);
        assert!(line.in_code);
        assert!(state.is_inside());
        let (line, state) = classify_fence("outside", state);
        assert!(!line.in_code);
        assert!(!state.is_inside());
    }
}
