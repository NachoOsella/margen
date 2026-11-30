//! The per-note record every index reads.
//!
//! A note is parsed once, here, and the indexes only look at the result. Frontmatter contributes
//! aliases and tags; property values can also carry wikilinks, as `categories: ["[[Pitches]]"]`
//! does in the sample vault, so the raw frontmatter block is scanned for them. Body links come from
//! the parser, which ignores code, math and escaped brackets.

use std::collections::HashSet;
use std::ops::Range;

use core_markdown::{Block, BlockKind, Document, Inline, PropertyValue, parse};
use core_vault::VaultPath;

use crate::fold::fold;
use crate::text::{clip, line_of, line_span, line_starts};

/// Bytes kept from the line around a link in a backlink context.
const CONTEXT_BYTES: usize = 240;

/// A note as the indexes see it: names, structure, links and the text search scans.
#[derive(Debug)]
pub struct Note {
    /// Vault path the note was indexed under.
    pub path: VaultPath,
    /// File name without the `.md` extension.
    pub title: String,
    /// Frontmatter aliases, in file order.
    pub aliases: Vec<String>,
    /// Body and frontmatter tags, without the leading `#`, deduplicated case-insensitively.
    pub tags: Vec<String>,
    /// Headings in document order.
    pub headings: Vec<Heading>,
    /// Wikilinks and embeds in document order.
    pub links: Vec<OutgoingLink>,
    pub(crate) source: String,
    pub(crate) folded: String,
    pub(crate) line_starts: Vec<u32>,
}

impl Note {
    /// Parse `source` and build the record for `path`.
    pub(crate) fn build(path: VaultPath, source: &str) -> Self {
        let document = parse(source);
        let starts = line_starts(source);
        let title = title_of(&path);
        let aliases = aliases(&document);
        let tags = tags(&document);
        let headings = core_markdown::headings(&document)
            .into_iter()
            .map(|heading| Heading {
                level: heading.level,
                text: heading.text(),
                id: heading.id.clone(),
            })
            .collect();

        let mut links = Vec::new();
        if let Some(frontmatter) = &document.frontmatter {
            collect_frontmatter_links(source, frontmatter, &starts, &mut links);
        }
        collect_body_links(source, &document, &starts, &mut links);
        links.sort_by_key(|link| link.line);

        Note {
            path,
            title,
            aliases,
            tags,
            headings,
            links,
            folded: fold(source),
            line_starts: starts,
            source: source.to_string(),
        }
    }

    /// The source the note was indexed from.
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// A heading and the anchor id derived from its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// `1` for `#`, up to `6`.
    pub level: u8,
    pub text: String,
    /// Slug the reading view uses as an anchor.
    pub id: String,
}

/// One wikilink or embed, located in the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingLink {
    /// Target as written, without its heading and alias.
    pub target: String,
    /// 1-based line the link sits on.
    pub line: usize,
    /// That line, trimmed and clipped around the link.
    pub context: String,
}

/// Title from the file name, as inline titles show it.
fn title_of(path: &VaultPath) -> String {
    let name = path.file_name();
    if !path.is_markdown() {
        return name.to_string();
    }
    name[..name.len() - 3].to_string()
}

fn aliases(document: &Document) -> Vec<String> {
    let mut aliases = Vec::new();
    for key in ["aliases", "alias"] {
        for value in property_strings(document, key) {
            for alias in value.split(',') {
                let alias = alias.trim();
                if !alias.is_empty() {
                    aliases.push(alias.to_string());
                }
            }
        }
    }
    dedupe(&mut aliases);
    aliases
}

fn tags(document: &Document) -> Vec<String> {
    let mut tags: Vec<String> = core_markdown::tags(document)
        .into_iter()
        .map(str::to_string)
        .collect();
    for key in ["tags", "tag"] {
        for value in property_strings(document, key) {
            for part in value.split([',', ' ', '\t']) {
                let name = part.trim().trim_start_matches('#').trim();
                if !name.is_empty() {
                    tags.push(name.to_string());
                }
            }
        }
    }
    dedupe(&mut tags);
    tags
}

fn property_strings(document: &Document, key: &str) -> Vec<String> {
    match document.property(key) {
        Some(PropertyValue::List(items)) => items.clone(),
        Some(value) => vec![value.text()],
        None => Vec::new(),
    }
}

fn dedupe(values: &mut Vec<String>) {
    let mut seen = HashSet::new();
    values.retain(|value| seen.insert(fold(value)));
}

/// Inline runs of one block, with the block's source span.
struct InlineGroup<'a> {
    span: Range<usize>,
    inlines: Vec<&'a Inline>,
}

