//! Rewriting the target text of wikilinks when a note moves.
//!
//! A link occurrence keeps its heading, alias and the span of the whole `[[...]]`. A rename edits
//! only the bytes of the target, so the rest of the link stays exactly as the user wrote it.

use std::ops::Range;

use core_index::{Index, LinkOccurrence};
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
/// using the shortest suffix that resolves. When neither works, the full path is used; a note at
/// the vault root can only be named by its file name. A written `.md` suffix is kept as it was.
pub(crate) fn target_for(
    index: &Index,
    source: &VaultPath,
    destination: &VaultPath,
    original: &str,
) -> String {
    let extension = markdown_extension(original);
    let stem = note_stem(destination);
    let name = format!("{stem}{}", extension.unwrap_or_default());
    let path_style = original.contains('/');

    if !path_style && index.resolve(source, &name) == Some(destination) {
        return name;
    }

    let segments: Vec<&str> = destination.as_str().split('/').collect();
    for count in 2..=segments.len() {
        let suffix = segments[segments.len() - count..].join("/");
        let (prefix, _) = suffix
            .rsplit_once('/')
            .expect("a suffix of two or more segments has a folder");
        let candidate = format!("{prefix}/{stem}{}", extension.unwrap_or_default());
        if index.resolve(source, &candidate) == Some(destination) {
            return candidate;
        }
    }

    if index.resolve(source, &name) == Some(destination) {
        return name;
    }
    full_path_target(destination, extension)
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

/// The last resort: the destination as a vault path, with the suffix style the link used.
fn full_path_target(destination: &VaultPath, extension: Option<&str>) -> String {
    let path = destination.as_str();
    if destination.is_markdown() && extension.is_none() {
        path[..path.len() - 3].to_owned()
    } else {
        path.to_owned()
    }
}

/// A target's file stem, lowercase and without one `.md`, for spotting name collisions.
pub(crate) fn target_stem(target: &str) -> String {
    let name = target
        .rsplit('/')
        .next()
        .unwrap_or(target)
        .trim_end_matches('\\');
    let stem = if name
        .get(name.len().saturating_sub(3)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".md"))
    {
        &name[..name.len() - 3]
    } else {
        name
    };
    stem.to_lowercase()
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

/// The YAML scalar style around a frontmatter link, as far as rewriting needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScalarStyle {
    Plain,
    SingleQuoted,
    DoubleQuoted,
    /// A style this scanner cannot pin down; escaping is refused when it would be needed.
    Unknown,
}

/// Finds the style of the frontmatter scalar that holds the link at `position`.
///
/// The scan looks at the value after the mapping key or sequence indicator on the link's line and,
/// for multi-line scalars, on the lines above it. Block scalars are not scanned by the Markdown
/// parser, so this only needs to recognize plain, single-quoted and double-quoted values.
pub(crate) fn scalar_style(
    source: &str,
    frontmatter: &Range<usize>,
    position: usize,
) -> ScalarStyle {
    if position < frontmatter.start || position >= frontmatter.end {
        return ScalarStyle::Unknown;
    }

    let mut line_start = source[..position]
        .rfind('\n')
        .map_or(frontmatter.start, |index| index + 1)
        .max(frontmatter.start);
    let mut line_end = position;
    loop {
        let link_on_line = line_end == position;
        if let Some(style) = style_from_prefix(&source[line_start..line_end], link_on_line) {
            return style;
        }
        if line_start <= frontmatter.start {
            return ScalarStyle::Unknown;
        }
        line_start = previous_line_start(source, line_start, frontmatter.start);
        line_end = source[line_start..]
            .find('\n')
            .map_or(source.len(), |index| line_start + index);
    }
}

