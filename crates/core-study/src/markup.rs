//! Where the card syntax lives in the source.
//!
//! `core-markdown` reports the text of an inline code span or a formula but not its span, so these
//! helpers locate it verbatim and widen it over its delimiters. Everything here works on byte
//! ranges of the note the caller passed to [`crate::extract`].

use std::ops::Range;

use core_markdown::{Block, BlockKind, Inline};

use crate::line::LineView;

/// How deep a list, quote or callout may nest before the walk gives up, so a pathological note
/// cannot exhaust the stack.
const MAX_DEPTH: usize = 32;

/// Every block, depth first, including the ones inside lists, quotes, callouts and footnotes.
pub(crate) fn collect_blocks<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for block in blocks {
        out.push(block);
        match &block.kind {
            BlockKind::List(list) => {
                for item in &list.items {
                    collect_blocks(&item.blocks, out, depth + 1);
                }
            }
            BlockKind::Quote(inner) => collect_blocks(inner, out, depth + 1),
            BlockKind::Callout(callout) => collect_blocks(&callout.blocks, out, depth + 1),
            BlockKind::FootnoteDefinition(footnote) => {
                collect_blocks(&footnote.blocks, out, depth + 1);
            }
            _ => {}
        }
    }
}

/// Inline code and math, in document order, with the text the parser reported.
pub(crate) struct Literal {
    pub(crate) text: String,
    /// `None` for inline code, `Some(display)` for a formula.
    pub(crate) display: Option<bool>,
}

pub(crate) fn collect_literals(inlines: &[Inline], out: &mut Vec<Literal>) {
    for inline in inlines {
        match inline {
            Inline::Code(text) => out.push(Literal {
                text: text.clone(),
                display: None,
            }),
            Inline::Math { text, display } => out.push(Literal {
                text: text.clone(),
                display: Some(*display),
            }),
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Strike(children) => {
                collect_literals(children, out);
            }
            Inline::Link { children, .. } => collect_literals(children, out),
            _ => {}
        }
    }
}

/// A code span with its backtick runs, which the parser leaves out of the reported text.
pub(crate) fn widen_code(source: &str, start: usize, stop: usize) -> Range<usize> {
    let left = source[..start]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'`')
        .count();
    let right = source[stop..]
        .bytes()
        .take_while(|byte| *byte == b'`')
        .count();
    start - left..stop + right
}

/// A formula with its `$` or `$$` fences.
pub(crate) fn widen_math(source: &str, start: usize, stop: usize, display: bool) -> Range<usize> {
    let limit = if display { 2 } else { 1 };
    let left = source[..start]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'$')
        .take(limit)
        .count();
    let right = source[stop..]
        .bytes()
        .take_while(|byte| *byte == b'$')
        .take(limit)
        .count();
    start - left..stop + right
}

/// The content ranges of the `==blanks==` on a line, in order. Unclosed and empty blanks are not
/// clozes, so `a == b` and `====` produce none.
pub(crate) fn cloze_spans(source: &str, view: &LineView) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut open: Option<usize> = None;
    for segment in &view.visible {
        let text = &source[segment.clone()];
        let mut offset = 0;
        while let Some(found) = text[offset..].find("==") {
            let at = offset + found;
            let absolute = segment.start + at;
            match open.take() {
                Some(start) if absolute > start => spans.push(start..absolute),
                Some(_) => {}
                None => open = Some(absolute + 2),
            }
            offset = at + 2;
        }
    }
    spans
}

/// The line with the markers of its blanks removed, and one blank replaced by `[...]` when
/// `blank` is set. Inline code and other Markdown are kept as written.
pub(crate) fn render_cloze(
    source: &str,
    content: &Range<usize>,
    spans: &[Range<usize>],
    blank: Option<usize>,
) -> String {
    let mut text = String::new();
    let mut cursor = content.start;
    for (position, span) in spans.iter().enumerate() {
        text.push_str(&source[cursor..span.start - 2]);
        if blank == Some(position) {
            text.push_str("[...]");
        } else {
            text.push_str(&source[span.clone()]);
        }
        cursor = span.end + 2;
    }
    text.push_str(&source[cursor..content.end]);
    text.trim().to_string()
}
