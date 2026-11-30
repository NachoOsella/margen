//! Find the card blocks a note holds.
//!
//! Like the upstream Spaced Repetition plugin, only a note tagged `#flashcards` (or a nested tag
//! such as `#flashcards/biology`, in the body or in frontmatter) holds cards. Heading cards are a
//! Margen extension behind `#flashcards/headings`, and they add to the explicit cards instead of
//! replacing them.
//!
//! A block is the group of lines that shares one id: a single line for the line, reversed and cloze
//! formats, the question and answer lines of a multiline card, and a heading with its section. The
//! id is written once per block, either at the end of a line or on a line of its own, and only
//! where the parse says the bytes are text. Every id line has one owner, the card that ends nearest
//! before it, so two cards never share an id.

use std::collections::HashMap;
use std::ops::Range;

use core_markdown::{BlockKind, Document, PropertyValue};
use core_vault::VaultPath;

use crate::blocks::Outline;
use crate::card::{Card, CardKind};
use crate::id::{cloze_key, own_line_id, trailing_id};
use crate::line::{LineKind, LineView, Lines};
use crate::markup::{cloze_spans, render_cloze};

/// The id a block would gain, resolved to a byte offset.
pub(crate) struct Insertion {
    pub(crate) offset: usize,
    /// Text before the id: `" "` for an id at the end of a line, a line ending before an id line.
    pub(crate) before: String,
    /// Text after the id: the line ending an id line needs.
    pub(crate) after: String,
}

/// One card block, with the cards it produces.
pub(crate) struct Found {
    /// The id written on the block, without `^`.
    pub(crate) id: Option<String>,
    /// Where a missing id goes.
    pub(crate) insert: Insertion,
    /// Text that seeds a generated id.
    pub(crate) seed: String,
    pub(crate) cards: Vec<Card>,
}

impl Found {
    /// The last line the block covers.
    fn last_line(&self) -> usize {
        self.cards[0].lines.end.saturating_sub(1)
    }
}

/// The card blocks of a note, the ids it already carries, and the ids two cards claimed.
pub(crate) struct Scan {
    pub(crate) blocks: Vec<Found>,
    /// Ids written in the note, in line order, whether or not they sit on a card.
    pub(crate) ids: Vec<String>,
    /// Ids that more than one card claimed. They are reported and never shared.
    pub(crate) duplicates: Vec<String>,
}

/// Where an id goes for a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// At the end of the line.
    LineEnd(usize),
    /// On a line of its own, directly after the line.
    OwnLine(usize),
    /// On a line of its own after a blank line, so a table, list or quote cannot absorb it.
    OwnBlock(usize),
}

/// The card syntax a line holds.
enum Syntax {
    /// `a ::: b`
    Reversed,
    /// `a :: b`
    Line,
    /// A line holding only `?`, which claims the lines around it.
    Marker,
    /// The `==blanks==` on the line.
    Cloze(Vec<Range<usize>>),
}

/// The tags that turn on card detection in a note.
struct Tags {
    /// `#flashcards` or a nested tag: line, multiline and cloze cards.
    cards: bool,
    /// `#flashcards/headings` or a nested tag: heading cards, on top of the explicit ones.
    headings: bool,
    /// The tags as written, with `#`. They are declarations, not answer content.
    labels: Vec<String>,
}

impl Tags {
    fn read(document: &Document) -> Self {
        let mut tags = Self {
            cards: false,
            headings: false,
            labels: Vec::new(),
        };
        for tag in core_markdown::tags(document) {
            tags.add(tag);
        }
        for (key, value) in &document.properties {
            if !key.eq_ignore_ascii_case("tags") && !key.eq_ignore_ascii_case("tag") {
                continue;
            }
            for tag in property_tags(value) {
                tags.add(&tag);
            }
        }
        tags
    }

