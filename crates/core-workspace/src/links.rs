//! Rewriting the target text of wikilinks when a note moves.
//!
//! A link occurrence keeps its heading, alias, source span and, for frontmatter, the YAML scalar
//! style it was written in. A rename edits only the bytes of the target, so the rest of the link
//! stays exactly as the user wrote it.

use std::ops::Range;

use core_index::{Index, LinkOccurrence};
use core_markdown::ScalarStyle;
use core_vault::VaultPath;

/// The byte range of the raw target inside a link occurrence's source span.
///
/// The parser trims and, for quoted YAML scalars, decodes the target, so its position is found by
/// splitting the raw construct at the heading and alias delimiters rather than by searching for
/// the decoded text. A backslash that escapes a table cell's pipe stays outside the range.
pub(crate) fn target_range(
    source: &str,
    occurrence: &LinkOccurrence,
    style: ScalarStyle,
) -> Option<Range<usize>> {
    if occurrence.target.is_empty() {
        return None;
    }
    let span = occurrence.span.clone();
    let link = source.get(span.clone())?;
    let opening = if occurrence.embed { "![[" } else { "[[" };
    let inner = link.strip_prefix(opening)?.strip_suffix("]]")?;
    let inner_start = span.start + opening.len();

    let mut escaped = false;
    let mut end = inner.len();
    for (offset, character) in inner.char_indices() {
        if style == ScalarStyle::DoubleQuoted {
            if escaped {
                escaped = false;
                continue;
            }
            if character == '\\' {
                escaped = true;
                continue;
            }
        }
        if character == '#' || character == '|' {
            end = offset;
            break;
        }
    }

    let raw = &inner[..end];
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = raw.find(trimmed)?;
    let mut length = trimmed.len();
    // A backslash before the alias pipe keeps a table cell from splitting; it is not target text.
    if style != ScalarStyle::DoubleQuoted
        && trimmed.ends_with('\\')
        && !occurrence.target.ends_with('\\')
    {
        length -= 1;
    }
    (length > 0).then(|| inner_start + start..inner_start + start + length)
}

/// The target text a link from `source` should carry after its destination moved.
///
/// The user's style decides the shape: a plain name stays a name while the new stem resolves to
/// the moved note from `source`, and a target written with a slash keeps a slash-qualified form,
/// using the shortest suffix that resolves. When the stem itself contains `.md`, the plain name
/// can name another note; an explicit `.md` is tried next, then the full path. Every candidate is
/// checked with [`Index::resolve`] so the returned text names the destination, not a lookalike.
/// A note at the vault root can only be named by its file name.
pub(crate) fn target_for(
    index: &Index,
    source: &VaultPath,
    destination: &VaultPath,
    original: &str,
) -> String {
    let extension = markdown_extension(original).unwrap_or_default();
    let stem = note_stem(destination);
    let name = format!("{stem}{extension}");
    let path_style = original.contains('/');

    let mut candidates = Vec::new();
    if !path_style {
        candidates.push(name);
    }
    let segments: Vec<&str> = destination.as_str().split('/').collect();
    for count in 2..=segments.len() {
        let folder = segments[segments.len() - count..segments.len() - 1].join("/");
        candidates.push(format!("{folder}/{stem}{extension}"));
    }

    let explicit: Vec<String> = candidates.iter().map(|name| format!("{name}.md")).collect();
    let full = destination.as_str().to_owned();
    for candidate in candidates
        .iter()
        .chain(&explicit)
        .chain(std::iter::once(&full))
    {
        if index.resolve(source, candidate) == Some(destination) {
            return candidate.clone();
        }
    }
    // The full path as written is an exact path key, so it resolves to the destination. Keep it
    // as the last resort even if an inconsistent index says otherwise.
    full
}

/// The `.md` suffix a target was written with, keeping its case.
fn markdown_extension(target: &str) -> Option<&str> {
    let suffix = target.get(target.len().checked_sub(3)?..)?;
    suffix.eq_ignore_ascii_case(".md").then_some(suffix)
}

/// A note's file name without `.md`; other files keep their whole name.
fn note_stem(path: &VaultPath) -> &str {
    let name = path.file_name();
    if path.is_markdown() {
        &name[..name.len() - 3]
    } else {
        name
    }
}

