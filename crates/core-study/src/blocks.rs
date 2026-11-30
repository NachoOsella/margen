//! What each line of a note is, and where its code, formulas and ids sit.
//!
//! The parser reports byte spans for blocks and for inline code and math, so this module only maps
//! them onto lines. Card extraction then reads and writes ids only where the parse says the bytes
//! are text, never inside a fence, an indented code block, an HTML block or a formula.

use std::ops::Range;

use core_markdown::{Block, BlockKind, Document, Inline};

use crate::id::trailing_id;
use crate::line::{LineKind, Lines};

/// How deep a list, quote or callout may nest before the walk gives up, so a pathological note
/// cannot exhaust the stack.
const MAX_DEPTH: usize = 32;

/// The block that owns a line, as line bounds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) start: usize,
    /// The last line of the block, inclusive.
    pub(crate) end: usize,
    pub(crate) kind: LineKind,
    /// Whether the block sits directly in the note. A heading card only comes from a top-level
    /// heading, so a heading inside a list or a quote is content rather than a section.
    pub(crate) top: bool,
}

/// The line map of a note: what each line is, its innermost block, its masked spans and its id.
pub(crate) struct Outline {
    kinds: Vec<LineKind>,
    /// The innermost block that owns each line.
    owner: Vec<Option<usize>>,
    entries: Vec<Entry>,
    /// Inline code and formulas in each line, in source order.
    masked: Vec<Vec<Range<usize>>>,
    /// Spans an id must never break: code blocks, HTML blocks and frontmatter.
    excluded: Vec<Range<usize>>,
    /// Inline code and formula spans, in document order.
    literals: Vec<Range<usize>>,
    ids: Vec<Option<String>>,
}

impl Outline {
    pub(crate) fn new(source: &str, document: &Document, lines: &Lines) -> Self {
        let mut outline = Self {
            kinds: vec![LineKind::Text; lines.len()],
            owner: vec![None; lines.len()],
            entries: Vec::new(),
            masked: vec![Vec::new(); lines.len()],
            excluded: Vec::new(),
            literals: Vec::new(),
            ids: vec![None; lines.len()],
        };
        if lines.is_empty() {
            return outline;
        }
        if let Some(frontmatter) = &document.frontmatter {
            outline.excluded.push(frontmatter.clone());
            outline.add(
                lines,
                frontmatter.clone(),
                LineKind::Opaque,
                LineKind::Opaque,
                true,
            );
        }
        outline.visit(lines, &document.blocks, 0, false, true);
        for span in &document.verbatim {
            outline.literals.push(span.clone());
            outline.mask(lines, span.clone());
        }
        // Code, HTML and tables hold text, not cards: their lines never carry a card id, and an id
        // inside inline code or a formula is that code, not an id.
        for index in 0..lines.len() {
            if outline.kinds[index] == LineKind::Opaque {
                continue;
            }
            let content = lines.content(index);
            let Some((at, id)) = trailing_id(&source[content.clone()]) else {
                continue;
            };
            if !outline.masked_at(index, content.start + at) {
                outline.ids[index] = Some(id.to_string());
            }
        }
        outline
    }

    pub(crate) fn kind(&self, line: usize) -> LineKind {
        self.kinds[line]
    }

    /// The innermost block that owns `line`, which is how the line formats find block bounds.
    pub(crate) fn entry(&self, line: usize) -> Option<Entry> {
        self.owner
            .get(line)
            .copied()
            .flatten()
            .map(|index| self.entries[index])
    }

    pub(crate) fn masked(&self, line: usize) -> &[Range<usize>] {
        &self.masked[line]
    }

    /// Whether the byte at `offset` of `line` is inside inline code or a formula.
    pub(crate) fn masked_at(&self, line: usize, offset: usize) -> bool {
        self.masked[line]
            .iter()
            .any(|mask| mask.start <= offset && offset < mask.end)
    }

    /// Spans an id must not be written into: code blocks, HTML blocks and frontmatter.
    pub(crate) fn excluded(&self) -> &[Range<usize>] {
        &self.excluded
    }

    /// Inline code and formula spans, in document order.
    pub(crate) fn literals(&self) -> &[Range<usize>] {
        &self.literals
    }

    /// Every id the note carries, in line order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.ids.iter().filter_map(|id| id.as_deref())
    }

    fn visit(&mut self, lines: &Lines, blocks: &[Block], depth: usize, in_list: bool, top: bool) {
        if depth > MAX_DEPTH {
            return;
        }
        for block in blocks {
            match &block.kind {
                BlockKind::CodeBlock(_) | BlockKind::Html(_) => {
                    self.excluded.push(block.span.clone());
                    self.add(
                        lines,
                        block.span.clone(),
                        LineKind::Opaque,
                        LineKind::Opaque,
                        top,
                    );
                }
                BlockKind::Table(_) => {
                    self.add(
                        lines,
                        block.span.clone(),
                        LineKind::Opaque,
                        LineKind::Opaque,
                        top,
                    );
                }
                BlockKind::Paragraph(inlines) => {
                    let kind = if is_formula_block(inlines) {
                        LineKind::Opaque
                    } else if in_list {
                        LineKind::ListText
                    } else {
                        LineKind::Text
                    };
                    self.add(lines, block.span.clone(), kind, kind, top);
                }
                BlockKind::Heading(_) => {
                    self.add(
                        lines,
                        block.span.clone(),
                        LineKind::Heading,
                        LineKind::Underline,
                        top,
                    );
                }
                BlockKind::List(list) => {
                    for item in &list.items {
                        self.visit(lines, &item.blocks, depth + 1, true, false);
                    }
                }
                BlockKind::Quote(inner) => self.visit(lines, inner, depth + 1, in_list, false),
                BlockKind::Callout(callout) => {
                    self.visit(lines, &callout.blocks, depth + 1, in_list, false);
                }
                BlockKind::FootnoteDefinition(footnote) => {
                    self.visit(lines, &footnote.blocks, depth + 1, in_list, false);
                }
                _ => {}
            }
        }
    }

    /// Record a block and make it the owner of its lines. Later entries are nested deeper, so they
    /// replace the owner of the lines they share with an outer block.
    fn add(
        &mut self,
        lines: &Lines,
        span: Range<usize>,
        first: LineKind,
        rest: LineKind,
        top: bool,
    ) -> Option<usize> {
        if span.start >= span.end {
            return None;
        }
        let start = lines.line_of(span.start);
        let end = lines.line_of(span.end - 1);
        let index = self.entries.len();
        self.entries.push(Entry {
            start,
            end,
            kind: first,
            top,
        });
        for line in start..=end {
            self.owner[line] = Some(index);
            self.kinds[line] = if line == start { first } else { rest };
        }
        Some(index)
    }

    /// Subtract a code or formula span from the visible part of each line it covers.
    fn mask(&mut self, lines: &Lines, span: Range<usize>) {
        if span.start >= span.end {
            return;
        }
        let first = lines.line_of(span.start);
        let last = lines.line_of(span.end - 1);
        for line in first..=last {
            let content = lines.content(line);
            let start = span.start.max(content.start);
            let end = span.end.min(content.end);
            if start < end {
                self.masked[line].push(start..end);
            }
        }
    }
}

/// Whether the paragraph is a display formula on its own rather than text around an inline one.
/// Its lines cannot be card text: a card id appended inside a multi-line formula would break it.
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