/// The scalar style a line prefix announces, or `None` when the line continues a scalar.
fn style_from_prefix(prefix: &str, link_on_line: bool) -> Option<ScalarStyle> {
    let trimmed = prefix.trim_start();
    let value = if let Some(rest) = trimmed.strip_prefix("- ") {
        rest
    } else if let Some((_, rest)) = prefix.split_once(':') {
        rest
    } else {
        return None;
    };

    let first = value.chars().find(|character| !character.is_whitespace());
    Some(match first {
        Some('\'') => ScalarStyle::SingleQuoted,
        Some('"') => ScalarStyle::DoubleQuoted,
        Some('[' | '{') => ScalarStyle::Unknown,
        // A tag, anchor or alias hides where the quoted value starts; do not guess its style.
        Some('!' | '&' | '*') => ScalarStyle::Unknown,
        Some(_) => ScalarStyle::Plain,
        // The link is the first thing after the key or indicator, so the value is plain.
        None if link_on_line => ScalarStyle::Plain,
        // A key whose value starts on a later line: do not read the previous property's style.
        None if prefix.contains(':') || prefix.trim_start().starts_with("- ") => {
            ScalarStyle::Unknown
        }
        None => return None,
    })
}

/// The start of the line before `line_start`, never above `floor`.
fn previous_line_start(source: &str, line_start: usize, floor: usize) -> usize {
    if line_start <= floor {
        return floor;
    }
    let before_newline = line_start.saturating_sub(1).max(floor);
    source[floor..before_newline]
        .rfind('\n')
        .map_or(floor, |index| floor + index + 1)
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
        ScalarStyle::Plain => (!plain_needs_quotes(target)).then(|| target.to_owned()),
        // Flow collections and tagged values are not recognized as plain, single or double
        // quoted. Write only what is safe in every one of those forms.
        ScalarStyle::Unknown => (!target.contains(['\'', '"', '\\'])
            && !plain_needs_quotes(target))
        .then(|| target.to_owned()),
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

        let range = target_range(source, occurrence, ScalarStyle::DoubleQuoted).unwrap();

        assert_eq!(&source[range], "Notes/It's \\\"new\\\"");
        assert_eq!(occurrence.target, "Notes/It's \"new\"");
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
    fn keeps_a_name_when_the_new_stem_resolves() {
        let index = index(&[("Archive/Note.md", ""), ("Daily/One.md", "[[Note]]")]);
        assert_eq!(
            target_for(
                &index,
                &path("Daily/One.md"),
                &path("Archive/Note.md"),
                "Note"
            ),
            "Note"
        );
    }

    #[test]
    fn expands_to_the_shortest_path_when_the_stem_is_ambiguous() {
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
    fn falls_back_to_the_full_path() {
        let index = index(&[
            ("A/One.md", ""),
            ("B/One.md", ""),
            ("Daily/One.md", "[[One]]"),
        ]);
        assert_eq!(
            target_for(&index, &path("Daily/One.md"), &path("B/One.md"), "One"),
            "B/One"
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

    #[test]
    fn strips_the_extension_for_collision_checks() {
        assert_eq!(target_stem("Notes/New.md"), "new");
        assert_eq!(target_stem("./New"), "new");
        assert_eq!(target_stem("Notes/New.MD"), "new");
        assert_eq!(target_stem("../Other"), "other");
        assert_eq!(target_stem("Plain"), "plain");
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
            escape_yaml_target("A \"quote\"", ScalarStyle::Unknown),
            None
        );
        assert_eq!(
            escape_yaml_target("Notes/New", ScalarStyle::Unknown).unwrap(),
            "Notes/New"
        );
        assert_eq!(escape_yaml_target("-Draft", ScalarStyle::Unknown), None);
    }

    #[test]
    fn detects_scalar_styles_from_the_opening_line() {
        let source = r#"---
a: "[[X]]"
b: '[[X]]'
c: [[X]]
d:
  - "[[X]]"
e: "first
  [[X]]"
f: !!str "[[X]]"
---
"#;
        let styles: Vec<ScalarStyle> = source
            .match_indices("[[X]]")
            .map(|(index, _)| scalar_style(source, &(0..source.len()), index))
            .collect();
        assert_eq!(
            styles,
            [
                ScalarStyle::DoubleQuoted,
                ScalarStyle::SingleQuoted,
                ScalarStyle::Plain,
                ScalarStyle::DoubleQuoted,
                ScalarStyle::DoubleQuoted,
                ScalarStyle::Unknown,
            ]
        );
    }
}
