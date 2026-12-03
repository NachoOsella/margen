//! Text helpers: counts for the status bar, plain text for search snippets, and heading slugs.

use crate::model::{Block, BlockKind, Inline};

/// Words as Obsidian counts them in the status bar: runs of non-whitespace, with each CJK
/// character counting as one word.
pub fn word_count(text: &str) -> usize {
    let mut count = 0;
    let mut in_word = false;
    for character in text.chars() {
        if character.is_whitespace() {
            in_word = false;
        } else if is_cjk(character) {
            count += 1;
            in_word = false;
        } else if !in_word {
            count += 1;
            in_word = true;
        }
    }
    count
}

/// Characters as Obsidian's word-count plugin counts them: the JavaScript `length` of the note
/// text after the frontmatter, so UTF-16 code units (an emoji counts 2), with spaces, every line
/// break and the trailing newline included, and Markdown syntax left in. Line breaks count as
/// stored: a CRLF file reports one more per line than the same note with LF endings.
pub fn char_count(text: &str) -> usize {
    text.encode_utf16().count()
}

fn is_cjk(character: char) -> bool {
    matches!(
        character,
        '\u{3040}'..='\u{30ff}'      // hiragana and katakana
            | '\u{3400}'..='\u{4dbf}'   // CJK unified ideographs extension A
            | '\u{4e00}'..='\u{9fff}'   // CJK unified ideographs
            | '\u{f900}'..='\u{faff}'   // CJK compatibility ideographs
            | '\u{ac00}'..='\u{d7af}'   // hangul syllables
    )
}

/// Inline content with formatting removed.
pub fn inlines_text(inlines: &[Inline]) -> String {
    let mut text = String::new();
    for inline in inlines {
        inline.write_text(&mut text);
    }
    text
}

impl Inline {
    /// This inline with formatting removed.
    pub fn text(&self) -> String {
        let mut text = String::new();
        self.write_text(&mut text);
        text
    }

    /// Append this inline's text to `out`, recursing into children.
    pub fn write_text(&self, out: &mut String) {
        match self {
            Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => out.push_str(text),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strike(children)
            | Inline::Highlight(children)
            | Inline::Underline(children) => {
                for child in children {
                    child.write_text(out);
                }
            }
            Inline::Link { children, .. } => {
                for child in children {
                    child.write_text(out);
                }
            }
            Inline::WikiLink {
                target,
                heading,
                alias,
                ..
            } => match (alias.as_deref(), target.is_empty()) {
                (Some(alias), _) => out.push_str(alias),
                (None, false) => out.push_str(target),
                (None, true) => out.push_str(heading.as_deref().unwrap_or_default()),
            },
            Inline::Tag { name } => {
                out.push('#');
                out.push_str(name);
            }
            Inline::LineBreak | Inline::SoftBreak => out.push('\n'),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::Math { text, .. } => out.push_str(text),
            Inline::FootnoteReference { .. } => {}
        }
    }
}

/// The blocks as plain text, one line per block.
pub(crate) fn blocks_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    write_blocks(blocks, &mut out);
    out.trim_end().to_string()
}

fn write_blocks(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading(heading) => {
                out.push_str(&inlines_text(&heading.inlines));
                out.push('\n');
            }
            BlockKind::Paragraph(inlines) => {
                out.push_str(&inlines_text(inlines));
                out.push('\n');
            }
            BlockKind::List(list) => {
                for item in &list.items {
                    write_blocks(&item.blocks, out);
                }
            }
            BlockKind::Quote(inner) => write_blocks(inner, out),
            BlockKind::Callout(callout) => {
                out.push_str(&inlines_text(&callout.title));
                out.push('\n');
                write_blocks(&callout.blocks, out);
            }
            BlockKind::CodeBlock(code) => {
                out.push_str(&code.text);
                if !code.text.ends_with('\n') {
                    out.push('\n');
                }
            }
            BlockKind::Table(table) => {
                for row in std::iter::once(&table.header).chain(table.rows.iter()) {
                    let cells: Vec<String> = row.iter().map(|cell| inlines_text(cell)).collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
            }
            BlockKind::ThematicBreak => out.push('\n'),
            BlockKind::Html(raw) => {
                out.push_str(raw);
                out.push('\n');
            }
            BlockKind::FootnoteDefinition(footnote) => {
                write_blocks(&footnote.blocks, out);
            }
        }
    }
}

/// A stable anchor for a heading: lowercase ASCII letters and digits, other runs collapsed to one
/// dash. `Writing / Pitches` becomes `writing-pitches`.
pub fn slugify(text: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in text.chars() {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            separator = false;
            slug.extend(character.to_lowercase());
        } else {
            separator = true;
        }
    }
    slug
}