/// The names a link target and a resolver can match: its basename and the basename without one
/// `.md`, both lowercase. These mirror the name keys the index resolves by, so a note named
/// `Report.md.md` is found through `Report.md` as well as `Report.md.md`.
pub(crate) fn name_forms(target: &str) -> Vec<String> {
    let basename = target.rsplit('/').next().unwrap_or(target);
    let mut forms = vec![basename.to_lowercase()];
    if let Some(stem) = strip_one_markdown(basename) {
        forms.push(stem.to_lowercase());
    }
    forms
}

/// The name without one trailing `.md`, keeping the case of the rest.
fn strip_one_markdown(name: &str) -> Option<&str> {
    let suffix = name.get(name.len().checked_sub(3)?..)?;
    suffix
        .eq_ignore_ascii_case(".md")
        .then(|| &name[..name.len() - 3])
}

/// Why a rewritten target cannot appear inside a wikilink.
pub(crate) fn unsafe_wikilink_reason(target: &str) -> Option<&'static str> {
    if target.contains("]]") {
        Some("a wikilink target cannot contain ']]'")
    } else if target.contains('|') {
        Some("a wikilink target cannot contain '|'")
    } else if target.contains('#') {
        Some("a wikilink target cannot contain '#'")
    } else if target.contains('^') {
        Some("a wikilink target cannot contain '^'")
    } else if target.chars().any(char::is_control) {
        Some("a wikilink target cannot contain control characters")
    } else {
        None
    }
}

/// Escapes a target for its YAML scalar, or `None` when the style cannot hold it safely.
pub(crate) fn escape_yaml_target(target: &str, style: ScalarStyle) -> Option<String> {
    match style {
        ScalarStyle::SingleQuoted => Some(target.replace('\'', "''")),
        ScalarStyle::DoubleQuoted => {
            let mut escaped = String::with_capacity(target.len());
            for character in target.chars() {
                match character {
                    '\\' => escaped.push_str("\\\\"),
                    '"' => escaped.push_str("\\\""),
                    character => escaped.push(character),
                }
            }
            Some(escaped)
        }
        // Block scalars take the target as text; quotes and backslashes need no escaping.
        ScalarStyle::Literal | ScalarStyle::Folded => Some(target.to_owned()),
        ScalarStyle::Plain => (!plain_needs_quotes(target)).then(|| target.to_owned()),
    }
}