    fn add(&mut self, tag: &str) {
        let name = tag.trim().trim_start_matches('#').to_ascii_lowercase();
        if name.is_empty() {
            return;
        }
        if name == "flashcards" || name.starts_with("flashcards/") {
            self.cards = true;
            let label = format!("#{name}");
            if !self.labels.contains(&label) {
                self.labels.push(label);
            }
        }
        if name == "flashcards/headings" || name.starts_with("flashcards/headings/") {
            self.headings = true;
        }
    }
}

/// The tags in a frontmatter value: a list, or a string that may hold several comma-separated tags.
fn property_tags(value: &PropertyValue) -> Vec<String> {
    match value {
        PropertyValue::Text(text) => text
            .split(',')
            .map(|tag| tag.trim().to_string())
            .filter(|tag| !tag.is_empty())
            .collect(),
        PropertyValue::List(items) => items.clone(),
        _ => Vec::new(),
    }
}

/// The text of a heading line without its `#` runs. A closing run counts only when a space
/// separates it from the text, as CommonMark requires, so `## Question ##` reads `Question` and
/// `## C#` keeps its `#`.
fn heading_text(raw: &str) -> &str {
    let text = raw.trim().trim_start_matches('#').trim_start();
    let closed = text.trim_end_matches('#');
    let separated = closed.chars().next_back().is_some_and(char::is_whitespace);
    if closed.len() < text.len() && separated {
        closed.trim_end()
    } else {
        text
    }
}

/// The card blocks of `source`, in document order.
pub(crate) fn scan(source: &str, note: &VaultPath) -> Scan {
    let document = core_markdown::parse(source);
    let lines = Lines::new(source);
    let outline = Outline::new(source, &document, &lines);
    let tags = Tags::read(&document);
    let context = Context {
        source,
        note,
        lines,
        outline,
        tags,
    };
    let mut blocks = Vec::new();
    if context.tags.cards {
        blocks = context.line_blocks();
        if context.tags.headings {
            blocks.extend(context.heading_blocks(&document));
            blocks.sort_by_key(|block| block.cards[0].lines.start);
        }
    }
    let (blocks, duplicates) = resolve(blocks);
    let ids = context.outline.ids().map(str::to_string).collect();
    Scan {
        blocks,
        ids,
        duplicates,
    }
}

/// Keep one owner for each id and each insertion point.
///
/// The first card written for an id keeps it. A later card that found the same id would share its
/// review history, so it is reported as a duplicate and left out of the extraction. Two cards whose
/// ids would be written at the same offset cannot both hold one either: the one that ends closest
/// before the position keeps it.
fn resolve(blocks: Vec<Found>) -> (Vec<Found>, Vec<String>) {
    let mut duplicates: Vec<String> = Vec::new();
    let mut drop = vec![false; blocks.len()];
    let mut owners: HashMap<&str, usize> = HashMap::new();
    for (index, block) in blocks.iter().enumerate() {
        let Some(id) = block.id.as_deref() else {
            continue;
        };
        match owners.get(id).copied() {
            None => {
                owners.insert(id, index);
            }
            Some(_) => {
                if !duplicates.iter().any(|duplicate| duplicate == id) {
                    duplicates.push(id.to_string());
                }
                drop[index] = true;
            }
        }
    }

    let mut placed: HashMap<usize, usize> = HashMap::new();
    for (index, block) in blocks.iter().enumerate() {
        if drop[index] || block.id.is_some() {
            continue;
        }
        let offset = block.insert.offset;
        match placed.get(&offset).copied() {
            None => {
                placed.insert(offset, index);
            }
            Some(current) => {
                if block.last_line() > blocks[current].last_line() {
                    placed.insert(offset, index);
                    drop[current] = true;
                } else {
                    drop[index] = true;
                }
            }
        }
    }

    let mut kept = Vec::new();
    for (index, block) in blocks.into_iter().enumerate() {
        if !drop[index] {
            kept.push(block);
        }
    }
    (kept, duplicates)
}

struct Context<'a> {
    source: &'a str,
    note: &'a VaultPath,
    lines: Lines,
    outline: Outline,
    tags: Tags,
}

