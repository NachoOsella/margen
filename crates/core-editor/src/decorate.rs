use std::collections::BTreeSet;
use std::ops::Range;

use crate::Buffer;
use crate::text::{Fence, classify_fence, parse_line_start};

/// What a styled span is. The view maps each to a style; the crate does not know about colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Heading(u8),
    Bold,
    Italic,
    Strike,
    InlineCode,
    Highlight,
    /// `[text](url)`.
    Link,
    /// `#tag` or `#tag/sub`, including the leading `#`.
    Tag,
    /// `[[target]]`, `[[target|alias]]` or `![[embed]]`, without the brackets.
    WikiLink,
    /// The bullet or number of a list item.
    ListMarker,
    /// The `>` markers of a blockquote.
    Quote,
    /// A GFM task checkbox.
    Task {
        checked: bool,
    },
}

/// A range of a line to style. Offsets are characters relative to the start of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledSpan {
    pub range: Range<usize>,
    pub syntax: Syntax,
}

/// What the live preview needs for one line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDecoration {
    pub line: usize,
    pub spans: Vec<StyledSpan>,
    /// Markdown markers to hide, as character ranges relative to the line. Empty on active lines.
    pub conceal: Vec<Range<usize>>,
    /// The line is a fence marker or inside a fenced code block.
    pub in_code: bool,
    /// The line is a ``` or ~~~ fence marker.
    pub is_fence: bool,
}

#[derive(Clone, Copy)]
struct Cached {
    hash: u64,
    active: bool,
    before: Fence,
    after: Fence,
}

/// Builds [`LineDecoration`]s and reuses the ones whose line did not change.
///
/// A line is rescanned when its text, its active state or the fence state above it changes. The
/// scan walks the buffer once per call, but only decodes and scans lines that are dirty, so
/// typing near the end of a long note stays proportional to the tail, not the whole note.
///
/// Only fenced code blocks are treated as code; an indented code block is scanned as text.
///
/// ```
/// use std::collections::BTreeSet;
/// use core_editor::{Buffer, Decorator};
///
/// let buffer = Buffer::new("# Título\n\n**fuerte**\n");
/// let active = BTreeSet::from([2]);
/// let mut decorator = Decorator::new();
/// let lines = decorator.decorate(&buffer, &active);
/// assert_eq!(lines[0].conceal, [0..2]);
/// assert!(lines[2].conceal.is_empty());
/// ```
#[derive(Default)]
pub struct Decorator {
    states: Vec<Option<Cached>>,
    decorations: Vec<LineDecoration>,
}

impl Decorator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decorates every line of `buffer`. Lines whose content, active state and fence context did
    /// not change are returned from the previous call untouched.
    pub fn decorate(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
    ) -> &[LineDecoration] {
        let count = buffer.line_count();
        self.states.resize(count, None);
        self.decorations.resize(count, LineDecoration::default());

        let mut fence = Fence::default();
        for line in 0..count {
            let hash = buffer.line_hash(line);
            let active = active_lines.contains(&line);
            if let Some(cached) = self.states[line]
                && cached.hash == hash
                && cached.active == active
                && cached.before == fence
            {
                fence = cached.after;
                self.decorations[line].line = line;
                continue;
            }
            let text = buffer.line(line);
            let (is_fence, after) = classify_fence(&text, fence);
            self.decorations[line] =
                decorate_line(line, &text, fence.is_inside() || is_fence, is_fence, active);
            self.states[line] = Some(Cached {
                hash,
                active,
                before: fence,
                after,
            });
            fence = after;
        }
        &self.decorations
    }
}

