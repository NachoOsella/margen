//! Traversal helpers shared by the document queries.

use crate::model::{Block, BlockKind, Document, Inline};

/// Visit every block, depth first, including blocks nested in lists, quotes and callouts.
pub(crate) fn visit_blocks<'a>(blocks: &'a [Block], visit: &mut impl FnMut(&'a Block)) {
    for block in blocks {
        visit(block);
        match &block.kind {
            BlockKind::List(list) => {
                for item in &list.items {
                    visit_blocks(&item.blocks, visit);
                }
            }
            BlockKind::Quote(inner) => visit_blocks(inner, visit),
            BlockKind::Callout(callout) => visit_blocks(&callout.blocks, visit),
            BlockKind::FootnoteDefinition(footnote) => visit_blocks(&footnote.blocks, visit),
            _ => {}
        }
    }
}

/// Visit every inline list a block owns, table cells included.
pub(crate) fn visit_inline_lists<'a>(blocks: &'a [Block], visit: &mut impl FnMut(&'a [Inline])) {
    visit_blocks(blocks, &mut |block| match &block.kind {
        BlockKind::Heading(heading) => visit(&heading.inlines),
        BlockKind::Paragraph(inlines) => visit(inlines),
        BlockKind::Callout(callout) => visit(&callout.title),
        BlockKind::Table(table) => {
            for cell in &table.header {
                visit(cell);
            }
            for row in &table.rows {
                for cell in row {
                    visit(cell);
                }
            }
        }
        _ => {}
    });
}

/// Visit every inline, recursing into emphasis, links and other wrappers.
pub(crate) fn visit_inlines<'a>(inlines: &'a [Inline], visit: &mut impl FnMut(&'a Inline)) {
    for inline in inlines {
        visit(inline);
        match inline {
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strike(children)
            | Inline::Highlight(children)
            | Inline::Underline(children) => {
                visit_inlines(children, visit);
            }
            Inline::Link { children, .. } => visit_inlines(children, visit),
            _ => {}
        }
    }
}

/// Every inline in the document, flattened in document order.
pub(crate) fn inlines(document: &Document) -> Vec<&Inline> {
    let mut found = Vec::new();
    visit_inline_lists(&document.blocks, &mut |inlines| {
        visit_inlines(inlines, &mut |inline| found.push(inline));
    });
    found
}