impl<'a> Context<'a> {
    fn view(&self, index: usize) -> LineView {
        let content = self.lines.content(index);
        let kind = self.outline.kind(index);
        // Code and tables keep their text whole: a `^c-` sequence inside them is not an id.
        let (range, id) = match (kind, trailing_id(&self.source[content.clone()])) {
            (LineKind::Opaque, _) | (_, None) => (content, None),
            (_, Some((at, id))) => {
                let position = content.start + at;
                if self.outline.masked_at(index, position) {
                    // An id inside inline code or a formula is that code, not an id.
                    (content, None)
                } else {
                    // The id is a separate word, so the text ends at the space before it.
                    let text = &self.source[content.start..position];
                    let end = content.start + text.trim_end().len();
                    (content.start..end, Some(id.to_string()))
                }
            }
        };
        let mut visible = Vec::new();
        let mut cursor = range.start;
        for mask in self.outline.masked(index) {
            let start = mask.start.max(range.start);
            let end = mask.end.min(range.end);
            if start >= end {
                continue;
            }
            if start > cursor {
                visible.push(cursor..start);
            }
            cursor = cursor.max(end);
        }
        if cursor < range.end {
            visible.push(cursor..range.end);
        }
        LineView {
            range,
            visible,
            kind,
            id,
        }
    }

