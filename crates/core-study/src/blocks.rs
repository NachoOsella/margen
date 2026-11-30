//! What each line of a note is, and where its code, formulas and ids sit.
//!
//! The parser reports byte spans for blocks and for inline code and math, so this module only maps
//! them onto lines. Card extraction then works on lines without guessing where a fence or a formula
//! starts.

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
}

/// The line map of a note: what each line is, its innermost block, its masked spans and its id.
pub(crate) struct Outline {
    kinds: Vec<LineKind>,
    /// The innermost block that owns each line.
    owner: Vec<Option<usize>>,
    entries: Vec<Entry>,
    /// Inline code and formulas in each line, in source order.
    masked: Vec<Vec<Range<usize>>>,
    ids: Vec<Option<String>>,
}

impl Outline {
    pub(crate) fn new(source: &str, document: &Document, lines: &Lines) -> Self {
        let mut outline = Self {
            kinds: vec![LineKind::Text; lines.len()],
            owner: vec![None; lines.len()],
            entries: Vec::new(),
            masked: vec![Vec::new(); lines.len()],
            ids: vec![None; lines.len()],
        };
        if lines.is_empty() {
            return outline;
        }
        if let Some(frontmatter) = &document.frontmatter {
            outline.add(
                lines,
                frontmatter.clone(),
                LineKind::Opaque,
                LineKind::Opaque,
            );
        }
        outline.visit(lines, &document.blocks, 0, false);
        for span in &document.verbatim {
            outline.mask(lines, span.clone());
        }
        // Code, HTML and tables hold text, not cards: their lines never carry a card id.
        for (index, kind) in outline.kinds.iter().enumerate() {
            if *kind != LineKind::Opaque {
                let content = lines.content(index);
                outline.ids[index] = trailing_id(&source[content]).map(|(_, id)| id.to_string());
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

    /// Every id the note carries, in line order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.ids.iter().filter_map(|id| id.as_deref())
    }

    fn visit(&mut self, lines: &Lines, blocks: &[Block], depth: usize, in_list: bool) {
        if depth > MAX_DEPTH {
            return;
        }
        for block in blocks {
            match &block.kind {
                BlockKind::CodeBlock(_) | BlockKind::Html(_) | BlockKind::Table(_) => {
                    self.add(
                        lines,
                        block.span.clone(),
                        LineKind::Opaque,
                        LineKind::Opaque,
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
                    self.add(lines, block.span.clone(), kind, kind);
                }
                BlockKind::Heading(_) => {
                    self.add(
                        lines,
                        block.span.clone(),
                        LineKind::Heading,
                        LineKind::Underline,
                    );
                }
                BlockKind::List(list) => {
                    for item in &list.items {
                        self.visit(lines, &item.blocks, depth + 1, true);
                    }
                }
                BlockKind::Quote(inner) => self.visit(lines, inner, depth + 1, in_list),
                BlockKind::Callout(callout) => {
                    self.visit(lines, &callout.blocks, depth + 1, in_list);
                }
                BlockKind::FootnoteDefinition(footnote) => {
                    self.visit(lines, &footnote.blocks, depth + 1, in_list);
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
