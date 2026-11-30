use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::Buffer;
use crate::change::EditSpan;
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
    /// `[text](url)` or `![alt](src)`.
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

/// A range of a line to style. Offsets are UTF-8 bytes relative to the start of the line.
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
    /// Markdown markers to hide, as byte ranges relative to the line. Empty on active lines.
    pub conceal: Vec<Range<usize>>,
    /// The line is a fence marker or inside a fenced code block.
    pub in_code: bool,
    /// The line is a ``` or ~~~ fence marker.
    pub is_fence: bool,
    /// The line belongs to the leading YAML frontmatter block, which is not scanned as prose.
    pub in_frontmatter: bool,
}

/// The item body of an ordered list line, used to relabel markers without rescanning the body.
#[derive(Clone, Copy)]
struct BodyInfo {
    hash: u64,
    rest_start: usize,
    quotes: usize,
    task: Option<char>,
}

#[derive(Clone, Copy)]
struct Cached {
    hash: u64,
    active: bool,
    before: Fence,
    after: Fence,
    frontmatter: bool,
    body: Option<BodyInfo>,
}

fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

fn hash_body_text(text: &str, from: usize) -> u64 {
    fnv(text.as_bytes().get(from..).unwrap_or_default(), FNV_OFFSET)
}

/// The ordered-item part of a line prefix, parsed without allocating.
struct OrderedItem {
    quotes: usize,
    marker_start: usize,
    token_end: usize,
    rest_start: usize,
    task: Option<char>,
    task_span: Option<Range<usize>>,
}

fn ordered_item(text: &str) -> Option<OrderedItem> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut at = 0;
    while at < len && matches!(bytes[at], b' ' | b'\t') {
        at += 1;
    }
    let mut quotes = 0;
    let mut quote_end = at;
    loop {
        let mut probe = quote_end;
        while probe < len && matches!(bytes[probe], b' ' | b'\t') {
            probe += 1;
        }
        if probe < len && bytes[probe] == b'>' {
            quotes += 1;
            quote_end = probe + 1;
            if quote_end < len && matches!(bytes[quote_end], b' ' | b'\t') {
                quote_end += 1;
            }
        } else {
            break;
        }
    }
    let mut at = quote_end;
    while at < len && matches!(bytes[at], b' ' | b'\t') {
        at += 1;
    }
    let marker_start = at;
    let mut digits = 0;
    while at + digits < len && bytes[at + digits].is_ascii_digit() {
        digits += 1;
    }
    if !(1..=9).contains(&digits)
        || at + digits >= len
        || !matches!(bytes[at + digits], b'.' | b')')
    {
        return None;
    }
    let token_end = at + digits + 1;
    if token_end >= len || !matches!(bytes[token_end], b' ' | b'\t') {
        return None;
    }
    let mut rest = token_end;
    while rest < len && matches!(bytes[rest], b' ' | b'\t') {
        rest += 1;
    }
    let mut task = None;
    let mut task_span = None;
    if rest + 2 < len
        && bytes[rest] == b'['
        && matches!(bytes[rest + 1], b' ' | b'x' | b'X')
        && bytes[rest + 2] == b']'
        && (rest + 3 == len || matches!(bytes[rest + 3], b' ' | b'\t'))
    {
        task = Some(char::from(bytes[rest + 1]));
        task_span = Some(rest..rest + 3);
        rest = (rest + 3).min(len);
        while rest < len && matches!(bytes[rest], b' ' | b'\t') {
            rest += 1;
        }
    }
    Some(OrderedItem {
        quotes,
        marker_start,
        token_end,
        rest_start: rest,
        task,
        task_span,
    })
}

/// A fast hasher for the body index; the default hasher is overkill for short keys.
#[derive(Default)]
struct FnvHasher(u64);

impl std::hash::Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        if self.0 == 0 { FNV_OFFSET } else { self.0 }
    }

    fn write(&mut self, bytes: &[u8]) {
        let hash = if self.0 == 0 { FNV_OFFSET } else { self.0 };
        self.0 = fnv(bytes, hash);
    }
}

type BodyMap = std::collections::HashMap<
    (u64, usize, Option<char>),
    usize,
    std::hash::BuildHasherDefault<FnvHasher>,
>;

struct LineInfo {
    item: Option<OrderedItem>,
    full_hash: u64,
    body_hash: Option<u64>,
}