    fn line_text(&self, index: usize) -> &'a str {
        &self.source[self.lines.content(index)]
    }

    fn is_blank(&self, index: usize) -> bool {
        self.line_text(index).trim().is_empty()
    }

    fn is_underline(&self, index: usize) -> bool {
        self.outline.kind(index) == LineKind::Underline
    }

    /// A line holding only `?`, the marker of a multiline card. The whole trimmed line has to be
    /// the marker, so an id never goes on it and `??` is not one, and the `?` itself has to be
    /// text rather than inline code or a formula.
    fn is_marker(&self, index: usize) -> bool {
        if !self.outline.kind(index).is_text() {
            return false;
        }
        let text = self.line_text(index);
        if text.trim() != "?" {
            return false;
        }
        let start = text.len() - text.trim_start().len();
        let position = self.lines.content(index).start + start;
        !self.outline.masked_at(index, position)
    }

    /// An id on a line of its own, outside code.
    fn own_line_id(&self, index: usize) -> Option<String> {
        if index >= self.lines.len() || !self.outline.kind(index).is_text() {
            return None;
        }
        let text = self.line_text(index);
        let id = own_line_id(text)?;
        let start = text.len() - text.trim_start().len();
        let position = self.lines.content(index).start + start;
        (!self.outline.masked_at(index, position)).then(|| id.to_string())
    }

    /// A line holding nothing but a block id, which is how a card is marked when an inline id
    /// would be unsafe.
    fn is_id_line(&self, index: usize) -> bool {
        self.own_line_id(index).is_some()
    }

    /// A line whose last character is a Markdown hard break, which an id would end.
    fn is_hard_break(&self, index: usize) -> bool {
        let text = self.line_text(index);
        text.ends_with("  ") || text.trim_end().ends_with('\\')
    }

    /// The card syntax a line holds, if any.
    fn syntax(&self, index: usize, view: &LineView) -> Option<Syntax> {
        if !view.kind.is_text() || view.is_blank(self.source) {
            return None;
        }
        if view.first_position(self.source, ":::").is_some() {
            return Some(Syntax::Reversed);
        }
        if view.first_position(self.source, "::").is_some() {
            return Some(Syntax::Line);
        }
        if self.is_marker(index) {
            return Some(Syntax::Marker);
        }
        let spans = cloze_spans(self.source, view);
        (!spans.is_empty()).then_some(Syntax::Cloze(spans))
    }

    fn line_starts_card(&self, index: usize) -> bool {
        self.syntax(index, &self.view(index)).is_some()
    }

    /// The line formats. A line holds at most one block: `:::` wins over `::`, which wins over a
    /// cloze, and a lone `?` claims the question lines above it and the answer lines below it.
    fn line_blocks(&self) -> Vec<Found> {
        let mut found = Vec::new();
        let mut consumed = vec![false; self.lines.len()];
        let mut index = 0;
        while index < self.lines.len() {
            if consumed[index] {
                index += 1;
                continue;
            }
            let view = self.view(index);
            let Some(syntax) = self.syntax(index, &view) else {
                index += 1;
                continue;
            };
            let block = match syntax {
                Syntax::Reversed => self.reversed(index, &view),
                Syntax::Line => self.single(index, &view),
                Syntax::Marker => self.multiline(index, &consumed),
                Syntax::Cloze(spans) => self.cloze(index, &view, spans),
            };
            let Some(block) = block else {
                index += 1;
                continue;
            };
            for line in block.cards[0].lines.clone() {
                consumed[line] = true;
            }
            found.push(block);
            index += 1;
        }
        found
    }

    fn single(&self, index: usize, view: &LineView) -> Option<Found> {
        let at = view.first_position(self.source, "::")?;
        let base = view.range.start;
        let text = view.text(self.source);
        let front = text[..at - base].trim();
        let back = text[at - base + 2..].trim();
        if front.is_empty() || back.is_empty() {
            return None;
        }
        let lines = index..index + 1;
        let cards = vec![self.card(
            CardKind::Line,
            front.to_string(),
            back.to_string(),
            lines.clone(),
        )];
        let place = self.line_place(index);
        let id = self.discover(place);
        self.block(id, place, lines, cards)
    }

    fn reversed(&self, index: usize, view: &LineView) -> Option<Found> {
        let at = view.first_position(self.source, ":::")?;
        let base = view.range.start;
        let text = view.text(self.source);
        let left = text[..at - base].trim();
        let right = text[at - base + 3..].trim();
        if left.is_empty() || right.is_empty() {
            return None;
        }
        let lines = index..index + 1;
        let mut backwards = self.card(
            CardKind::Reversed,
            right.to_string(),
            left.to_string(),
            lines.clone(),
        );
        backwards.reversed = true;
        let cards = vec![
            self.card(
                CardKind::Reversed,
                left.to_string(),
                right.to_string(),
                lines.clone(),
            ),
            backwards,
        ];
        let place = self.line_place(index);
        let id = self.discover(place);
        self.block(id, place, lines, cards)
    }

    /// A multiline card takes the lines above the `?` as its question and the lines below as its
    /// answer, up to the next blank line, top-level heading or explicit card. Code, formulas and
    /// tables stay whole, so a fenced answer keeps its internal blank lines and a `::` inside it is
    /// not a card.
    fn multiline(&self, index: usize, consumed: &[bool]) -> Option<Found> {
        let mut start = index;
        while start > 0 {
            let previous = start - 1;
            if consumed[previous] {
                break;
            }
            let Some(entry) = self.outline.entry(previous) else {
                break;
            };
            if entry.kind == LineKind::Opaque {
                // A fence or an indented block belongs to the question whole, blank lines included.
                start = entry.start.min(previous);
                continue;
            }
            if self.is_blank(previous)
                || self.is_id_line(previous)
                || self.is_marker(previous)
                || self.line_starts_card(previous)
            {
                break;
            }
            if entry.top && (entry.kind == LineKind::Heading || entry.kind == LineKind::Underline) {
                break;
            }
            start = previous;
        }
        let mut end = index + 1;
        while end < self.lines.len() {
            let Some(entry) = self.outline.entry(end) else {
                break;
            };
            if entry.kind == LineKind::Opaque {
                // Answer content whole: a card line inside a fence or a table is not a card.
                end = entry.end + 1;
                continue;
            }
            if entry.top && (entry.kind == LineKind::Heading || entry.kind == LineKind::Underline) {
                break;
            }
            // An explicit card ends the answer, even in the paragraph the `?` started.
            if self.is_id_line(end) || self.line_starts_card(end) {
                break;
            }
            end += 1;
        }
        if start == index || end == index + 1 {
            return None;
        }
        let front = self.join(start..index, false);
        let back = self.join(index + 1..end, true);
        if front.is_empty() || back.is_empty() {
            return None;
        }
        let last = (index + 1..end)
            .rev()
            .find(|line| !self.is_underline(*line) && !self.is_id_line(*line))?;
        let place = self.answer_place(last);
        let mut lines = start..end;
        let id = self
            .discover(place)
            .or_else(|| self.discover_answer_id(index, &lines));
        // An id line after a list joins the last item, so the card's own range stops before it.
        while lines.end > index + 1 && self.is_id_line(lines.end - 1) {
            lines.end -= 1;
        }
        let cards = vec![self.card(CardKind::Multiline, front, back, lines.clone())];
        self.block(id, place, lines, cards)
    }

    fn cloze(&self, index: usize, view: &LineView, spans: Vec<Range<usize>>) -> Option<Found> {
        let lines = index..index + 1;
        let back = render_cloze(self.source, &view.range, &spans, None);
        let mut seen: Vec<String> = Vec::new();
        let mut cards = Vec::new();
        for (position, span) in spans.iter().enumerate() {
            let hash = cloze_key(&self.source[span.clone()]);
            let repeat = seen.iter().filter(|seen| **seen == hash).count();
            seen.push(hash.clone());
            let hash = if repeat == 0 {
                hash
            } else {
                format!("{hash}-{}", repeat + 1)
            };
            let mut card = self.card(
                CardKind::Cloze,
                render_cloze(self.source, &view.range, &spans, Some(position)),
                back.clone(),
                lines.clone(),
            );
            card.cloze = Some(position);
            card.cloze_hash = Some(hash);
            cards.push(card);
        }
        let place = self.line_place(index);
        let id = self.discover(place);
        self.block(id, place, lines, cards)
    }

    /// A note tagged `#flashcards/headings`: every heading is a question and its section the
    /// answer. The tag itself is a declaration, not part of an answer, and a heading with no
    /// content is not a card.
    fn heading_blocks(&self, document: &Document) -> Vec<Found> {
        let headings: Vec<usize> = document
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Heading(_) => Some(self.lines.line_of(block.span.start)),
                _ => None,
            })
            .collect();
        let mut found = Vec::new();
        for (position, &line) in headings.iter().enumerate() {
            let next = headings
                .get(position + 1)
                .copied()
                .unwrap_or(self.lines.len());
            let view = self.view(line);
            // A setext heading ends on its underline, and an id before the underline would break
            // the heading. ATX headings end on the line itself.
            let heading_end = self.outline.entry(line).map_or(line, |entry| entry.end);
            // Only ATX headings have a closing `#` run; in a setext heading the `#` is text.
            let front = if heading_end > line {
                view.text(self.source).trim().to_string()
            } else {
                heading_text(view.text(self.source)).to_string()
            };
            if front.is_empty() {
                continue;
            }
            let section: Vec<usize> = (heading_end + 1..next)
                .filter(|index| !self.is_declaration(*index))
                .collect();
            let Some(first) = section.iter().position(|index| !self.is_blank(*index)) else {
                continue;
            };
            let last = section
                .iter()
                .rposition(|index| !self.is_blank(*index))
                .unwrap_or(first);
            let back = section[first..=last]
                .iter()
                .filter(|index| !self.is_underline(**index))
                .map(|index| self.view(*index).text(self.source))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            if back.is_empty() {
                continue;
            }
            let lines = line..section[last] + 1;
            let place = Place::OwnLine(heading_end);
            let id = self.own_line_id(heading_end + 1);
            let cards = vec![self.card(CardKind::Heading, front, back, lines.clone())];
            if let Some(block) = self.block(id, place, lines, cards) {
                found.push(block);
            }
        }
        found
    }

    /// Whether a line declares the flashcards tag or holds a card id, neither of which is answer
    /// content.
    fn is_declaration(&self, index: usize) -> bool {
        if self.is_id_line(index) {
            return true;
        }
        let text = self.line_text(index).trim();
        self.tags
            .labels
            .iter()
            .any(|label| text.eq_ignore_ascii_case(label))
    }

    /// The line contents of `lines`, with ids removed, relative indentation kept and, for answers,
    /// setext underlines dropped.
    fn join(&self, lines: Range<usize>, answer: bool) -> String {
        let mut text = String::new();
        let mut first = true;
        for index in lines {
            if answer && (self.is_underline(index) || self.is_id_line(index)) {
                continue;
            }
            if !first {
                text.push('\n');
            }
            first = false;
            text.push_str(self.view(index).text(self.source));
        }
        text.trim().to_string()
    }

    /// The id a block would carry, at the position the writer uses.
    fn discover(&self, place: Place) -> Option<String> {
        match place {
            Place::LineEnd(line) => self
                .view(line)
                .id
                .clone()
                .or_else(|| self.own_line_id(line + 1)),
            Place::OwnLine(line) => self.own_line_id(line + 1),
            Place::OwnBlock(line) => {
                // The writer puts a blank line before the id, so a missing one means the next
                // block owns that line instead.
                let blank = line + 1 < self.lines.len() && self.is_blank(line + 1);
                blank.then(|| self.own_line_id(line + 2)).flatten()
            }
        }
    }

    /// An id inside the answer or right after it. The answer can grow below an id, and an id line
    /// written after a table or a list joins that block, so the id is not always at the placement
    /// position. The lookup stops at the first block that can own an id itself, such as a heading
    /// or the start of another card, so it never takes an id line that belongs to the next card.
    fn discover_answer_id(&self, marker: usize, lines: &Range<usize>) -> Option<String> {
        let end = lines.end.min(self.lines.len());
        for line in marker + 1..end {
            if let Some(id) = self.own_line_id(line) {
                return Some(id);
            }
            if self.outline.kind(line).is_text()
                && let Some(id) = &self.view(line).id
            {
                return Some(id.clone());
            }
        }
        let mut line = end;
        while line < self.lines.len() {
            if let Some(id) = self.own_line_id(line) {
                return Some(id);
            }
            if !self.is_blank(line) {
                break;
            }
            line += 1;
        }
        None
    }

    fn line_place(&self, index: usize) -> Place {
        if self.is_hard_break(index) || self.outline.kind(index) == LineKind::Heading {
            Place::OwnLine(index)
        } else {
            Place::LineEnd(index)
        }
    }

    /// An answer ending in a plain paragraph line takes the id at the end of that line. Anything
    /// else, such as a closing fence, a table row, a list or a hard break, takes it on its own line
    /// after a blank one, because a table row or a list item would absorb the line above it.
    fn answer_place(&self, last: usize) -> Place {
        if self.outline.kind(last) == LineKind::Text && !self.is_hard_break(last) {
            Place::LineEnd(last)
        } else {
            let end = self.outline.entry(last).map_or(last, |entry| entry.end);
            Place::OwnBlock(end)
        }
    }

    fn insertion(&self, place: Place) -> Insertion {
        match place {
            Place::LineEnd(line) => Insertion {
                offset: self.lines.content(line).end,
                before: " ".to_string(),
                after: String::new(),
            },
            Place::OwnLine(line) | Place::OwnBlock(line) => {
                let blank = matches!(place, Place::OwnBlock(_));
                let ending = self.lines.ending(line, self.source);
                if ending.is_empty() {
                    let before = if blank { "\n\n" } else { "\n" };
                    Insertion {
                        offset: self.lines.content(line).end,
                        before: before.to_string(),
                        after: String::new(),
                    }
                } else {
                    // An id line next to a following block needs a blank line of its own, or the
                    // two would become one block and the note's structure would change.
                    let after = if self.separates(line) {
                        format!("{ending}{ending}")
                    } else {
                        ending.to_string()
                    };
                    Insertion {
                        offset: self.lines.next(line),
                        before: if blank {
                            ending.to_string()
                        } else {
                            String::new()
                        },
                        after,
                    }
                }
            }
        }
    }

    /// Whether the id line inserted after `line` needs a blank line before the block that used to
    /// follow `line`.
    ///
    /// Without one, the id line joins that block: a paragraph swallows it, an indented code block
    /// or a table stops being one, and a setext heading takes the id as part of its text. The
    /// exception is an id line written inside a paragraph, after a hard break: there the paragraph
    /// continues on purpose and a blank line would split it.
    fn separates(&self, line: usize) -> bool {
        let next = line + 1;
        if next >= self.lines.len() || self.is_blank(next) {
            return false;
        }
        !self
            .outline
            .entry(line)
            .is_some_and(|entry| entry.end > line)
    }

    /// A card is dropped when a card boundary or an id would split an inline literal, and when its
    /// id would land inside code: writing there would corrupt the note.
    fn block(
        &self,
        id: Option<String>,
        place: Place,
        lines: Range<usize>,
        cards: Vec<Card>,
    ) -> Option<Found> {
        if self.splits_literal(&lines) {
            return None;
        }
        let insert = self.insertion(place);
        if id.is_none() && !self.insertion_safe(insert.offset) {
            return None;
        }
        let mut cards = cards;
        for card in &mut cards {
            card.id = id.clone();
        }
        Some(Found {
            id,
            insert,
            seed: self.seed(&lines),
            cards,
        })
    }

    /// Whether an inline code span or formula that wraps lines starts before `range` and ends
    /// inside it, or starts inside it and ends after. A literal the card wholly contains is fine:
    /// its answer renders as the note does, and the id goes outside it.
    fn splits_literal(&self, range: &Range<usize>) -> bool {
        let last = range.end.saturating_sub(1);
        self.outline.literals().iter().any(|span| {
            let start = self.lines.line_of(span.start);
            let end = self.lines.line_of(span.end.saturating_sub(1));
            start != end
                && ((start < range.start && end >= range.start) || (start <= last && end > last))
        })
    }

    /// Whether an id may be written at `offset` without splitting code, HTML or frontmatter.
    fn insertion_safe(&self, offset: usize) -> bool {
        !self
            .outline
            .excluded()
            .iter()
            .chain(self.outline.literals().iter())
            .any(|span| span.start < offset && offset < span.end)
    }

    fn seed(&self, lines: &Range<usize>) -> String {
        let mut seed = self.note.as_str().to_string();
        for index in lines.clone() {
            seed.push('\u{1}');
            seed.push_str(self.view(index).text(self.source).trim());
        }
        seed
    }

    fn card(&self, kind: CardKind, front: String, back: String, lines: Range<usize>) -> Card {
        Card {
            id: None,
            note: self.note.clone(),
            kind,
            front,
            back,
            lines,
            cloze: None,
            cloze_hash: None,
            reversed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(lines: Range<usize>, id: Option<&str>, offset: usize) -> Found {
        Found {
            id: id.map(str::to_string),
            insert: Insertion {
                offset,
                before: " ".to_string(),
                after: String::new(),
            },
            seed: String::new(),
            cards: vec![Card {
                id: None,
                note: VaultPath::new("Notes/Test.md").expect("the test path is valid"),
                kind: CardKind::Line,
                front: String::new(),
                back: String::new(),
                lines,
                cloze: None,
                cloze_hash: None,
                reversed: false,
            }],
        }
    }

    #[test]
    fn keeps_the_first_card_written_for_an_id() {
        let blocks = vec![
            found(2..3, Some("c-1f2e"), 10),
            found(4..5, Some("c-1f2e"), 20),
        ];
        let (kept, duplicates) = resolve(blocks);

        assert_eq!(duplicates, ["c-1f2e"]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].cards[0].lines, 2..3);
    }

    #[test]
    fn keeps_one_card_per_insertion_point() {
        let blocks = vec![found(2..3, None, 10), found(4..5, None, 10)];
        let (kept, duplicates) = resolve(blocks);

        assert!(duplicates.is_empty());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].cards[0].lines, 4..5);
    }

    #[test]
    fn keeps_cards_that_do_not_compete() {
        let blocks = vec![found(2..3, Some("c-1f2e"), 10), found(4..5, None, 20)];
        let (kept, duplicates) = resolve(blocks);

        assert!(duplicates.is_empty());
        assert_eq!(kept.len(), 2);
    }
}
