use std::fmt::Write;
use std::ops::Range;

use core_config::LinkFormat;
use core_index::Index;
use core_markdown::{Block, BlockKind};
use core_vault::VaultPath;

use crate::links::unsafe_wikilink_reason;

/// Replace the first matching prose mention on a 1-based line with a link.
/// Exact spelling takes priority over a case-insensitive match. The rest of the source is kept
/// byte for byte. Returns `None` if there is no match or the wikilink would be invalid.
pub fn link_mention_in_source(
    source: &str,
    line: usize,
    needle: &str,
    source_path: &VaultPath,
    target_path: &VaultPath,
    format: LinkFormat,
) -> Option<String> {
    if needle.is_empty() {
        return None;
    }
    let (start, raw_line) = source
        .split_inclusive('\n')
        .scan(0, |offset, text| {
            let start = *offset;
            *offset += text.len();
            Some((start, text))
        })
        .nth(line.checked_sub(1)?)?;
    let end = start + raw_line.trim_end_matches(['\r', '\n']).len();
    // Use the same Markdown prose ranges as the index so linked mentions, code, math and
    // frontmatter cannot accidentally become candidates.
    let document = core_markdown::parse(source);
    let folded: String = needle
        .chars()
        .flat_map(char::to_lowercase)
        .map(fold_sigma)
        .collect();
    let mut first_folded = None;
    let mut exact = None;
    for prose in &document.prose {
        let Some(text) = source.get(prose.start.max(start)..prose.end.min(end)) else {
            continue;
        };
        let offset = prose.start.max(start);
        if let Some(range) = text.match_indices(needle).find_map(|(at, matched)| {
            let span = offset + at..offset + at + matched.len();
            is_mention(source, &span).then_some(span)
        }) {
            exact = Some(range);
            break;
        }
        if first_folded.is_none() {
            first_folded = text.char_indices().find_map(|(at, _)| {
                if source[..offset + at].ends_with(char::is_alphanumeric) {
                    return None;
                }
                let len = folded_prefix_len(&text[at..], &folded)?;
                let span = offset + at..offset + at + len;
                is_mention(source, &span).then_some(span)
            });
        }
    }
    let span = exact.or(first_folded)?;
    let matched = &source[span.clone()];
    let link = match format {
        LinkFormat::Wikilink => {
            let full = target_path.as_str();
            let target = if target_path.is_markdown() {
                let stem = &full[..full.len() - 3];
                // An apparent extension on a stem can instead resolve to a different file.
                if stem
                    .get(stem.len().saturating_sub(3)..)
                    .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".md"))
                {
                    full
                } else {
                    stem
                }
            } else {
                full
            };
            if unsafe_wikilink_reason(target).is_some() || matched.contains([']', '|']) {
                return None;
            }
            if target == matched && target_path.parent().is_none() {
                format!("[[{target}]]")
            } else {
                let separator = if in_table(&document.blocks, span.start) {
                    "\\|"
                } else {
                    "|"
                };
                format!("[[{target}{separator}{matched}]]")
            }
        }
        LinkFormat::Markdown => relative_markdown_link(source_path, target_path, matched),
    };
    let mut updated = source.to_owned();
    updated.replace_range(span, &link);
    Some(updated)
}