/// Parses a line and hashes it without allocating when its first rope chunk covers it.
fn line_info(buffer: &Buffer, line: usize) -> LineInfo {
    let slice = buffer.line_slice(line);
    if let Some(chunk) = slice.chunks().next()
        && chunk.len() >= slice.len_bytes()
    {
        let content_len = buffer.line_end(line) - buffer.line_start(line);
        let content = &chunk[..content_len];
        let item = ordered_item(content);
        let body_hash = item
            .as_ref()
            .map(|item| hash_body_text(content, item.rest_start));
        return LineInfo {
            item,
            full_hash: fnv(&chunk.as_bytes()[..slice.len_bytes()], FNV_OFFSET),
            body_hash,
        };
    }
    let text = buffer.line(line);
    let item = ordered_item(&text);
    let body_hash = item
        .as_ref()
        .map(|item| hash_body_text(&text, item.rest_start));
    LineInfo {
        item,
        full_hash: buffer.line_hash(line),
        body_hash,
    }
}

/// Relabels a cached ordered-item decoration for a new marker width.
fn relabel(decoration: &mut LineDecoration, source: BodyInfo, item: &OrderedItem, line: usize) {
    let delta = item.rest_start as isize - source.rest_start as isize;
    for span in &mut decoration.spans {
        match span.syntax {
            Syntax::ListMarker => span.range = item.marker_start..item.token_end,
            Syntax::Task { .. } => {
                if let Some(range) = &item.task_span {
                    span.range = range.clone();
                }
            }
            _ if span.range.start >= source.rest_start => {
                span.range.start = (span.range.start as isize + delta).max(0) as usize;
                span.range.end = (span.range.end as isize + delta).max(0) as usize;
            }
            _ => {}
        }
    }
    for range in &mut decoration.conceal {
        if range.start >= source.rest_start {
            range.start = (range.start as isize + delta).max(0) as usize;
            range.end = (range.end as isize + delta).max(0) as usize;
        }
    }
    decoration.line = line;
}

/// Builds [`LineDecoration`]s and reuses the ones whose line did not change.
///
/// [`Decorator::decorate`] validates every line by hashing it; use it for the first render or a
/// reload. [`Decorator::decorate_after_edit`] takes the [`EditSpan`] from [`crate::Editor`], shifts
/// the cached tail and only rescans the lines the edit touched, so no per-keystroke pass hashes
/// the whole note.
///
/// A line is rescanned when its text, its active state, the fence state above it or its
/// frontmatter membership changes. Only fenced code blocks are treated as code; an indented code
/// block is scanned as text.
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
    frontmatter: Option<Range<usize>>,
}

