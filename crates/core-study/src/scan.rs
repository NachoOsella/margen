//! Find the card blocks a note holds.
//!
//! A block is the smallest group of lines that shares one id: a single line for the line, reversed
//! and cloze formats, the question and answer lines of a multiline card, and a heading with its
//! section in a `#flashcards` note. Every card of a block reports the same id, which is written once
//! on the line that marks the block.

use std::ops::Range;

use core_markdown::{BlockKind, Document, Inline};
use core_vault::VaultPath;

use crate::card::{Card, CardKind};
use crate::id::trailing_id;
use crate::line::{LineView, Lines};
use crate::markup::{
    cloze_spans, collect_blocks, collect_literals, render_cloze, widen_code, widen_math,
};

/// One card block, with the cards it produces.
pub(crate) struct Found {
    /// The id written on the block, without `^`.
    pub(crate) id: Option<String>,
    /// Where a missing id goes: the end of the block's marker line.
    pub(crate) insert_at: usize,
    /// Text that seeds a generated id.
    pub(crate) seed: String,
    pub(crate) cards: Vec<Card>,
}

/// The card blocks of `source`, in document order.
pub(crate) fn scan(source: &str, note: &VaultPath) -> Vec<Found> {
    let document = core_markdown::parse(source);
    let mut context = Context::new(source, note);
    context.mark_blocks(&document);
    match flashcards_tags(&document) {
        Some(tags) => context.heading_blocks(&document, &tags),
        None => context.line_blocks(),
    }
}

/// The tags that turn a note into heading cards, with their `#`, or `None` for a normal note.
fn flashcards_tags(document: &Document) -> Option<Vec<String>> {
    let tags: Vec<String> = core_markdown::tags(document)
        .into_iter()
        .filter(|tag| {
            let tag = tag.to_ascii_lowercase();
            tag == "flashcards" || tag.starts_with("flashcards/")
        })
        .map(|tag| format!("#{tag}"))
        .collect();
    (!tags.is_empty()).then_some(tags)
}

/// Whether the paragraph is a display formula on its own rather than text around an inline one.
fn is_formula_block(inlines: &[Inline]) -> bool {
    let mut math = false;
    for inline in inlines {
        match inline {
            Inline::Math { display: true, .. } => math = true,
            Inline::SoftBreak | Inline::LineBreak => {}
            _ => return false,
        }
    }
    math
}

struct Context<'a> {
    source: &'a str,
    note: &'a VaultPath,
    lines: Lines,
    /// Lines that cannot hold card syntax.
    blocked: Vec<bool>,
    /// Lines that start a heading, which ends a section and a multiline card.
    headings: Vec<bool>,
    /// Inline code and math in each line, as source ranges, in document order.
    masked: Vec<Vec<Range<usize>>>,
}

impl<'a> Context<'a> {
    fn new(source: &'a str, note: &'a VaultPath) -> Self {
        let lines = Lines::new(source);
        let blocked = vec![false; lines.len()];
        let headings = vec![false; lines.len()];
        let masked = vec![Vec::new(); lines.len()];
        Self {
            source,
            note,
            lines,
            blocked,
            headings,
            masked,
        }
    }

    /// Block the lines that hold code, HTML, tables, formulas and headings, and mask the inline
    /// code and math of the blocks that stay.
    fn mark_blocks(&mut self, document: &Document) {
        if self.lines.is_empty() {
            return;
        }
        if let Some(frontmatter) = &document.frontmatter {
            self.block_span(frontmatter.clone());
        }
        let mut blocks = Vec::new();
        collect_blocks(&document.blocks, &mut blocks, 0);
        for block in blocks {
            match &block.kind {
                BlockKind::CodeBlock(_) | BlockKind::Html(_) | BlockKind::Table(_) => {
                    self.block_span(block.span.clone());
                }
                BlockKind::Heading(_) => {
                    self.headings[self.lines.line_of(block.span.start)] = true;
                    self.block_span(block.span.clone());
                }
                BlockKind::Paragraph(inlines) => {
                    if is_formula_block(inlines) {
                        self.block_span(block.span.clone());
                    } else {
                        self.mark_inlines(&block.span, inlines);
                    }
                }
                _ => {}
            }
        }
    }

    fn block_span(&mut self, span: Range<usize>) {
        if span.start >= span.end {
            return;
        }
        let first = self.lines.line_of(span.start);
        let last = self.lines.line_of(span.end - 1);
        for line in first..=last {
            self.blocked[line] = true;
        }
    }

    /// Mask the code and math of a block. The parser reports their text but not their span, so
    /// locate each one verbatim, in document order, and widen it over its delimiters.
    fn mark_inlines(&mut self, span: &Range<usize>, inlines: &[Inline]) {
        let mut literals = Vec::new();
        collect_literals(inlines, &mut literals);
        let end = span.end.min(self.source.len());
        let mut cursor = span.start;
        for literal in literals {
            let Some(found) = self
                .source
                .get(cursor..end)
                .and_then(|hay| hay.find(&literal.text))
            else {
                continue;
            };
            let start = cursor + found;
            let stop = start + literal.text.len();
            let masked = match literal.display {
                Some(display) => widen_math(self.source, start, stop, display),
                None => widen_code(self.source, start, stop),
            };
            self.mask(masked);
            cursor = stop;
        }
    }

    fn mask(&mut self, range: Range<usize>) {
        if range.start >= range.end {
            return;
        }
        let first = self.lines.line_of(range.start);
        let last = self.lines.line_of(range.end - 1);
        for line in first..=last {
            let content = self.lines.content(line);
            let start = range.start.max(content.start);
            let end = range.end.min(content.end);
            if start < end {
                self.masked[line].push(start..end);
            }
        }
    }