fn decorate_line(
    line: usize,
    text: &str,
    in_code: bool,
    is_fence: bool,
    active: bool,
) -> LineDecoration {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut conceal = Vec::new();

    if is_fence || in_code {
        if is_fence && !active {
            conceal.push(0..chars.len());
        }
        return LineDecoration {
            line,
            spans,
            conceal,
            in_code,
            is_fence,
        };
    }

    let start = parse_line_start(text);
    if start.quote_end > start.quote_start {
        spans.push(StyledSpan {
            range: start.quote_start..start.quote_end,
            syntax: Syntax::Quote,
        });
    }
    if let Some(list) = &start.list {
        spans.push(StyledSpan {
            range: list.start..list.token_end,
            syntax: Syntax::ListMarker,
        });
        if let Some(range) = &list.task_span {
            spans.push(StyledSpan {
                range: range.clone(),
                syntax: Syntax::Task {
                    checked: matches!(list.task, Some('x' | 'X')),
                },
            });
        }
    }

    let mut scan_from = start.rest_start;
    if start.list.is_none()
        && let Some((level, marker, content)) = heading(&chars, start.content_start)
    {
        conceal.push(marker);
        spans.push(StyledSpan {
            range: content..chars.len(),
            syntax: Syntax::Heading(level),
        });
        scan_from = content;
    }

    scan_inline(&chars, scan_from, chars.len(), 0, &mut spans, &mut conceal);

    if active {
        conceal.clear();
    }
    conceal.sort_by_key(|range| range.start);
    LineDecoration {
        line,
        spans,
        conceal,
        in_code: false,
        is_fence: false,
    }
}

/// An ATX heading at `at`: level, marker range and where its text starts.
fn heading(chars: &[char], at: usize) -> Option<(u8, Range<usize>, usize)> {
    let mut hashes = 0;
    while hashes < 7 && at + hashes < chars.len() && chars[at + hashes] == '#' {
        hashes += 1;
    }
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let mut end = at + hashes;
    while end < chars.len() && matches!(chars[end], ' ' | '\t') {
        end += 1;
    }
    if end == at + hashes && end != chars.len() {
        return None;
    }
    Some((hashes as u8, at..end, end))
}

fn scan_inline(
    chars: &[char],
    start: usize,
    end: usize,
    depth: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) {
    if depth > 4 {
        return;
    }
    let mut i = start;
    while i < end {
        i = match chars[i] {
            '\\' => i + 2,
            '`' => scan_code(chars, i, end, spans, conceal).unwrap_or(i + 1),
            '[' => scan_wikilink(chars, i, end, spans, conceal)
                .or_else(|| scan_link(chars, i, end, spans, conceal))
                .unwrap_or(i + 1),
            '!' if i + 1 < end && chars[i + 1] == '[' => {
                scan_wikilink(chars, i, end, spans, conceal).unwrap_or(i + 1)
            }
            '*' | '_' | '~' | '=' => {
                scan_emphasis(chars, i, end, depth, spans, conceal).unwrap_or(i + 1)
            }
            '#' => scan_tag(chars, i, end, spans).unwrap_or(i + 1),
            _ => i + 1,
        };
    }
}

fn scan_code(
    chars: &[char],
    i: usize,
    end: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let mut run = 0;
    while i + run < end && chars[i + run] == '`' {
        run += 1;
    }
    let content_start = i + run;
    let mut j = content_start;
    while j < end {
        if chars[j] != '`' {
            j += 1;
            continue;
        }
        let mut close_run = 0;
        while j + close_run < end && chars[j + close_run] == '`' {
            close_run += 1;
        }
        if close_run == run {
            if j > content_start {
                spans.push(StyledSpan {
                    range: content_start..j,
                    syntax: Syntax::InlineCode,
                });
            }
            conceal.push(i..content_start);
            conceal.push(j..j + close_run);
            return Some(j + close_run);
        }
        j += close_run;
    }
    None
}