fn collect_groups<'a>(block: &'a Block, groups: &mut Vec<InlineGroup<'a>>) {
    match &block.kind {
        BlockKind::Heading(heading) => groups.push(InlineGroup {
            span: block.span.clone(),
            inlines: heading.inlines.iter().collect(),
        }),
        BlockKind::Paragraph(inlines) => groups.push(InlineGroup {
            span: block.span.clone(),
            inlines: inlines.iter().collect(),
        }),
        BlockKind::Table(table) => {
            let mut inlines = Vec::new();
            for cell in &table.header {
                inlines.extend(cell.iter());
            }
            for row in &table.rows {
                for cell in row {
                    inlines.extend(cell.iter());
                }
            }
            groups.push(InlineGroup {
                span: block.span.clone(),
                inlines,
            });
        }
        BlockKind::Callout(callout) => {
            groups.push(InlineGroup {
                span: block.span.clone(),
                inlines: callout.title.iter().collect(),
            });
            for inner in &callout.blocks {
                collect_groups(inner, groups);
            }
        }
        BlockKind::Quote(blocks) => {
            for inner in blocks {
                collect_groups(inner, groups);
            }
        }
        BlockKind::List(list) => {
            for item in &list.items {
                for inner in &item.blocks {
                    collect_groups(inner, groups);
                }
            }
        }
        BlockKind::FootnoteDefinition(definition) => {
            for inner in &definition.blocks {
                collect_groups(inner, groups);
            }
        }
        BlockKind::CodeBlock(_) | BlockKind::ThematicBreak | BlockKind::Html(_) => {}
    }
}

fn collect_body_links(
    source: &str,
    document: &Document,
    starts: &[u32],
    links: &mut Vec<OutgoingLink>,
) {
    let mut groups = Vec::new();
    for block in &document.blocks {
        collect_groups(block, &mut groups);
    }
    for group in groups {
        let Some(slice) = source.get(group.span.clone()) else {
            continue;
        };
        let mut cursor = 0;
        for inline in group.inlines {
            let Inline::WikiLink { target, .. } = inline else {
                continue;
            };
            let target = target.trim();
            if target.is_empty() {
                continue;
            }
            let needle = format!("[[{target}");
            let offset = match slice.get(cursor..).and_then(|rest| rest.find(&needle)) {
                Some(found) => {
                    let offset = group.span.start + cursor + found;
                    cursor += found + needle.len();
                    offset
                }
                None => group.span.start,
            };
            links.push(link_at(source, starts, offset, target));
        }
    }
}

fn collect_frontmatter_links(
    source: &str,
    span: &Range<usize>,
    starts: &[u32],
    links: &mut Vec<OutgoingLink>,
) {
    let Some(frontmatter) = source.get(span.clone()) else {
        return;
    };
    let mut cursor = 0;
    while let Some(open) = frontmatter[cursor..].find("[[") {
        let open = cursor + open;
        let Some(close) = frontmatter[open + 2..].find("]]") else {
            break;
        };
        let inner = &frontmatter[open + 2..open + 2 + close];
        let target = inner
            .split(['|', '#'])
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches('\\');
        if !target.is_empty() {
            links.push(link_at(source, starts, span.start + open, target));
        }
        cursor = open + 2 + close + 2;
    }
}

fn link_at(source: &str, starts: &[u32], offset: usize, target: &str) -> OutgoingLink {
    let line = line_of(starts, offset);
    let span = line_span(source, starts, line);
    let line_text = source.get(span.clone()).unwrap_or_default();
    let focus = offset.saturating_sub(span.start);
    OutgoingLink {
        target: target.to_string(),
        line,
        context: clip(line_text, focus..focus, CONTEXT_BYTES).text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(path: &str, source: &str) -> Note {
        Note::build(VaultPath::new(path).unwrap(), source)
    }

    #[test]
    fn reads_frontmatter_aliases_and_tags() {
        let note = build(
            "Folder/Note.md",
            "---\naliases: [\"First try\", Second]\ntags: [Work/Deep, \"#draft\"]\n---\n\nBody #extra\n",
        );
        assert_eq!(note.title, "Note");
        assert_eq!(note.aliases, ["First try", "Second"]);
        assert_eq!(note.tags, ["extra", "Work/Deep", "draft"]);
    }

    #[test]
    fn records_body_links_with_their_lines_and_context() {
        let note = build(
            "Folder/Note.md",
            "# Title\n\nSee [[Other|alias]] and [[#heading]].\n\n- [[Second]]\n",
        );
        let targets: Vec<&str> = note.links.iter().map(|link| link.target.as_str()).collect();
        assert_eq!(targets, ["Other", "Second"]);
        assert_eq!(note.links[0].line, 3);
        assert!(note.links[0].context.contains("[[Other|alias]]"));
        assert_eq!(note.links[1].line, 5);
    }

    #[test]
    fn records_frontmatter_links_before_body_links() {
        let note = build(
            "Pitches/Note.md",
            "---\ncategories:\n  - \"[[Pitches]]\"\n---\n\nSee [[Welcome]].\n",
        );
        let targets: Vec<&str> = note.links.iter().map(|link| link.target.as_str()).collect();
        assert_eq!(targets, ["Pitches", "Welcome"]);
        assert_eq!(note.links[0].line, 3);
        assert_eq!(note.links[1].line, 6);
    }

    #[test]
    fn ignores_links_in_code_and_inline_code() {
        let note = build(
            "Note.md",
            "```\n[[Code]]\n```\n\nA `[[Span]]` and [[Real]].\n",
        );
        let targets: Vec<&str> = note.links.iter().map(|link| link.target.as_str()).collect();
        assert_eq!(targets, ["Real"]);
    }
}