    fn view(&self, index: usize) -> LineView {
        let content = self.lines.content(index);
        let text = &self.source[content.clone()];
        let (range, id) = match trailing_id(text) {
            Some((at, id)) => (content.start..content.start + at, Some(id.to_string())),
            None => (content, None),
        };
        let mut visible = Vec::new();
        let mut cursor = range.start;
        for mask in &self.masked[index] {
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
            blocked: self.blocked[index],
            id,
        }
    }

    /// A card block. `marker` is the line that carries the id: the card's only line, the `?` of a
    /// multiline card or the heading of a heading card. Never a line inside a code block, because
    /// an id after a closing fence would stop the fence from closing the block.
    fn found(
        &self,
        id: Option<String>,
        marker: usize,
        lines: Range<usize>,
        mut cards: Vec<Card>,
    ) -> Found {
        let insert_at = self.lines.content(marker).end;
        for card in &mut cards {
            card.id = id.clone();
        }
        Found {
            id,
            insert_at,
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

    fn card(
        &self,
        kind: CardKind,
        front: String,
        back: String,
        lines: Range<usize>,
        cloze: Option<usize>,
        reversed: bool,
    ) -> Card {
        Card {
            id: None,
            note: self.note.clone(),
            kind,
            front,
            back,
            lines,
            cloze,
            reversed,
        }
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
            if view.blocked || view.is_blank(self.source) {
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
            None,
            false,
        )];
        Some(self.found(view.id.clone(), index, lines, cards))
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
        let cards = vec![
            self.card(
                CardKind::Reversed,
                left.to_string(),
                right.to_string(),
                lines.clone(),
                None,
                false,
            ),
            self.card(
                CardKind::Reversed,
                right.to_string(),
                left.to_string(),
                lines.clone(),
                None,
                true,
            ),
        ];
        Some(self.found(view.id.clone(), index, lines, cards))
    }

    /// A line holding only `?`, outside code.
    fn is_marker(&self, index: usize) -> bool {
        !self.blocked[index] && self.view(index).visible_text(self.source).trim() == "?"
    }

    /// A multiline card takes the lines above the `?` as its question and the lines below as its
    /// answer, up to the next blank line, heading or `?`. Code and formulas are answer content, not
    /// barriers, but a `?` inside them is not a marker.
    fn multiline(&self, index: usize, consumed: &[bool]) -> Option<Found> {
        let mut start = index;
        while start > 0 {
            let previous = start - 1;
            if consumed[previous] || self.headings[previous] {
                break;
            }
            if self.view(previous).is_blank(self.source) || self.is_marker(previous) {
                break;
            }
            start = previous;
        }
        let mut end = index + 1;
        while end < self.lines.len() {
            if self.headings[end] {
                break;
            }
            if self.view(end).is_blank(self.source) || self.is_marker(end) {
                break;
            }
            end += 1;
        }
        if start == index || end == index + 1 {
            return None;
        }
        let front = self.join(start..index);
        let back = self.join(index + 1..end);
        if front.is_empty() || back.is_empty() {
            return None;
        }
        let lines = start..end;
        let id = self.block_id(&lines);
        let cards = vec![self.card(CardKind::Multiline, front, back, lines.clone(), None, false)];
        Some(self.found(id, index, lines, cards))
    }

    fn cloze(&self, index: usize, view: &LineView) -> Option<Found> {
        let spans = cloze_spans(self.source, view);
        if spans.is_empty() {
            return None;
        }
        let lines = index..index + 1;
        let back = render_cloze(self.source, &view.range, &spans, None);
        let cards = spans
            .iter()
            .enumerate()
            .map(|(position, _)| {
                self.card(
                    CardKind::Cloze,
                    render_cloze(self.source, &view.range, &spans, Some(position)),
                    back.clone(),
                    lines.clone(),
                    Some(position),
                    false,
                )
            })
            .collect();
        Some(self.found(view.id.clone(), index, lines, cards))
    }

    /// A note tagged `#flashcards`: every heading is a question and its section the answer. The
    /// tag itself is a declaration, not part of an answer, and a heading with no answer is not a
    /// card.
    fn heading_blocks(&self, document: &Document, tags: &[String]) -> Vec<Found> {
        let headings: Vec<usize> = document
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Heading(_)))
            .map(|block| self.lines.line_of(block.span.start))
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
                .filter(|index| {
                    let text = self.source[self.lines.content(*index)].trim();
                    !tags.iter().any(|tag| text.eq_ignore_ascii_case(tag))
                })
                .collect();
            let Some(first) = section
                .iter()
                .position(|index| !self.view(*index).is_blank(self.source))
            else {
                continue;
            };
            let last = section
                .iter()
                .rposition(|index| !self.view(*index).is_blank(self.source))
                .unwrap_or(first);
            let back = section[first..=last]
                .iter()
                .map(|index| self.view(*index).text(self.source))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            if back.is_empty() {
                continue;
            }
            let lines = line..section[last] + 1;
            let id = self.block_id(&lines);
            let cards = vec![self.card(CardKind::Heading, front, back, lines.clone(), None, false)];
            found.push(self.found(id, line, lines, cards));
        }
        found
    }

    /// The line contents of `lines`, preserving relative indentation and without ids.
    fn join(&self, lines: Range<usize>) -> String {
        let mut text = String::new();
        let mut first = true;
        for index in lines {
            if !first {
                text.push('\n');
            }
            first = false;
            text.push_str(self.view(index).text(self.source));
        }
        text.trim().to_string()
    }

    /// The first id written on any of `lines`, whichever line an older edit put it on.
    fn block_id(&self, lines: &Range<usize>) -> Option<String> {
        lines.clone().find_map(|index| self.view(index).id.clone())
    }
}