/// Whether a plain YAML scalar cannot hold the target without quoting it.
///
/// Plain scalars may contain quotes, backslashes and flow indicators in the middle; only the first
/// character, trailing spaces, `: `, ` #` and control characters make the text ambiguous.
fn plain_needs_quotes(target: &str) -> bool {
    let first = target.chars().next();
    first.is_some_and(|character| {
        "-?:,[]{}#&*!|>'\"%@`".contains(character) || character.is_whitespace()
    }) || target.chars().last().is_some_and(char::is_whitespace)
        || target.contains(": ")
        || target.contains(" #")
        || target.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_index::Index;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn index(notes: &[(&str, &str)]) -> Index {
        let mut index = Index::new();
        for (path, source) in notes {
            index.upsert(self::path(path), source);
        }
        index
    }

    #[test]
    fn finds_the_target_between_the_delimiters() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "Before [[Target#Heading|alias]] after.\n");
        let occurrence = index.note(&path("Note.md")).unwrap().links[0].clone();
        let source = index.note(&path("Note.md")).unwrap().source();

        assert_eq!(
            target_range(source, &occurrence, ScalarStyle::Plain),
            Some(9..15)
        );
        assert_eq!(&source[9..15], "Target");
    }

    #[test]
    fn finds_the_target_of_an_embed() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "Before ![[Target#Heading|alias]] after.\n");
        let note = index.note(&path("Note.md")).unwrap();
        let source = note.source();

        let range =
            target_range(source, &note.links[0], ScalarStyle::Plain).expect("a target span");
        assert_eq!(&source[range], "Target");
    }

    #[test]
    fn finds_the_raw_target_of_an_escaped_frontmatter_link() {
        let source = "---\nrelated: \"[[Notes/It's \\\"new\\\"]]\"\n---\n";
        let document = core_markdown::parse(source);
        let occurrence = &document.frontmatter_links[0];

        let range = target_range(source, occurrence, occurrence.style.unwrap()).unwrap();

        assert_eq!(&source[range], "Notes/It's \\\"new\\\"");
        assert_eq!(occurrence.target, "Notes/It's \"new\"");
        assert_eq!(occurrence.style, Some(ScalarStyle::DoubleQuoted));
    }

    #[test]
    fn keeps_a_table_pipe_escape_outside_the_target_range() {
        let source = "| [[Note\\|alias]] |\n";
        let mut index = Index::new();
        index.upsert(path("Linker.md"), source);
        let note = index.note(&path("Linker.md")).unwrap();
        let occurrence = &note.links[0];

        let range = target_range(source, occurrence, ScalarStyle::Plain).unwrap();

        assert_eq!(&source[range], "Note");
    }

    #[test]
    fn matches_name_keys_with_and_without_the_extension() {
        assert_eq!(name_forms("Notes/New.md"), ["new.md", "new"]);
        assert_eq!(name_forms("Report.md.md"), ["report.md.md", "report.md"]);
        assert_eq!(name_forms("./New"), ["new"]);
        assert_eq!(name_forms("../Other.MD"), ["other.md", "other"]);
        assert_eq!(name_forms("Plain"), ["plain"]);
    }

    #[test]
    fn refuses_targets_that_break_wikilink_syntax() {
        assert!(unsafe_wikilink_reason("Notes/New").is_none());
        for target in ["A]]B", "A|B", "A#B", "A^B", "A\nB"] {
            assert!(
                unsafe_wikilink_reason(target).is_some(),
                "{target:?} should be refused"
            );
        }
    }

    #[test]
    fn escapes_targets_for_the_yaml_scalar_style() {
        assert_eq!(
            escape_yaml_target("It's here", ScalarStyle::SingleQuoted).unwrap(),
            "It''s here"
        );
        assert_eq!(
            escape_yaml_target("A \"quote\" and \\", ScalarStyle::DoubleQuoted).unwrap(),
            "A \\\"quote\\\" and \\\\"
        );
        assert_eq!(
            escape_yaml_target("Notes/New", ScalarStyle::Plain).unwrap(),
            "Notes/New"
        );
        assert_eq!(
            escape_yaml_target("It's here", ScalarStyle::Plain).unwrap(),
            "It's here"
        );
        assert_eq!(escape_yaml_target("-Draft", ScalarStyle::Plain), None);
        assert_eq!(
            escape_yaml_target("A \"quote\"", ScalarStyle::Literal).unwrap(),
            "A \"quote\""
        );
    }

    #[test]
    fn uses_an_explicit_extension_when_the_stem_ends_with_md() {
        let index = index(&[
            ("Report.md", ""),
            ("Report.md.md", ""),
            ("Daily/One.md", "[[Old]]"),
        ]);

        assert_eq!(
            target_for(&index, &path("Daily/One.md"), &path("Report.md.md"), "Old"),
            "Report.md.md"
        );
    }

    #[test]
    fn uses_the_shortest_path_that_resolves() {
        let index = index(&[
            ("Work/Deep/Note.md", ""),
            ("Personal/Note.md", ""),
            ("Daily/One.md", "[[Note]]"),
        ]);
        assert_eq!(
            target_for(
                &index,
                &path("Daily/One.md"),
                &path("Work/Deep/Note.md"),
                "Note"
            ),
            "Deep/Note"
        );
    }

    #[test]
    fn keeps_the_path_style_and_the_written_extension() {
        let index = index(&[
            ("Archive/Sub/Note.md", ""),
            ("Archive/Other.md", ""),
            ("Daily/One.md", "[[Notes/Note.MD]]"),
        ]);
        assert_eq!(
            target_for(
                &index,
                &path("Daily/One.md"),
                &path("Archive/Sub/Note.md"),
                "Notes/Note.MD"
            ),
            "Sub/Note.MD"
        );
    }

    #[test]
    fn keeps_a_same_folder_link_a_name() {
        let index = index(&[
            ("Notes/Note.md", ""),
            ("Notes/Other.md", ""),
            ("Notes/Linker.md", "[[Note]]"),
        ]);
        assert_eq!(
            target_for(
                &index,
                &path("Notes/Linker.md"),
                &path("Notes/Note.md"),
                "Note"
            ),
            "Note"
        );
    }
}
