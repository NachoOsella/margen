//! The per-note record every index reads.
//!
//! A note is parsed once, here, and the indexes only look at the result. Frontmatter contributes
//! aliases and tags. Links come from [`core_markdown::link_occurrences`], which reports body
//! inlines and frontmatter values with exact source spans and skips YAML keys and comments.

use std::collections::HashSet;
use std::ops::{Deref, Range};
use std::sync::Arc;

use core_markdown::{Document, LinkOccurrence, PropertyValue, parse};
use core_vault::VaultPath;

use crate::fold::{Folded, fold};
use crate::text::line_starts;

/// A note as the indexes see it: names, structure, links and the text search scans.
///
/// A record is immutable, so cloning one shares its parsed text instead of copying it. An index
/// snapshot therefore costs one pointer per note it has in common with the index it came from,
/// which is what keeps an edit batch cheap on a vault of thousands of notes. The fields live in
/// [`NoteData`] and are readable through this type (`note.title`).
#[derive(Clone, Debug)]
pub struct Note {
    data: Arc<NoteData>,
}

/// The parsed fields of a [`Note`].
#[derive(Debug)]
pub struct NoteData {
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
    /// Wikilinks and embeds, frontmatter values first, with their exact source spans.
    pub links: Vec<LinkOccurrence>,
    pub(crate) source: Arc<str>,
    pub(crate) folded: Folded,
    /// Byte ranges of literal prose: what a mention search may read.
    pub(crate) prose: Vec<Range<usize>>,
    pub(crate) line_starts: Vec<u32>,
}

impl Deref for Note {
    type Target = NoteData;

    fn deref(&self) -> &NoteData {
        &self.data
    }
}

impl Note {
    /// Parse `source` and build the record for `path`. This is the expensive part of
    /// [`Index::upsert`](crate::Index::upsert); callers can run it on another thread and hand the
    /// result to [`Index::insert`](crate::Index::insert).
    pub fn build(path: VaultPath, source: &str) -> Self {
        Self::build_shared(path, Arc::from(source))
    }

    /// Parse a source the caller already shares.
    ///
    /// The record keeps the given allocation instead of copying the text again, so a caller
    /// that materializes a vault as [`Arc`] strings pays for that text once. The web store uses
    /// this to hand over the strings it derives from its cached bytes.
    pub fn build_shared(path: VaultPath, source: Arc<str>) -> Self {
        let text: &str = &source;
        let document = parse(text);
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

        Note {
            data: Arc::new(NoteData {
                path,
                title,
                aliases,
                tags,
                headings,
                links: core_markdown::link_occurrences(&document),
                folded: Folded::new(text),
                prose: document.prose.clone(),
                line_starts: line_starts(text),
                source,
            }),
        }
    }

    /// The source the note was indexed from.
    pub fn source(&self) -> &str {
        &self.data.source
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

#[cfg(test)]
mod tests {
    use super::*;

    fn build(path: &str, source: &str) -> Note {
        Note::build(VaultPath::new(path).unwrap(), source)
    }

    fn targets(note: &Note) -> Vec<&str> {
        note.links.iter().map(|link| link.target.as_str()).collect()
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
    fn records_link_occurrences_with_their_source_spans() {
        let source = "# Title\n\nSee [[Other|alias]] and [[#heading]].\n\n- [[Second]]\n";
        let note = build("Folder/Note.md", source);

        assert_eq!(targets(&note), ["Other", "", "Second"]);
        assert_eq!(&source[note.links[0].span.clone()], "[[Other|alias]]");
        assert_eq!(note.links[0].alias.as_deref(), Some("alias"));
        assert_eq!(note.links[1].heading.as_deref(), Some("heading"));
        assert_eq!(&source[note.links[2].span.clone()], "[[Second]]");
    }

    #[test]
    fn frontmatter_links_come_first_with_exact_spans() {
        let source = "---\ncategories:\n  - \"[[Pitches]]\"\n---\n\nSee [[Welcome]].\n";
        let note = build("Pitches/Note.md", source);

        assert_eq!(targets(&note), ["Pitches", "Welcome"]);
        assert_eq!(&source[note.links[0].span.clone()], "[[Pitches]]");
        assert_eq!(&source[note.links[1].span.clone()], "[[Welcome]]");
    }

    #[test]
    fn yaml_comments_and_keys_are_not_links() {
        let source = "---\n# [[Commented]]\n\"[[Key]]\": value\ncategories: [\"[[Pitches]]\"]\n---\n\nBody.\n";
        let note = build("Note.md", source);
        assert_eq!(targets(&note), ["Pitches"]);
    }

    #[test]
    fn finds_links_inside_formatting_and_list_items() {
        let source = "*[[Emphasized]]* and **[[Strong]]**\n\n- item with [[List]]\n";
        let note = build("Note.md", source);
        assert_eq!(targets(&note), ["Emphasized", "Strong", "List"]);
    }

    #[test]
    fn ignores_links_in_code_and_inline_code() {
        let note = build(
            "Note.md",
            "```\n[[Code]]\n```\n\nA `[[Span]]` and [[Real]].\n",
        );
        assert_eq!(targets(&note), ["Real"]);
    }
}