impl Decorator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Decorates every line, reusing lines whose text and context did not change.
    pub fn decorate(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
    ) -> &[LineDecoration] {
        self.update(buffer, active_lines, None)
    }

    /// Decorates after an edit described by `edit`, without hashing the untouched lines.
    ///
    /// The edit must come from the same buffer. If the cache does not match the edit's line delta,
    /// the decorator falls back to a full pass, so a stale or inaccurate span is safe.
    pub fn decorate_after_edit(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
        edit: EditSpan,
    ) -> &[LineDecoration] {
        self.update(buffer, active_lines, Some(edit))
    }

    /// Relabels a marker-only ordered-list edit without parsing the item bodies.
    ///
    /// `markers` comes from [`crate::Editor::take_marker_edit`] together with the same edit. When
    /// the hint does not match the buffer, this falls back to [`Self::decorate_after_edit`].
    pub fn decorate_after_marker_edit(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
        edit: EditSpan,
        markers: &crate::change::MarkerEdit,
    ) -> &[LineDecoration] {
        let count = buffer.line_count();
        let valid = self.states.len() as isize == count as isize - edit.line_delta
            && markers.inserted.len() as isize == edit.line_delta
            && markers.inserted.windows(2).all(|pair| pair[0] < pair[1])
            && markers
                .inserted
                .iter()
                .chain(markers.changed.iter())
                .all(|&line| {
                    line >= markers.first_line && line <= markers.last_line && line < count
                })
            && markers.widened.iter().all(|&(line, _)| line < count);
        if !valid {
            return self.decorate_after_edit(buffer, active_lines, edit);
        }

        let inserted: BTreeSet<usize> = markers.inserted.iter().copied().collect();
        let mut old_states = std::mem::take(&mut self.states);
        let mut old_decorations = std::mem::take(&mut self.decorations);
        self.states = vec![None; count];
        self.decorations = vec![LineDecoration::default(); count];
        let mut old = 0;
        for new in 0..count {
            if inserted.contains(&new) {
                continue;
            }
            if old < old_states.len() {
                self.states[new] = old_states[old].take();
                self.decorations[new] = std::mem::take(&mut old_decorations[old]);
                self.decorations[new].line = new;
            }
            old += 1;
        }

        let changed: BTreeSet<usize> = markers.changed.iter().copied().collect();
        let first = markers.first_line.min(count.saturating_sub(1));
        let last = markers.last_line.min(count.saturating_sub(1));
        let mut redone = inserted.clone();
        redone.extend(changed.iter().copied());
        let mut fence = if first == 0 {
            Fence::default()
        } else {
            self.states
                .get(first - 1)
                .and_then(|cached| *cached)
                .map_or(Fence::default(), |cached| cached.after)
        };
        for line in redone {
            let active = active_lines.contains(&line);
            let text = buffer.line(line);
            let (fence_line, after) = classify_fence(&text, fence);
            let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
            self.decorations[line] = decoration;
            self.states[line] = Some(Cached {
                hash: buffer.line_hash(line),
                active,
                before: fence,
                after,
                frontmatter: false,
                body,
            });
            fence = after;
        }
        for &(line, token_end) in &markers.widened {
            if line < first || line > last {
                continue;
            }
            let active = active_lines.contains(&line);
            let Some(mut cached) = self.states[line] else {
                continue;
            };
            if cached.active != active {
                continue;
            }
            if let Some(mut body) = cached.body {
                adjust_marker_width(&mut self.decorations[line], &mut body, token_end);
                cached.body = Some(body);
                cached.hash = u64::MAX;
                self.states[line] = Some(cached);
            }
        }

        // Cursor movement outside the relabelled range still has to update concealment.
        for line in 0..count {
            if line >= first && line <= last {
                continue;
            }
            let active = active_lines.contains(&line);
            let Some(mut cached) = self.states[line] else {
                continue;
            };
            self.decorations[line].line = line;
            if cached.active == active {
                continue;
            }
            if cached.frontmatter {
                self.decorations[line] = LineDecoration {
                    line,
                    in_frontmatter: true,
                    ..LineDecoration::default()
                };
                cached.body = None;
            } else {
                let text = buffer.line(line);
                let (fence_line, _) = classify_fence(&text, cached.before);
                let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
                self.decorations[line] = decoration;
                cached.body = body;
            }
            cached.active = active;
            self.states[line] = Some(cached);
        }
        &self.decorations
    }

    /// Re-decorates only the lines whose cursor moved, reusing every other line as is.
    ///
    /// Use after a caret or selection change that did not edit the text, so moving the caret does
    /// not hash or scan the note. Falls back to a full pass if the buffer no longer matches the
    /// cache.
    pub fn decorate_active(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
    ) -> &[LineDecoration] {
        let frontmatter = frontmatter_range(buffer);
        if self.states.len() != buffer.line_count()
            || self.states.iter().any(Option::is_none)
            || self.decorations.len() != buffer.line_count()
            || self.frontmatter != frontmatter
        {
            self.full_pass(buffer, active_lines, frontmatter.clone());
            self.frontmatter = frontmatter;
            return &self.decorations;
        }
        for line in 0..buffer.line_count() {
            let active = active_lines.contains(&line);
            let Some(mut cached) = self.states[line] else {
                continue;
            };
            self.decorations[line].line = line;
            if cached.active == active {
                continue;
            }
            if cached.frontmatter {
                self.decorations[line] = LineDecoration {
                    line,
                    in_frontmatter: true,
                    ..LineDecoration::default()
                };
            } else {
                let text = buffer.line(line);
                let (fence_line, _) = classify_fence(&text, cached.before);
                let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
                self.decorations[line] = decoration;
                cached.body = body;
            }
            cached.active = active;
            self.states[line] = Some(cached);
        }
        &self.decorations
    }

    fn update(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
        edit: Option<EditSpan>,
    ) -> &[LineDecoration] {
        let count = buffer.line_count();
        let frontmatter = frontmatter_range(buffer);
        let edit = edit.filter(|edit| {
            !self.states.is_empty()
                && !self.decorations.is_empty()
                && edit.first_line <= edit.last_line
                && edit.last_line < count
                && self.states.len() as isize == count as isize - edit.line_delta
        });

        let Some(edit) = edit else {
            self.full_pass(buffer, active_lines, frontmatter.clone());
            self.frontmatter = frontmatter;
            return &self.decorations;
        };

        let mut first = edit.first_line;
        let mut last = edit.last_line;
        if self.frontmatter != frontmatter {
            for range in [self.frontmatter.as_ref(), frontmatter.as_ref()]
                .into_iter()
                .flatten()
            {
                first = first.min(range.start);
                last = last.max(range.end.saturating_sub(1).min(count - 1));
            }
        }
        last = last.min(count - 1);
        first = first.min(last);

        self.shift_tail(count, last + 1, edit.line_delta);
        self.frontmatter = frontmatter;

        let mut fence = if first == 0 {
            Fence::default()
        } else {
            match self.states.get(first - 1).and_then(|cached| *cached) {
                Some(cached) => cached.after,
                None => {
                    self.full_pass(buffer, active_lines, self.frontmatter.clone());
                    return &self.decorations;
                }
            }
        };

        for line in 0..first {
            let active = active_lines.contains(&line);
            let Some(mut cached) = self.states[line] else {
                self.full_pass(buffer, active_lines, self.frontmatter.clone());
                return &self.decorations;
            };
            self.decorations[line].line = line;
            if cached.active == active {
                continue;
            }
            if cached.frontmatter {
                self.decorations[line] = LineDecoration {
                    line,
                    in_frontmatter: true,
                    ..LineDecoration::default()
                };
            } else {
                let text = buffer.line(line);
                let (fence_line, _) = classify_fence(&text, cached.before);
                let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
                self.decorations[line] = decoration;
                cached.body = body;
            }
            cached.active = active;
            self.states[line] = Some(cached);
        }

        // Bodies of ordered list items in the dirty region, for marker-only relabelling.
        let mut by_body: BodyMap = BodyMap::default();
        for index in first..=last {
            if let Some(cached) = self.states[index]
                && let Some(body) = cached.body
            {
                by_body
                    .entry((body.hash, body.quotes, body.task))
                    .or_insert(index);
            }
        }

        for line in first..count {
            let active = active_lines.contains(&line);
            let in_frontmatter = self
                .frontmatter
                .as_ref()
                .is_some_and(|range| range.contains(&line));
            if in_frontmatter {
                self.decorations[line] = LineDecoration {
                    line,
                    in_frontmatter: true,
                    ..LineDecoration::default()
                };
                self.states[line] = Some(Cached {
                    hash: buffer.line_hash(line),
                    active,
                    before: fence,
                    after: fence,
                    frontmatter: true,
                    body: None,
                });
                continue;
            }
            if line > last
                && let Some(cached) = self.states[line]
                && cached.active == active
                && cached.before == fence
                && !cached.frontmatter
            {
                fence = cached.after;
                self.decorations[line].line = line;
                continue;
            }
            if line <= last && !fence.is_inside() {
                let info = line_info(buffer, line);
                if let Some(body_hash) = info.body_hash
                    && let Some(item) = info.item.as_ref()
                {
                    let key = (body_hash, item.quotes, item.task);
                    if let Some(&source) = by_body.get(&key)
                        && let Some(source_cached) = self.states[source]
                        && source_cached.active == active
                        && source_cached.before == fence
                        && !source_cached.frontmatter
                        && let Some(source_body) = source_cached.body
                    {
                        let mut decoration = self.decorations[source].clone();
                        relabel(&mut decoration, source_body, item, line);
                        self.decorations[line] = decoration;
                        self.states[line] = Some(Cached {
                            hash: info.full_hash,
                            active,
                            before: fence,
                            after: fence,
                            frontmatter: false,
                            body: Some(BodyInfo {
                                hash: body_hash,
                                rest_start: item.rest_start,
                                quotes: item.quotes,
                                task: item.task,
                            }),
                        });
                        continue;
                    }
                }
            }
            let text = buffer.line(line);
            let (fence_line, after) = classify_fence(&text, fence);
            let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
            self.decorations[line] = decoration;
            self.states[line] = Some(Cached {
                hash: buffer.line_hash(line),
                active,
                before: fence,
                after,
                frontmatter: false,
                body,
            });
            fence = after;
        }
        &self.decorations
    }

    /// Shifts cached lines that start at `new_tail` back to their old indices.
    fn shift_tail(&mut self, count: usize, new_tail: usize, line_delta: isize) {
        let old_count = self.states.len();
        if line_delta < 0 {
            // Copy downward before truncating, so the sources above the new length still exist.
            for index in new_tail..count {
                let from = (index as isize - line_delta) as usize;
                if from < old_count {
                    self.states[index] = self.states[from].take();
                    self.decorations[index] = std::mem::take(&mut self.decorations[from]);
                }
            }
            self.states.truncate(count);
            self.decorations.truncate(count);
            return;
        }
        self.states.resize(count, None);
        self.decorations.resize(count, LineDecoration::default());
        if line_delta > 0 {
            for index in (new_tail..count).rev() {
                let from = (index as isize - line_delta) as usize;
                if from < old_count {
                    self.states[index] = self.states[from].take();
                    self.decorations[index] = std::mem::take(&mut self.decorations[from]);
                }
            }
        }
    }

    fn full_pass(
        &mut self,
        buffer: &Buffer,
        active_lines: &BTreeSet<usize>,
        frontmatter: Option<Range<usize>>,
    ) {
        let count = buffer.line_count();
        self.states.resize(count, None);
        self.states.truncate(count);
        self.decorations.resize(count, LineDecoration::default());
        self.decorations.truncate(count);

        let mut fence = Fence::default();
        for line in 0..count {
            let in_frontmatter = frontmatter
                .as_ref()
                .is_some_and(|range| range.contains(&line));
            let hash = buffer.line_hash(line);
            let active = active_lines.contains(&line);
            if let Some(cached) = self.states[line]
                && cached.hash == hash
                && cached.active == active
                && cached.before == fence
                && cached.frontmatter == in_frontmatter
            {
                fence = cached.after;
                self.decorations[line].line = line;
                continue;
            }
            if in_frontmatter {
                self.decorations[line] = LineDecoration {
                    line,
                    in_frontmatter: true,
                    ..LineDecoration::default()
                };
                self.states[line] = Some(Cached {
                    hash,
                    active,
                    before: fence,
                    after: fence,
                    frontmatter: true,
                    body: None,
                });
                continue;
            }
            let text = buffer.line(line);
            let (fence_line, after) = classify_fence(&text, fence);
            let (decoration, body) = decorate_line(line, &text, Some(fence_line), active);
            self.decorations[line] = decoration;
            self.states[line] = Some(Cached {
                hash,
                active,
                before: fence,
                after,
                frontmatter: false,
                body,
            });
            fence = after;
        }
    }
}

