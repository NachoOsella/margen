//! Markdown for Margen: CommonMark and GFM plus the extensions the vault uses, parsed into a
//! document model that does not depend on how a view draws it.
//!
//! The parse keeps Markdown as the only stored format. Nothing here writes notes: the caller owns
//! the source, and every block reports the byte range it came from.
//!
//! ```
//! use core_markdown::{headings, outgoing_links, parse, tags};
//!
//! let source = "# Title\n\nSee [[Other note]] and #status/draft.\n";
//! let document = parse(source);
//!
//! assert_eq!(headings(&document)[0].text(), "Title");
//! assert_eq!(outgoing_links(&document), ["Other note"]);
//! assert_eq!(tags(&document), ["status/draft"]);
//! ```
//!
//! What the parser understands beyond CommonMark:
//!
//! - GFM tables, task items, strikethrough and footnotes.
//! - Frontmatter in a leading `---` block, exposed as ordered properties.
//! - Wikilinks `[[note]]`, `[[note#heading]]`, `[[note|alias]]` and embeds `![[note]]`, each with
//!   the byte span of the construct in the source.
//! - Tags `#tag` and `#tag/sub` in text, but not in code, math or URLs.
//! - Callouts `> [!note] title`, with the `+` and `-` fold markers.
//! - Formulas `$...$` and `$$...$$`, kept verbatim as math inlines.
//!
//! Cloze is not modelled yet; the study features that need it are P1 in the PRD.

mod frontmatter;
mod highlight;
mod math;
mod model;
mod parse;
mod properties;
mod tags;
mod text;
mod walk;
mod wikilink;

pub use highlight::{CodeToken, TokenKind, highlight_code};
pub use math::format_math;
pub use model::*;
pub use properties::{
    EditError, PropertyKind, can_edit_properties, convert_property, remove_property,
    rename_property, set_property, value_from_text,
};
pub use text::{char_count, inlines_text, slugify, word_count};

/// Parse a note into frontmatter properties and blocks.
pub fn parse(source: &str) -> crate::Document {
    parse::document(source)
}

/// Targets of the wikilinks and embeds in the note body, in document order, without duplicates.
///
/// Targets are as written: `[[Pitches/Example|the pitch]]` yields `Pitches/Example`, and
/// `[[#heading]]` yields nothing because it points inside the same note. Markdown links are not
/// returned; they carry URLs, not vault targets.
pub fn outgoing_links(document: &crate::Document) -> Vec<&str> {
    let mut links = Vec::new();
    for inline in walk::inlines(document) {
        if let crate::Inline::WikiLink { target, .. } = inline
            && !target.is_empty()
            && !links.contains(&target.as_str())
        {
            links.push(target.as_str());
        }
    }
    links
}

/// Tags in the note body, in document order, without duplicates and without the leading `#`.
///
/// Tag identity is case-insensitive, as in Obsidian: `#Draft` and `#draft` count once and the
/// first spelling is kept. Tags in frontmatter are properties, not body tags; read
/// `document.properties` for those.
pub fn tags(document: &crate::Document) -> Vec<&str> {
    let mut tags = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for inline in walk::inlines(document) {
        if let crate::Inline::Tag { name } = inline
            && seen.insert(name.to_lowercase())
        {
            tags.push(name.as_str());
        }
    }
    tags
}

/// Every `[[wikilink]]` and `![[embed]]` in the note, with its exact source span.
///
/// Frontmatter values come first, in property order and only from values (never keys or comments),
/// then the body in document order. Unlike [`outgoing_links`], occurrences keep duplicates, the
/// alias and where the construct sits in the source, which is what a backlink panel needs to
/// highlight each mention.
pub fn link_occurrences(document: &crate::Document) -> Vec<crate::LinkOccurrence> {
    let mut occurrences = document.frontmatter_links.clone();
    for inline in walk::inlines(document) {
        if let crate::Inline::WikiLink {
            target,
            heading,
            alias,
            embed,
            span,
        } = inline
        {
            occurrences.push(crate::LinkOccurrence {
                target: target.clone(),
                heading: heading.clone(),
                alias: alias.clone(),
                embed: *embed,
                span: span.clone(),
                style: None,
            });
        }
    }
    occurrences
}

/// Headings with the source offset of their block, in document order, nested ones included.
///
/// The reading view keys a heading by its id, or by this offset when the id is empty.
pub fn heading_blocks(document: &crate::Document) -> Vec<(&crate::Heading, usize)> {
    let mut headings = Vec::new();
    walk::visit_blocks(&document.blocks, &mut |block| {
        if let crate::BlockKind::Heading(heading) = &block.kind {
            headings.push((heading, block.span.start));
        }
    });
    headings
}

/// Headings in document order, including headings inside quotes, callouts and list items.
pub fn headings(document: &crate::Document) -> Vec<&crate::Heading> {
    let mut headings = Vec::new();
    walk::visit_blocks(&document.blocks, &mut |block| {
        if let crate::BlockKind::Heading(heading) = &block.kind {
            headings.push(heading);
        }
    });
    headings
}
