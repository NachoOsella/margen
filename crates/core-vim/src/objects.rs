use std::ops::Range;

use crate::motion::{
    WordClass, advance_lines, blank_line, char_at, delimiters, line_end, line_start, next,
    next_line, prev, word_class,
};

pub(crate) fn object(
    text: &str,
    at: usize,
    key: char,
    around: bool,
    count: usize,
) -> Option<(Range<usize>, bool)> {
    let (range, linewise) = match key {
        'w' | 'W' => (word(text, at, around, count, key == 'W')?, false),
        '"' | '\'' | '`' => (quoted(text, at, key, around)?, false),
        '(' | ')' | '[' | ']' | '{' | '}' => (paired(text, at, key, around, count)?, false),
        'p' => (paragraph(text, at, around, count), true),
        _ => return None,
    };
    Some((range, linewise))
}

fn word(text: &str, at: usize, around: bool, count: usize, big: bool) -> Option<Range<usize>> {
    let line = line_start(text, at);
    let end = line_end(text, line);
    if at >= end {
        return None;
    }
    let class = |pos| char_at(text, pos).map(|c| word_class(c, big));
    let kind = class(at);
    let mut start = at;
    while start > line && class(prev(text, start)) == kind {
        start = prev(text, start);
    }
    let mut stop = at;
    for index in 0..count {
        if index > 0 {
            while stop < end && class(stop) == Some(WordClass::Space) {
                stop = next(text, stop);
            }
        }
        let kind = class(stop);
        while stop < end && class(stop) == kind {
            stop = next(text, stop);
        }
        if stop == end {
            break;
        }
    }
    if around {
        if kind == Some(WordClass::Space) {
            let following = class(stop);
            while stop < end && class(stop) == following {
                stop = next(text, stop);
            }
        } else {
            let before_spaces = stop;
            while stop < end && class(stop) == Some(WordClass::Space) {
                stop = next(text, stop);
            }
            if stop == before_spaces {
                while start > line && class(prev(text, start)) == Some(WordClass::Space) {
                    start = prev(text, start);
                }
            }
        }
    }
    Some(start..stop)
}

fn quoted(text: &str, at: usize, target: char, around: bool) -> Option<Range<usize>> {
    let start = line_start(text, at);
    let line = &text[start..line_end(text, start)];
    let mut escaped = false;
    let mut open = None;
    for (offset, c) in line.char_indices() {
        let pos = start + offset;
        if !escaped && c == target {
            if let Some(begin) = open.take() {
                if pos >= at {
                    return Some(if around {
                        begin..next(text, pos)
                    } else {
                        next(text, begin)..pos
                    });
                }
            } else {
                open = Some(pos);
            }
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

fn paired(text: &str, at: usize, key: char, around: bool, count: usize) -> Option<Range<usize>> {
    let (open, close) = delimiters(key)?;
    let mut depth = 0;
    let mut remaining = count;
    let mut start = None;
    for (pos, c) in text[..next(text, at)].char_indices().rev() {
        if c == close && pos != at {
            depth += 1;
        }
        if c == open {
            if depth == 0 {
                remaining -= 1;
                if remaining == 0 {
                    start = Some(pos);
                    break;
                }
            } else {
                depth -= 1;
            }
        }
    }
    let start = start?;
    for (offset, c) in text[start..].char_indices() {
        if c == open {
            depth += 1;
        }
        if c == close {
            depth -= 1;
            if depth == 0 {
                let end = start + offset;
                return Some(if around {
                    start..next(text, end)
                } else {
                    next(text, start)..end
                });
            }
        }
    }
    None
}

fn paragraph(text: &str, at: usize, around: bool, count: usize) -> Range<usize> {
    let mut start = line_start(text, at);
    let blank = blank_line(text, start);
    while start > 0 {
        let before = advance_lines(text, start, 1, false);
        if blank_line(text, before) != blank {
            break;
        }
        start = before;
    }
    let mut end = next_line(text, start).unwrap_or(text.len());
    while end < text.len() && blank_line(text, end) == blank {
        end = next_line(text, end).unwrap_or(text.len());
    }
    for _ in 1..count {
        while end < text.len() && blank_line(text, end) {
            end = next_line(text, end).unwrap_or(text.len());
        }
        while end < text.len() && !blank_line(text, end) {
            end = next_line(text, end).unwrap_or(text.len());
        }
        if end == text.len() {
            break;
        }
    }
    if around {
        let old_end = end;
        while end < text.len() && blank_line(text, end) {
            end = next_line(text, end).unwrap_or(text.len());
        }
        if end == old_end && !blank {
            while start > 0 {
                let before = advance_lines(text, start, 1, false);
                if !blank_line(text, before) {
                    break;
                }
                start = before;
            }
        } else if blank {
            while end < text.len() && !blank_line(text, end) {
                end = next_line(text, end).unwrap_or(text.len());
            }
        }
    }
    start..end
}