/// The leading YAML block, `---` included. It is shown as source and never scanned as prose.
fn frontmatter_range(buffer: &Buffer) -> Option<Range<usize>> {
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

fn decorate_line(
    line: usize,
    text: &str,
    fence: Option<crate::text::FenceLine>,
    active: bool,
) -> (LineDecoration, Option<BodyInfo>) {
    let fence = fence.unwrap_or_default();
    let mut spans = Vec::new();
    let mut conceal = Vec::new();

    if fence.in_code {
        if fence.is_fence && !active {
            conceal.push(0..text.len());
        }
        return (
            LineDecoration {
                line,
                spans,
                conceal,
                in_code: true,
                is_fence: fence.is_fence,
                in_frontmatter: false,
            },
            None,
        );
    }

    let start = parse_line_start(text);
    let body = start.list.as_ref().and_then(|list| {
        list.number.map(|_| BodyInfo {
            hash: hash_body_text(text, start.rest_start),
            rest_start: start.rest_start,
            quotes: start.quotes,
            task: list.task,
        })
    });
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
        && let Some((level, marker, content)) = heading(text, start.content_start)
    {
        conceal.push(marker);
        spans.push(StyledSpan {
            range: content..text.len(),
            syntax: Syntax::Heading(level),
        });
        scan_from = content;
    }

    scan_inline(text, scan_from, text.len(), 0, &mut spans, &mut conceal);

    spans.sort_by_key(|span| (span.range.start, span.range.end));
    if active {
        conceal.clear();
    } else {
        merge_ranges(&mut conceal);
    }
    (
        LineDecoration {
            line,
            spans,
            conceal,
            in_code: false,
            is_fence: false,
            in_frontmatter: false,
        },
        body,
    )
}

/// Relabels the cached ListMarker span and shifts the body spans by the marker width delta.
fn adjust_marker_width(decoration: &mut LineDecoration, body: &mut BodyInfo, new_end: usize) {
    let Some(span) = decoration
        .spans
        .iter()
        .find(|span| span.syntax == Syntax::ListMarker)
    else {
        return;
    };
    let old_end = span.range.end;
    let delta = new_end as isize - old_end as isize;
    if delta == 0 {
        return;
    }
    for span in &mut decoration.spans {
        if span.syntax == Syntax::ListMarker {
            span.range.end = new_end;
        } else if span.range.start >= old_end {
            span.range.start = (span.range.start as isize + delta).max(0) as usize;
            span.range.end = (span.range.end as isize + delta).max(0) as usize;
        }
    }
    for range in &mut decoration.conceal {
        if range.start >= body.rest_start {
            range.start = (range.start as isize + delta).max(0) as usize;
            range.end = (range.end as isize + delta).max(0) as usize;
        }
    }
    body.rest_start = (body.rest_start as isize + delta).max(0) as usize;
}

/// An ATX heading at `at`: level, marker range and where its text starts.
fn heading(text: &str, at: usize) -> Option<(u8, Range<usize>, usize)> {
    let bytes = text.as_bytes();
    let mut hashes = 0;
    while hashes < 7 && at + hashes < bytes.len() && bytes[at + hashes] == b'#' {
        hashes += 1;
    }
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let mut end = at + hashes;
    while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
        end += 1;
    }
    if end == at + hashes && end != bytes.len() {
        return None;
    }
    Some((hashes as u8, at..end, end))
}

