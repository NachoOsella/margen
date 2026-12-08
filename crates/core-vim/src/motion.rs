use std::ops::Range;

use core_editor::is_word_char;

use crate::key::{VimKey, VimKeyEvent, VimMods};

pub(crate) fn boundary(text: &str, at: usize) -> usize {
    text.floor_char_boundary(at.min(text.len()))
}

pub(crate) fn prev(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

pub(crate) fn next(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(0, char::len_utf8)
}

pub(crate) fn char_at(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

pub(crate) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |pos| pos + 1)
}

pub(crate) fn next_line(text: &str, at: usize) -> Option<usize> {
    text[at..].find('\n').map(|pos| at + pos + 1)
}

pub(crate) fn line_end(text: &str, at: usize) -> usize {
    next_line(text, at).map_or(text.len(), |after| {
        let newline = after - 1;
        newline - usize::from(newline > 0 && text.as_bytes()[newline - 1] == b'\r')
    })
}

pub(crate) fn line_break(text: &str) -> &str {
    if text
        .find('\n')
        .is_some_and(|at| at > 0 && text.as_bytes()[at - 1] == b'\r')
    {
        "\r\n"
    } else {
        "\n"
    }
}

pub(crate) fn normal_cursor(text: &str, at: usize) -> usize {
    let at = boundary(text, at);
    let start = line_start(text, at);
    let end = line_end(text, start);
    if at >= end && end > start {
        prev(text, end)
    } else {
        at.min(end)
    }
}

pub(crate) fn inclusive_end(text: &str, at: usize) -> usize {
    let end = line_end(text, line_start(text, at));
    if at == end {
        next_line(text, at).unwrap_or(end)
    } else {
        next(text, at)
    }
}

pub(crate) fn first_nonblank(text: &str, at: usize) -> usize {
    let start = line_start(text, at);
    let end = line_end(text, start);
    text[start..end]
        .char_indices()
        .find(|&(_, c)| !c.is_whitespace())
        .map_or(end, |(i, _)| start + i)
}

pub(crate) fn line_span(text: &str, a: usize, b: usize) -> Range<usize> {
    line_start(text, a.min(b))..next_line(text, b.max(a)).unwrap_or(text.len())
}

