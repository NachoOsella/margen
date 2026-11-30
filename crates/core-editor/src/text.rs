use std::ops::Range;

use crate::Buffer;

/// Whether `c` belongs to a word for word-wise deletion, double-click and word commands.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word under or next to `pos`. Empty when the caret is between two non-word characters.
pub fn word_range(buffer: &Buffer, pos: usize) -> Range<usize> {
    let pos = pos.min(buffer.len_chars());
    let inside = buffer.char_at(pos).filter(|c| is_word_char(*c));
    let before = pos
        .checked_sub(1)
        .and_then(|previous| buffer.char_at(previous))
        .filter(|c| is_word_char(*c));
    let anchor = match (inside, before) {
        (Some(_), _) => pos,
        (None, Some(_)) => pos - 1,
        (None, None) => return pos..pos,
    };
    let mut start = anchor;
    while start > 0 && buffer.char_at(start - 1).is_some_and(is_word_char) {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < buffer.len_chars() && buffer.char_at(end).is_some_and(is_word_char) {
        end += 1;
    }
    start..end
}

/// Start of the word deleted by a backward word deletion at `pos`.
///
/// Skips the whitespace before the caret, then one word or one run of punctuation. At the start
/// of the document this is `0`, which can join the caret with the previous line.
pub(crate) fn word_start_before(buffer: &Buffer, pos: usize) -> usize {
    let mut pos = pos.min(buffer.len_chars());
    while pos > 0 && buffer.char_at(pos - 1).is_some_and(char::is_whitespace) {
        pos -= 1;
    }
    let Some(before) = pos.checked_sub(1).and_then(|at| buffer.char_at(at)) else {
        return 0;
    };
    if is_word_char(before) {
        while pos > 0 && buffer.char_at(pos - 1).is_some_and(is_word_char) {
            pos -= 1;
        }
    } else {
        while pos > 0 {
            let c = buffer
                .char_at(pos - 1)
                .expect("position is inside the buffer");
            if c.is_whitespace() || is_word_char(c) {
                break;
            }
            pos -= 1;
        }
    }
    pos
}

/// End of the word deleted by a forward word deletion at `pos`.
///
/// Consumes the word or punctuation run at the caret and the whitespace after it, so deleting
/// from the start of a word leaves the next word at the caret.
pub(crate) fn word_end_after(buffer: &Buffer, pos: usize) -> usize {
    let mut pos = pos.min(buffer.len_chars());
    let class = buffer.char_at(pos).map(|c| {
        if c.is_whitespace() {
            0
        } else if is_word_char(c) {
            1
        } else {
            2
        }
    });
    let Some(class) = class else {
        return pos;
    };
    while pos < buffer.len_chars() {
        let c = buffer.char_at(pos).expect("position is inside the buffer");
        let matches = match class {
            0 => c.is_whitespace(),
            1 => is_word_char(c),
            _ => !c.is_whitespace() && !is_word_char(c),
        };
        if !matches {
            break;
        }
        pos += 1;
    }
    if class != 0 {
        while pos < buffer.len_chars() && buffer.char_at(pos).is_some_and(char::is_whitespace) {
            pos += 1;
        }
    }
    pos
}

/// Structural prefix of a line: indentation, quote markers and a list item marker.
///
/// All offsets are characters relative to the start of the line. Commands use this to continue a
/// list, end an empty item or add a checkbox without re-deriving Markdown rules at each call site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineStart {
    /// Leading spaces and tabs before any quote marker.
    pub indent_end: usize,
    /// First `>` of the quote prefix, or `indent_end` when there is none.
    pub quote_start: usize,
    /// Just past the last quote marker and the space that follows it.
    pub quote_end: usize,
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
    /// First character of the bullet or number.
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

pub(crate) fn parse_line_start(text: &str) -> LineStart {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();

    let mut i = 0;
    while i < len && matches!(chars[i], ' ' | '\t') {
        i += 1;
    }
    let indent_end = i;

    let mut quote_start = indent_end;
    let mut quote_end = indent_end;
    let mut quotes = 0;
    // A quote marker may be followed by one space and repeats: `> > text`.
    loop {
        let mut j = quote_end;
        while j < len && matches!(chars[j], ' ' | '\t') {
            j += 1;
        }
        if j < len && chars[j] == '>' {
            if quotes == 0 {
                quote_start = j;
            }
            quotes += 1;
            j += 1;
            if j < len && matches!(chars[j], ' ' | '\t') {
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
    while at < len && matches!(chars[at], ' ' | '\t') {
        at += 1;
    }

    let mut list = None;
    if at < len {
        let token_start = at;
        let bullet = match chars[at] {
            c @ ('-' | '*' | '+') => Some(c),
            _ => None,
        };
        let mut number = None;
        let mut delimiter = ' ';
        let mut token_end = at;
        let mut ordered = false;
        if let Some(bullet) = bullet {
            if at + 1 < len && matches!(chars[at + 1], ' ' | '\t') {
                delimiter = bullet;
                token_end = at + 1;
            } else {
                token_end = 0;
            }
        } else {
            let mut digits = 0;
            while at + digits < len && chars[at + digits].is_ascii_digit() {
                digits += 1;
            }
            if digits > 0 && at + digits < len && matches!(chars[at + digits], '.' | ')') {
                let after = at + digits + 1;
                if after < len && matches!(chars[after], ' ' | '\t') {
                    number = chars[at..at + digits]
                        .iter()
                        .collect::<String>()
                        .parse()
                        .ok();
                    delimiter = chars[at + digits];
                    token_end = after;
                    ordered = true;
                }
            }
        }

        if (ordered || bullet.is_some()) && token_end > token_start {
            let mut end = token_end;
            while end < len && matches!(chars[end], ' ' | '\t') {
                end += 1;
            }
            let mut task = None;
            let mut task_span = None;
            if end + 2 < len
                && chars[end] == '['
                && matches!(chars[end + 1], ' ' | 'x' | 'X')
                && chars[end + 2] == ']'
                && (end + 3 == len || matches!(chars[end + 3], ' ' | '\t'))
            {
                task = Some(chars[end + 1]);
                task_span = Some(end..end + 3);
                end = (end + 3).min(len);
                while end < len && matches!(chars[end], ' ' | '\t') {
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
        quotes,
        content_start,
        rest_start,
        list,
    }
}

/// Whether `line` opens, closes or sits inside a fenced code block, tracking the fence marker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fence {
    marker: Option<(char, usize)>,
}

impl Fence {
    pub fn is_inside(&self) -> bool {
        self.marker.is_some()
    }
}

/// Classifies one line against the fence state at its start and reports the state after it.
///
/// A fence starts with three or more backticks or tildes indented at most three spaces. It closes
/// with the same character and at least as many of them, and nothing but spaces after.
pub(crate) fn classify_fence(text: &str, state: Fence) -> (bool, Fence) {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() && i < 4 && chars[i] == ' ' {
        i += 1;
    }
    if i > 3 || i >= chars.len() {
        return (false, state);
    }
    let marker = chars[i];
    if !matches!(marker, '`' | '~') {
        return (false, state);
    }
    let mut run = 0;
    while i + run < chars.len() && chars[i + run] == marker {
        run += 1;
    }
    if run < 3 {
        return (false, state);
    }
    let rest = &chars[i + run..];
    match state.marker {
        None => (
            true,
            Fence {
                marker: Some((marker, run)),
            },
        ),
        Some((open, width))
            if open == marker && run >= width && rest.iter().all(|c| c.is_whitespace()) =>
        {
            (true, Fence::default())
        }
        Some(_) => (false, state),
    }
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
        assert_eq!(super::word_range(&accents, 1), 0..4);
        assert_eq!(super::word_range(&accents, 6), 5..7);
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
    fn fences_track_their_marker_and_width() {
        let (is_fence, state) = classify_fence("```rust", Fence::default());
        assert!(is_fence);
        assert!(state.is_inside());
        let (is_fence, state) = classify_fence("~~~", state);
        assert!(!is_fence);
        assert!(state.is_inside());
        let (is_fence, state) = classify_fence("```", state);
        assert!(is_fence);
        assert!(!state.is_inside());
        assert!(!classify_fence("    ```", Fence::default()).0);
    }
}
