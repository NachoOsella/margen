//! Find the card blocks a note holds.
//!
//! Like the upstream Spaced Repetition plugin, only a note tagged `#flashcards` (or a nested tag
//! such as `#flashcards/biology`) holds cards. Heading cards are a Margen extension behind
//! `#flashcards/headings`, and they add to the explicit cards instead of replacing them.
//!
//! A block is the group of lines that shares one id: a single line for the line, reversed and cloze
//! formats, the question and answer lines of a multiline card, and a heading with its section. The
//! id is written once per block, either at the end of a line or on a line of its own.

use std::ops::Range;

use core_markdown::{BlockKind, Document};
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

/// The card blocks of a note and every id it already carries.
pub(crate) struct Scan {
    pub(crate) blocks: Vec<Found>,
    /// Ids written in the note, in line order, whether or not they sit on a card.
    pub(crate) ids: Vec<String>,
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
            let name = tag.to_ascii_lowercase();
            if name == "flashcards" || name.starts_with("flashcards/") {
                tags.cards = true;
                tags.labels.push(format!("#{tag}"));
            }
            if name == "flashcards/headings" || name.starts_with("flashcards/headings/") {
                tags.headings = true;
            }
        }
        tags
    }
}

/// The card blocks of `source`, in document order, and every id the note already carries.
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
    let ids = context.outline.ids().map(str::to_string).collect();
    Scan { blocks, ids }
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
            // The id is a separate word, so the text ends at the space before it.
            (_, Some((at, id))) => {
                let end = content.start
                    + self.source[content.start..content.start + at]
                        .trim_end()
                        .len();
                (content.start..end, Some(id.to_string()))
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
        let marker = self.lines.content(index).start + start;
        let marker = marker..marker + 1;
        !self
            .outline
            .masked(index)
            .iter()
            .any(|mask| mask.start < marker.end && mask.end > marker.start)
    }

    /// A line holding nothing but a block id, which is how a card is marked when an inline id
    /// would be unsafe. An id written inside code is code, not an id.
    fn is_id_line(&self, index: usize) -> bool {
        self.outline.kind(index) != LineKind::Opaque && own_line_id(self.line_text(index)).is_some()
    }

    /// A line whose last character is a Markdown hard break, which an id would end.
    fn is_hard_break(&self, index: usize) -> bool {
        let text = self.line_text(index);
        text.ends_with("  ") || text.trim_end().ends_with('\\')
    }

    fn own_line_id(&self, index: usize) -> Option<String> {
        if index >= self.lines.len() {
            return None;
        }
        own_line_id(self.line_text(index)).map(str::to_string)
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
            if !view.kind.is_text() || view.is_blank(self.source) {
                index += 1;
                continue;
            }
            let Some(block) = self.line_block(index, &view, &consumed) else {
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

    fn line_block(&self, index: usize, view: &LineView, consumed: &[bool]) -> Option<Found> {
        if view.first_position(self.source, ":::").is_some() {
            return self.reversed(index, view);
        }
        if view.first_position(self.source, "::").is_some() {
            return self.single(index, view);
        }
        if self.is_marker(index) {
            return self.multiline(index, consumed);
        }
        self.cloze(index, view)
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
        Some(self.found(id, place, lines, cards))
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
        Some(self.found(id, place, lines, cards))
    }

    /// A multiline card takes the lines above the `?` as its question and the blocks below as its
    /// answer, up to the next blank line. Blocks stay whole, so a fenced answer keeps its internal
    /// blank lines.
    fn multiline(&self, index: usize, consumed: &[bool]) -> Option<Found> {
        let mut start = index;
        while start > 0 {
            let previous = start - 1;
            if consumed[previous]
                || self.is_blank(previous)
                || self.is_id_line(previous)
                || self.is_marker(previous)
            {
                break;
            }
            let Some(entry) = self.outline.entry(previous) else {
                break;
            };
            if entry.kind == LineKind::Heading || entry.kind == LineKind::Underline {
                break;
            }
            start = entry.start.min(previous);
        }
        let mut end = index + 1;
        while end < self.lines.len() {
            if self.is_blank(end) || self.is_id_line(end) {
                break;
            }
            let Some(entry) = self.outline.entry(end) else {
                break;
            };
            end = entry.end + 1;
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
            .find(|line| !self.is_underline(*line))?;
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
        Some(self.found(id, place, lines, cards))
    }

    fn cloze(&self, index: usize, view: &LineView) -> Option<Found> {
        let spans = cloze_spans(self.source, view);
        if spans.is_empty() {
            return None;
        }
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
        Some(self.found(id, place, lines, cards))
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
            let front = view
                .text(self.source)
                .trim_start_matches('#')
                .trim()
                .to_string();
            if front.is_empty() {
                continue;
            }
            let section: Vec<usize> = (line + 1..next)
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
            let place = Place::OwnLine(line);
            let id = self.own_line_id(line + 1);
            let cards = vec![self.card(CardKind::Heading, front, back, lines.clone())];
            found.push(self.found(id, place, lines, cards));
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
            Place::OwnBlock(line) => self.own_line_id(line + 2),
        }
    }

    /// An id inside the answer or right after it. The answer can grow below an id, and an id line
    /// written after a table or a list joins that block, so the id is not always at the placement
    /// position.
    fn discover_answer_id(&self, marker: usize, lines: &Range<usize>) -> Option<String> {
        let end = lines.end.min(self.lines.len());
        for line in marker + 1..end {
            if self.is_id_line(line) {
                return self.own_line_id(line);
            }
            if self.outline.kind(line).is_text()
                && let Some(id) = &self.view(line).id
            {
                return Some(id.clone());
            }
        }
        (end..(end + 2).min(self.lines.len())).find_map(|line| self.own_line_id(line))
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
                    Insertion {
                        offset: self.lines.next(line),
                        before: if blank {
                            ending.to_string()
                        } else {
                            String::new()
                        },
                        after: ending.to_string(),
                    }
                }
            }
        }
    }

    fn found(
        &self,
        id: Option<String>,
        place: Place,
        lines: Range<usize>,
        mut cards: Vec<Card>,
    ) -> Found {
        for card in &mut cards {
            card.id = id.clone();
        }
        Found {
            id,
            insert: self.insertion(place),
            seed: self.seed(&lines),
            cards,
        }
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