fn merge_ranges(ranges: &mut Vec<Range<usize>>) {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges.drain(..) {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
            continue;
        }
        merged.push(range);
    }
    *ranges = merged;
}

fn char_before(text: &str, at: usize) -> Option<char> {
    text.get(..at)?.chars().next_back()
}

fn char_at(text: &str, at: usize) -> Option<char> {
    text.get(at..)?.chars().next()
}

fn is_punctuation(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace()
}

/// Skips a backslash and the character it escapes, which may be multibyte.
fn skip_escape(text: &str, at: usize, end: usize) -> usize {
    let mut next = at + 1;
    if next < end {
        next += char_at(text, next).map_or(1, char::len_utf8);
    }
    next.min(end)
}

fn is_escaped(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    let mut backslashes = 0;
    let mut index = at;
    while index > 0 && bytes[index - 1] == b'\\' {
        backslashes += 1;
        index -= 1;
    }
    backslashes % 2 == 1
}

/// A matched code span. Ranges are absolute byte offsets in the line.
#[derive(Clone, Debug)]
struct CodeSpan {
    open: Range<usize>,
    content: Range<usize>,
    close: Range<usize>,
    end: usize,
}

/// Finds code spans by pairing a backtick run with the next run of the same length.
fn code_spans(text: &str, start: usize, end: usize, opaque: &mut [bool]) -> Vec<CodeSpan> {
    let bytes = text.as_bytes();
    let base = start;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut at = start;
    while at < end {
        if bytes[at] != b'`' {
            at += 1;
            continue;
        }
        let run_start = at;
        while at < end && bytes[at] == b'`' {
            at += 1;
        }
        runs.push((run_start, at - run_start));
    }
    let mut next_same: Vec<Option<usize>> = vec![None; runs.len()];
    let mut last_by_len: HashMap<usize, usize> = HashMap::new();
    for index in (0..runs.len()).rev() {
        next_same[index] = last_by_len.get(&runs[index].1).copied();
        last_by_len.insert(runs[index].1, index);
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index < runs.len() {
        if let Some(close_index) = next_same[index] {
            let (open_start, open_len) = runs[index];
            let (close_start, close_len) = runs[close_index];
            let span = CodeSpan {
                open: open_start..open_start + open_len,
                content: open_start + open_len..close_start,
                close: close_start..close_start + close_len,
                end: close_start + close_len,
            };
            for byte in span.open.start..span.end {
                opaque[byte - base] = true;
            }
            spans.push(span);
            index = close_index + 1;
        } else {
            index += 1;
        }
    }
    spans
}

#[derive(Clone, Copy, Debug)]
struct Delimiter {
    ch: u8,
    start: usize,
    len: usize,
    consumed: usize,
    can_open: bool,
    can_close: bool,
}

impl Delimiter {
    fn remaining(&self) -> usize {
        self.len - self.consumed
    }
}

fn scan_inline(
    text: &str,
    start: usize,
    end: usize,
    depth: usize,
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) {
    if depth > 4 || start >= end {
        return;
    }
    let bytes = text.as_bytes();
    let mut opaque = vec![false; end - start];
    let code = code_spans(text, start, end, &mut opaque);
    for span in &code {
        if span.content.start < span.content.end {
            spans.push(StyledSpan {
                range: span.content.clone(),
                syntax: Syntax::InlineCode,
            });
        }
        conceal.push(span.open.clone());
        conceal.push(span.close.clone());
    }
    let mut code_end: HashMap<usize, usize> = HashMap::new();
    for span in &code {
        code_end.insert(span.open.start, span.end);
    }

    let mut brackets = Vec::new();
    let mut parens = Vec::new();
    let mut bracket_match: Vec<Option<usize>> = vec![None; end + 1];
    let mut paren_match: Vec<Option<usize>> = vec![None; end + 1];
    let mut at = start;
    while at < end {
        if opaque[at - start] {
            at += 1;
            continue;
        }
        match bytes[at] {
            b'\\' => at = skip_escape(text, at, end),
            b'[' => {
                brackets.push(at);
                at += 1;
            }
            b']' => {
                if let Some(open) = brackets.pop() {
                    bracket_match[open] = Some(at);
                }
                at += 1;
            }
            b'(' => {
                parens.push(at);
                at += 1;
            }
            b')' => {
                if let Some(open) = parens.pop() {
                    paren_match[open] = Some(at);
                }
                at += 1;
            }
            _ => at += 1,
        }
    }

    let mut next_double: Vec<Option<usize>> = vec![None; end + 1];
    let mut next = None;
    for at in (start..end).rev() {
        if at + 1 < end && bytes[at] == b']' && bytes[at + 1] == b']' && !opaque[at - start] {
            next = Some(at);
        }
        next_double[at] = next;
    }

    let mut delimiters: Vec<Delimiter> = Vec::new();
    let mut at = start;
    while at < end {
        if let Some(&skip) = code_end.get(&at) {
            at = skip;
            continue;
        }
        match bytes[at] {
            b'\\' => at = skip_escape(text, at, end),
            b'!' if at + 1 < end && bytes[at + 1] == b'[' => {
                if let Some(next) = scan_wikilink(text, at, end, &next_double, spans, conceal)
                    .or_else(|| {
                        scan_link(text, at, end, &bracket_match, &paren_match, spans, conceal)
                    })
                {
                    at = next;
                } else {
                    at += 1;
                }
            }
            b'[' => {
                if let Some(next) = scan_wikilink(text, at, end, &next_double, spans, conceal)
                    .or_else(|| {
                        scan_link(text, at, end, &bracket_match, &paren_match, spans, conceal)
                    })
                {
                    at = next;
                } else {
                    at += 1;
                }
            }
            b'#' => {
                if let Some(next) = scan_tag(text, at, end, spans) {
                    at = next;
                } else {
                    at += 1;
                }
            }
            b'*' | b'_' | b'~' | b'=' => {
                at = scan_delimiter(text, at, end, &mut delimiters);
            }
            _ => at += 1,
        }
    }

    process_delimiters(&delimiters, spans, conceal);
}

/// Records a delimiter run and returns the offset after it.
fn scan_delimiter(text: &str, at: usize, end: usize, delimiters: &mut Vec<Delimiter>) -> usize {
    let bytes = text.as_bytes();
    let ch = bytes[at];
    let mut len = 0;
    while at + len < end && bytes[at + len] == ch {
        len += 1;
    }
    let mut start = at;
    let mut len_used = len;
    if is_escaped(text, start) {
        start += 1;
        len_used = len_used.saturating_sub(1);
    }
    if len_used > 0 {
        let previous = char_before(text, start);
        let next = char_at(text, start + len_used);
        // The start and end of a line count as whitespace, as in CommonMark.
        let previous_space = previous.is_none_or(char::is_whitespace);
        let next_space = next.is_none_or(char::is_whitespace);
        let previous_punct = previous.is_some_and(is_punctuation);
        let next_punct = next.is_some_and(is_punctuation);
        let left = !next_space && (!next_punct || previous_space || previous_punct);
        let right = !previous_space && (!previous_punct || next_space || next_punct);
        let (can_open, can_close) = if ch == b'_' {
            (
                left && (!right || previous_punct),
                right && (!left || next_punct),
            )
        } else {
            (left, right)
        };
        if can_open || can_close {
            delimiters.push(Delimiter {
                ch,
                start,
                len: len_used,
                consumed: 0,
                can_open,
                can_close,
            });
        }
    }
    at + len
}

fn process_delimiters(
    delimiters: &[Delimiter],
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) {
    let mut delimiters: Vec<Delimiter> = delimiters.to_vec();
    for closer_index in 0..delimiters.len() {
        if !delimiters[closer_index].can_close {
            continue;
        }
        loop {
            let ch = delimiters[closer_index].ch;
            let minimum = if matches!(ch, b'~' | b'=') { 2 } else { 1 };
            if delimiters[closer_index].remaining() < minimum {
                break;
            }
            let mut opener = None;
            for index in (0..closer_index).rev() {
                let candidate = &delimiters[index];
                if candidate.ch == ch && candidate.can_open && candidate.remaining() >= minimum {
                    opener = Some(index);
                    break;
                }
            }
            let Some(opener_index) = opener else {
                break;
            };
            let opener = delimiters[opener_index];
            let closer = delimiters[closer_index];
            let used = if matches!(ch, b'~' | b'=')
                || (opener.remaining() >= 2 && closer.remaining() >= 2)
            {
                2
            } else {
                1
            };
            let content_start = opener.start + opener.len;
            let content_end = closer.start;
            if content_start < content_end {
                let syntax = match (ch, used) {
                    (b'~', _) => Syntax::Strike,
                    (b'=', _) => Syntax::Highlight,
                    (_, 1) => Syntax::Italic,
                    _ => Syntax::Bold,
                };
                spans.push(StyledSpan {
                    range: content_start..content_end,
                    syntax,
                });
            }
            let opener_consumed = opener.len - opener.remaining();
            conceal.push(opener.start + opener_consumed..opener.start + opener_consumed + used);
            conceal.push(closer.start + closer.consumed..closer.start + closer.consumed + used);
            delimiters[opener_index].consumed += used;
            delimiters[closer_index].consumed += used;
            if delimiters[opener_index].remaining() == 0 {
                delimiters[opener_index].can_open = false;
            }
            if delimiters[closer_index].remaining() < minimum {
                break;
            }
        }
    }
}

fn scan_wikilink(
    text: &str,
    at: usize,
    end: usize,
    next_double: &[Option<usize>],
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let embed = bytes[at] == b'!';
    let open = if embed { 3 } else { 2 };
    if at + open > end {
        return None;
    }
    if embed {
        if bytes.get(at + 1) != Some(&b'[') || bytes.get(at + 2) != Some(&b'[') {
            return None;
        }
    } else if bytes.get(at) != Some(&b'[') || bytes.get(at + 1) != Some(&b'[') {
        return None;
    }
    let close = next_double.get(at + open).copied().flatten()?;
    if close < at + open {
        return None;
    }
    let inner = &text[at + open..close];
    let alias = inner.find('|');
    let (display_start, display_end) = match alias {
        Some(pipe) => (at + open + pipe + 1, close),
        None => (at + open, close),
    };
    if display_end > display_start {
        spans.push(StyledSpan {
            range: display_start..display_end,
            syntax: Syntax::WikiLink,
        });
    }
    conceal.push(at..at + open);
    if alias.is_some() {
        conceal.push(at + open..display_start);
    }
    conceal.push(close..close + 2);
    Some(close + 2)
}

fn scan_link(
    text: &str,
    at: usize,
    end: usize,
    bracket_match: &[Option<usize>],
    paren_match: &[Option<usize>],
    spans: &mut Vec<StyledSpan>,
    conceal: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let image = bytes[at] == b'!';
    let open = if image { at + 1 } else { at };
    if open >= end || bytes[open] != b'[' {
        return None;
    }
    let close = bracket_match.get(open).copied().flatten()?;
    if close + 1 >= end || bytes[close + 1] != b'(' {
        return None;
    }
    let close_paren = paren_match.get(close + 1).copied().flatten()?;
    if close > open + 1 {
        spans.push(StyledSpan {
            range: open + 1..close,
            syntax: Syntax::Link,
        });
    }
    conceal.push(at..open + 1);
    conceal.push(close..close_paren + 1);
    Some(close_paren + 1)
}

fn scan_tag(text: &str, at: usize, end: usize, spans: &mut Vec<StyledSpan>) -> Option<usize> {
    if at > 0 {
        let previous = char_before(text, at)?;
        let opens = previous.is_whitespace() || "([{>\"'*_~=|".contains(previous);
        if !opens {
            return None;
        }
    }
    let mut next = at + 1;
    while next < end {
        let c = char_at(text, next)?;
        if c.is_alphanumeric() || matches!(c, '_' | '-' | '/') {
            next += c.len_utf8();
        } else {
            break;
        }
    }
    if next == at + 1 || text[at + 1..next].chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    spans.push(StyledSpan {
        range: at..next,
        syntax: Syntax::Tag,
    });
    Some(next)
}