fn is_mention(text: &str, span: &Range<usize>) -> bool {
    let before = &text[..span.start];
    let after = &text[span.end..];
    if before.ends_with(char::is_alphanumeric) || after.starts_with(char::is_alphanumeric) {
        return false;
    }
    // Like the index, leave bare URLs alone even when the parser sees them as text.
    let start = before
        .char_indices()
        .rfind(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let end = after
        .find(char::is_whitespace)
        .map_or(text.len(), |at| span.end + at);
    !text[start..end].contains("://")
}

fn in_table(blocks: &[Block], at: usize) -> bool {
    blocks
        .iter()
        .filter(|block| block.span.contains(&at))
        .any(|block| match &block.kind {
            BlockKind::Table(_) => true,
            BlockKind::Quote(children) => in_table(children, at),
            BlockKind::Callout(callout) => in_table(&callout.blocks, at),
            BlockKind::List(list) => list.items.iter().any(|item| in_table(&item.blocks, at)),
            BlockKind::FootnoteDefinition(footnote) => in_table(&footnote.blocks, at),
            _ => false,
        })
}

fn fold_sigma(ch: char) -> char {
    if ch == 'ς' { 'σ' } else { ch }
}

fn folded_prefix_len(text: &str, folded: &str) -> Option<usize> {
    let mut expected = folded.chars();
    for (at, ch) in text.char_indices() {
        for lower in ch.to_lowercase().map(fold_sigma) {
            if expected.next() != Some(lower) {
                return None;
            }
        }
        if expected.as_str().is_empty() {
            return Some(at + ch.len_utf8());
        }
    }
    None
}

/// Links to a note with a wikilink when it resolves unambiguously. Falls back to a
/// relative Markdown link for filenames that a wikilink cannot represent.
pub fn note_link(index: &Index, source: &VaultPath, target: &VaultPath) -> String {
    let path = target.as_str();
    if unsafe_wikilink_reason(path).is_none() && index.resolve(source, path) == Some(target) {
        format!("[[{path}]]")
    } else {
        relative_markdown_link(source, target, &path.replace(['\r', '\n'], " "))
    }
}

fn relative_markdown_link(source: &VaultPath, target: &VaultPath, label: &str) -> String {
    let label = label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!("[{label}]({})", relative_destination(source, target))
}

fn relative_destination(source: &VaultPath, target: &VaultPath) -> String {
    let mut from = source
        .parent()
        .into_iter()
        .flat_map(|parent| parent.split('/'))
        .peekable();
    let mut to = target.as_str().split('/').peekable();
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    let mut destination = "../".repeat(from.count());
    for byte in to.collect::<Vec<_>>().join("/").bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            destination.push(char::from(byte));
        } else {
            write!(destination, "%{byte:02X}").expect("writing to a String never fails");
        }
    }
    destination
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(source: &str, line: usize, needle: &str) -> Option<String> {
        link_mention_in_source(
            source,
            line,
            needle,
            &VaultPath::new("Source.md").unwrap(),
            &VaultPath::new("Note.md").unwrap(),
            LinkFormat::Wikilink,
        )
    }

    #[test]
    fn skips_frontmatter_and_fences_including_nested_and_unclosed_fences() {
        let source = "\u{feff}---\r\nkey: Note\r\n...\r\n\r\n> ~~~~lang\n> Note\n> ~~~\n> Note\n> ~~~~\n\n```\nNote\n";
        for line in [2, 6, 8, 12] {
            assert_eq!(link(source, line, "Note"), None, "line {line}");
        }
    }

    #[test]
    fn skips_link_labels_destinations_and_verbatim_spans() {
        let protected = "[[Note|Note]] [Note](Note_(draft).md) `` `Note` `` $Note$ $$Note$$";
        let source = format!("{protected} Note, Note.");
        assert_eq!(link(protected, 1, "Note"), None);
        assert_eq!(
            link(&source, 1, "Note"),
            Some(format!("{protected} [[Note]], Note."))
        );
    }

    #[test]
    fn selects_exact_case_first_then_whole_word_and_preserves_case() {
        assert_eq!(
            link("note noted (Note)", 1, "Note").as_deref(),
            Some("note noted ([[Note]])")
        );
        assert_eq!(
            link("Notebook; nOtE", 1, "Note").as_deref(),
            Some("Notebook; [[Note|nOtE]]")
        );
        assert_eq!(
            link("αΟΣβ; ΟΣ", 1, "ος").as_deref(),
            Some("αΟΣβ; [[Note|ΟΣ]]")
        );
        assert_eq!(link("Note", 0, "Note"), None);
        assert_eq!(link("Note\n", 2, "Note"), None);
        assert_eq!(link("Note", 1, ""), None);
    }

    #[test]
    fn skips_bare_urls_and_escapes_wikilink_aliases_in_gfm_tables() {
        assert_eq!(
            link("See\u{2003}https://example.test/Note or note.", 1, "Note").as_deref(),
            Some("See\u{2003}https://example.test/Note or [[Note|note]].")
        );
        let source = "> | One | Two |\n> | --- | --- |\n> | A mention | untouched |\n";
        let updated = link(source, 3, "A mention").unwrap();
        assert_eq!(
            updated,
            "> | One | Two |\n> | --- | --- |\n> | [[Note\\|A mention]] | untouched |\n"
        );
        let links = core_markdown::link_occurrences(&core_markdown::parse(&updated));
        assert_eq!(links[0].alias.as_deref(), Some("A mention"));
    }

    #[test]
    fn note_link_falls_back_to_markdown_when_filename_contains_a_wikilink_delimiter() {
        let from = VaultPath::new("AI Flashcards.md").unwrap();
        let to = VaultPath::new("Units/Fotosíntesis #2.md").unwrap();
        let mut index = Index::new();
        index.upsert(to.clone(), "Content");
        assert_eq!(
            note_link(&index, &from, &to),
            "[Units/Fotosíntesis #2.md](Units/Fotos%C3%ADntesis%20%232.md)"
        );
    }

    #[test]
    fn qualifies_wikilinks_and_encodes_relative_markdown_destinations() {
        let source = "First\r\nSee this note.\r\nLast\n";
        let from = VaultPath::new("Projects/Journal/Today.md").unwrap();
        let to = VaultPath::new("Projects/Notes/Big Note.MD").unwrap();
        let rewrite = |format| link_mention_in_source(source, 2, "this note", &from, &to, format);
        assert_eq!(
            rewrite(LinkFormat::Wikilink).as_deref(),
            Some("First\r\nSee [[Projects/Notes/Big Note|this note]].\r\nLast\n")
        );
        assert_eq!(
            rewrite(LinkFormat::Markdown).as_deref(),
            Some("First\r\nSee [this note](../Notes/Big%20Note.MD).\r\nLast\n")
        );
        let to = VaultPath::new("Projects/Journal/Prüf #1 (copy)%.md").unwrap();
        assert_eq!(
            relative_destination(&from, &to),
            "Pr%C3%BCf%20%231%20%28copy%29%25.md"
        );
    }
}