pub(crate) fn advance_lines(text: &str, at: usize, amount: usize, down: bool) -> usize {
    let mut start = line_start(text, at);
    for _ in 0..amount {
        let target = if down {
            next_line(text, start)
        } else if start > 0 {
            Some(line_start(text, start - 1))
        } else {
            None
        };
        let Some(target) = target else { break };
        start = target;
    }
    start
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WordClass {
    Space,
    Word,
    Punctuation,
}

pub(crate) fn word_class(c: char, big: bool) -> WordClass {
    if c.is_whitespace() {
        WordClass::Space
    } else if big || is_word_char(c) {
        WordClass::Word
    } else {
        WordClass::Punctuation
    }
}

fn at_word(text: &str, pos: usize, big: bool) -> Option<WordClass> {
    char_at(text, pos).map(|c| word_class(c, big))
}

pub(crate) fn word_forward(text: &str, mut pos: usize, big: bool) -> usize {
    if matches!(char_at(text, pos), Some('\n' | '\r'))
        && line_start(text, pos) == pos
        && line_end(text, pos) == pos
    {
        pos = next_line(text, pos).unwrap_or(pos);
    } else if let Some(class) = at_word(text, pos, big)
        && class != WordClass::Space
    {
        while at_word(text, pos, big) == Some(class) {
            pos = next(text, pos);
        }
    }
    while at_word(text, pos, big) == Some(WordClass::Space) {
        if matches!(char_at(text, pos), Some('\n' | '\r'))
            && line_start(text, pos) == pos
            && line_end(text, pos) == pos
        {
            return pos;
        }
        pos = next(text, pos);
    }
    pos
}

fn word_backward(text: &str, mut pos: usize, big: bool) -> usize {
    pos = prev(text, pos);
    while pos > 0 && at_word(text, pos, big) == Some(WordClass::Space) {
        if char_at(text, pos) == Some('\n') && line_start(text, pos) == pos {
            return pos;
        }
        pos = prev(text, pos);
    }
    let class = at_word(text, pos, big);
    while pos > 0 && at_word(text, prev(text, pos), big) == class {
        pos = prev(text, pos);
    }
    pos
}

pub(crate) fn word_end(text: &str, mut pos: usize, big: bool, advance: bool) -> usize {
    if advance {
        pos = next(text, pos);
    }
    while at_word(text, pos, big) == Some(WordClass::Space) {
        pos = next(text, pos);
    }
    let class = at_word(text, pos, big);
    while pos < text.len() && at_word(text, next(text, pos), big) == class {
        pos = next(text, pos);
    }
    pos
}

/// `ge`: the end of the word before `pos`, skipping whitespace and line breaks.
fn word_end_backward(text: &str, pos: usize, big: bool) -> usize {
    let mut pos = pos;
    if let Some(class) = at_word(text, pos, big)
        && class != WordClass::Space
    {
        while pos > 0 && at_word(text, prev(text, pos), big) == Some(class) {
            pos = prev(text, pos);
        }
        if pos == 0 {
            return 0;
        }
        pos = prev(text, pos);
    }
    while pos > 0 && at_word(text, pos, big) == Some(WordClass::Space) {
        pos = prev(text, pos);
    }
    pos
}

/// The start of the file's last line. A final line break ends the last line rather than
/// starting an empty one, as Vim counts lines.
fn last_line_start(text: &str) -> usize {
    let end = if text.ends_with('\n') {
        text.len() - 1
    } else {
        text.len()
    };
    line_start(text, end)
}

pub(crate) fn blank_line(text: &str, start: usize) -> bool {
    text[start..line_end(text, start)].trim().is_empty()
}

fn paragraph(text: &str, at: usize, down: bool, count: usize) -> usize {
    let mut start = line_start(text, at);
    for _ in 0..count {
        let mut seen_text = !blank_line(text, start);
        loop {
            let target = advance_lines(text, start, 1, down);
            if target == start {
                return if down { text.len() } else { 0 };
            }
            start = target;
            if blank_line(text, start) {
                if seen_text {
                    break;
                }
            } else {
                seen_text = true;
            }
        }
    }
    start
}

pub(crate) fn delimiters(c: char) -> Option<(char, char)> {
    match c {
        '(' | ')' => Some(('(', ')')),
        '[' | ']' => Some(('[', ']')),
        '{' | '}' => Some(('{', '}')),
        _ => None,
    }
}

fn matching_delimiter(text: &str, at: usize) -> Option<usize> {
    let end = line_end(text, line_start(text, at));
    let (offset, c) = text
        .get(at..end)?
        .char_indices()
        .find(|&(_, c)| delimiters(c).is_some())?;
    let pos = at + offset;
    let (open, close) = delimiters(c)?;
    let (mut depth, target) = (0, if c == open { close } else { open });
    let after = text[pos..].char_indices().map(|(i, c)| (pos + i, c));
    let before = text[..next(text, pos)].char_indices().rev();
    fn find(
        iter: impl Iterator<Item = (usize, char)>,
        c: char,
        target: char,
        depth: &mut usize,
    ) -> Option<usize> {
        for (i, char) in iter {
            if char == c {
                *depth += 1;
            }
            if char == target {
                *depth -= 1;
                if *depth == 0 {
                    return Some(i);
                }
            }
        }
        None
    }
    if c == open {
        find(after, c, target, &mut depth)
    } else {
        find(before, c, target, &mut depth)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Find {
    pub key: char,
    pub target: char,
}

impl Find {
    pub fn run(
        self,
        text: &str,
        at: usize,
        count: usize,
        reverse: bool,
        repeat: bool,
    ) -> Option<Motion> {
        let forward = self.key.is_ascii_lowercase() != reverse;
        let till = self.key.eq_ignore_ascii_case(&'t');
        let mut skip = count - 1;
        let to = if forward {
            let from = next(text, at);
            let end = line_end(text, line_start(text, at));
            if till && repeat && char_at(text, from) == Some(self.target) {
                skip += 1;
            }
            let offset = text.get(from..end)?.match_indices(self.target).nth(skip)?.0;
            if till {
                prev(text, from + offset)
            } else {
                from + offset
            }
        } else {
            let from = line_start(text, at);
            if till && repeat && at > from && char_at(text, prev(text, at)) == Some(self.target) {
                skip += 1;
            }
            let offset = text[from..at].rmatch_indices(self.target).nth(skip)?.0;
            if till {
                next(text, from + offset)
            } else {
                from + offset
            }
        };
        Some(Motion {
            to,
            kind: if forward {
                Kind::Inclusive
            } else {
                Kind::Exclusive
            },
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

pub(crate) struct Motion {
    pub to: usize,
    pub kind: Kind,
}

impl Motion {
    pub fn range(self, text: &str, at: usize) -> Range<usize> {
        match self.kind {
            Kind::Linewise => line_span(text, at, self.to),
            Kind::Inclusive => at.min(self.to)..inclusive_end(text, at.max(self.to)),
            Kind::Exclusive => at.min(self.to)..at.max(self.to),
        }
    }
}

pub(crate) fn vertical(key: VimKeyEvent) -> bool {
    matches!(motion_char(key), Some('j' | 'k'))
}

fn motion_char(event: VimKeyEvent) -> Option<char> {
    if event.mods != VimMods::default() {
        return None;
    }
    match event.key {
        VimKey::Left => Some('h'),
        VimKey::Right => Some('l'),
        VimKey::Up => Some('k'),
        VimKey::Down => Some('j'),
        VimKey::Home => Some('0'),
        VimKey::End => Some('$'),
        VimKey::Char(c) => Some(c),
        _ => None,
    }
}

pub(crate) fn motion(
    text: &str,
    at: usize,
    keys: &[VimKeyEvent],
    count: usize,
    has_count: bool,
    desired_col: &mut Option<usize>,
    find: Option<Find>,
) -> Option<Motion> {
    let start = line_start(text, at);
    let end = line_end(text, start);
    let mut kind = Kind::Exclusive;
    let to = match keys {
        [first, second] if first.plain_char() == Some('g') => match second.plain_char()? {
            'g' => {
                kind = Kind::Linewise;
                first_nonblank(text, advance_lines(text, 0, count - 1, true))
            }
            key @ ('e' | 'E') => {
                kind = Kind::Inclusive;
                let mut pos = at;
                for _ in 0..count {
                    let target = word_end_backward(text, pos, key == 'E');
                    if target == pos {
                        break;
                    }
                    pos = target;
                }
                pos
            }
            '_' => {
                kind = Kind::Inclusive;
                let target = advance_lines(text, start, count - 1, true);
                let limit = line_end(text, target);
                text[target..limit]
                    .char_indices()
                    .rev()
                    .find(|&(_, c)| !c.is_whitespace())
                    .map_or(target, |(i, _)| target + i)
            }
            _ => return None,
        },
        [event] => match motion_char(*event)? {
            key @ ('h' | 'l') => {
                let mut pos = at;
                for _ in 0..count {
                    if key == 'h' && pos > start {
                        pos = prev(text, pos);
                    } else if key == 'l' && pos < end {
                        pos = next(text, pos);
                    } else {
                        break;
                    }
                }
                pos
            }
            key @ ('j' | 'k') => {
                kind = Kind::Linewise;
                let col = *desired_col.get_or_insert_with(|| text[start..at].chars().count());
                let target = advance_lines(text, start, count, key == 'j');
                if start == target {
                    return None;
                }
                let limit = line_end(text, target);
                text[target..limit]
                    .char_indices()
                    .nth(col)
                    .map_or(limit, |(i, _)| target + i)
            }
            '0' => start,
            '^' => first_nonblank(text, at),
            '$' => {
                let target = advance_lines(text, start, count - 1, true);
                let limit = line_end(text, target);
                if limit > target {
                    kind = Kind::Inclusive;
                    prev(text, limit)
                } else {
                    limit
                }
            }
            key @ ('w' | 'W' | 'b' | 'B' | 'e' | 'E') => {
                let mut pos = at;
                for _ in 0..count {
                    let target = match key.to_ascii_lowercase() {
                        'w' => word_forward(text, pos, key == 'W'),
                        'b' => word_backward(text, pos, key == 'B'),
                        _ => {
                            kind = Kind::Inclusive;
                            word_end(text, pos, key == 'E', true)
                        }
                    };
                    if pos == target {
                        break;
                    }
                    pos = target;
                }
                pos
            }
            'G' => {
                kind = Kind::Linewise;
                let target = if has_count {
                    advance_lines(text, 0, count - 1, true)
                } else {
                    last_line_start(text)
                };
                first_nonblank(text, target)
            }
            key @ ('{' | '}') => paragraph(text, at, key == '}', count),
            '%' if has_count && count <= 100 => {
                kind = Kind::Linewise;
                let lines = text.bytes().filter(|&b| b == b'\n').count() + 1;
                let target = lines.saturating_mul(count).div_ceil(100) - 1;
                first_nonblank(text, advance_lines(text, 0, target, true))
            }
            '%' if !has_count => {
                kind = Kind::Inclusive;
                matching_delimiter(text, at)?
            }
            key @ (';' | ',') => return find?.run(text, at, count, key == ',', true),
            _ => return None,
        },
        _ => return None,
    };
    Some(Motion { to, kind })
}