fn scan_emphasis(
    chars: &[char],
    i: usize,
    end: usize,
    depth: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let ch = chars[i];
    let mut run = 0;
    while i + run < end && chars[i + run] == ch {
        run += 1;
    }
    let styles: &[Syntax] = match (ch, run) {
        ('*' | '_', 1) => &[Syntax::Italic],
        ('*' | '_', 2) => &[Syntax::Bold],
        ('*' | '_', 3) => &[Syntax::Bold, Syntax::Italic],
        ('~', 2) => &[Syntax::Strike],
        ('=', 2) => &[Syntax::Highlight],
        _ => return None,
    };
    let content_start = i + run;
    if content_start >= end || chars[content_start].is_whitespace() {
        return None;
    }
    if ch == '_' && i > 0 && chars[i - 1].is_alphanumeric() {
        return None;
    }

    let mut j = content_start;
    while j < end {
        match chars[j] {
            '\\' => {
                j += 2;
                continue;
            }
            c if c == ch => {}
            _ => {
                j += 1;
                continue;
            }
        }
        let mut close_run = 0;
        while j + close_run < end && chars[j + close_run] == ch {
            close_run += 1;
        }
        let closes = close_run == run
            && j > content_start
            && !chars[j - 1].is_whitespace()
            && !(ch == '_' && j + run < end && chars[j + run].is_alphanumeric());
        if closes {
            for syntax in styles {
                spans.push(StyledSpan {
                    range: content_start..j,
                    syntax: *syntax,
                });
            }
            conceal.push(i..content_start);
            conceal.push(j..j + run);
            scan_inline(chars, content_start, j, depth + 1, spans, conceal);
            return Some(j + run);
        }
        j += close_run;
    }
    None
}

fn scan_wikilink(
    chars: &[char],
    i: usize,
    end: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let embed = chars[i] == '!';
    let open = if embed { 3 } else { 2 };
    if i + open > end {
        return None;
    }
    let opens = if embed {
        chars.get(i + 1) == Some(&'[') && chars.get(i + 2) == Some(&'[')
    } else {
        chars.get(i) == Some(&'[') && chars.get(i + 1) == Some(&'[')
    };
    if !opens {
        return None;
    }
    let mut j = i + open;
    while j + 1 < end {
        if chars[j] == '\n' {
            return None;
        }
        if chars[j] == ']' && chars[j + 1] == ']' {
            break;
        }
        j += 1;
    }
    if j + 1 >= end || chars[j] != ']' || chars[j + 1] != ']' {
        return None;
    }
    let inner = &chars[i + open..j];
    let alias = inner.iter().position(|c| *c == '|');
    let (display_start, display_end) = match alias {
        Some(pipe) => (i + open + pipe + 1, j),
        None => (i + open, j),
    };
    if display_end > display_start {
        spans.push(StyledSpan {
            range: display_start..display_end,
            syntax: Syntax::WikiLink,
        });
    }
    conceal.push(i..i + open);
    if alias.is_some() {
        conceal.push(i + open..display_start);
    }
    conceal.push(j..j + 2);
    Some(j + 2)
}

fn scan_link(
    chars: &[char],
    i: usize,
    end: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    if chars[i] != '[' {
        return None;
    }
    let text_start = i + 1;
    let mut close = text_start;
    while close < end && chars[close] != ']' {
        if chars[close] == '\\' {
            close += 1;
        }
        close += 1;
    }
    if close + 1 >= end || chars[close] != ']' || chars[close + 1] != '(' {
        return None;
    }
    let mut url = close + 2;
    let mut depth = 0;
    while url < end {
        match chars[url] {
            '\\' => url += 1,
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        url += 1;
    }
    if url >= end || chars[url] != ')' {
        return None;
    }
    if close > text_start {
        spans.push(StyledSpan {
            range: text_start..close,
            syntax: Syntax::Link,
        });
    }
    conceal.push(close..url + 1);
    Some(url + 1)
}

fn scan_tag(chars: &[char], i: usize, end: usize, spans: &mut Vec<StyledSpan>) -> Option<usize> {
    if i > 0 {
        let previous = chars[i - 1];
        let opens = previous.is_whitespace() || "([{>\"'*_~=|".contains(previous);
        if !opens {
            return None;
        }
    }
    let mut j = i + 1;
    while j < end && (chars[j].is_alphanumeric() || matches!(chars[j], '_' | '-' | '/')) {
        j += 1;
    }
    if j == i + 1 || chars[i + 1..j].iter().all(char::is_ascii_digit) {
        return None;
    }
    spans.push(StyledSpan {
        range: i..j,
        syntax: Syntax::Tag,
    });
    Some(j)
}
