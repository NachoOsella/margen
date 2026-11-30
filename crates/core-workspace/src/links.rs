//! Rewriting the target text of wikilinks when a note moves.
//!
//! A link occurrence keeps its heading, alias and the span of the whole `[[...]]`. A rename edits
//! only the bytes of the target, so the rest of the link stays exactly as the user wrote it.

use std::ops::Range;

use core_index::{Index, LinkOccurrence};
use core_vault::VaultPath;

/// The byte range of the target inside a link occurrence's source span.
///
/// The parser trims the target, so its position is found inside the link rather than assumed.
/// `None` when the span does not hold the text the occurrence describes.
pub(crate) fn target_range(source: &str, occurrence: &LinkOccurrence) -> Option<Range<usize>> {
    if occurrence.target.is_empty() {
        return None;
    }
    let span = occurrence.span.clone();
    let link = source.get(span.clone())?;
    let opening = if occurrence.embed { "![[" } else { "[[" };
    let inner = link.strip_prefix(opening)?.strip_suffix("]]")?;
    let offset = inner.find(&occurrence.target)?;
    let start = span.start + opening.len() + offset;
    Some(start..start + occurrence.target.len())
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

        assert_eq!(target_range(source, &occurrence), Some(9..15));
        assert_eq!(&source[9..15], "Target");
    }

    #[test]
    fn finds_the_target_of_an_embed() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "Before ![[Target#Heading|alias]] after.\n");
        let note = index.note(&path("Note.md")).unwrap();
        let source = note.source();

        let range = target_range(source, &note.links[0]).expect("a target span");
        assert_eq!(&source[range], "Target");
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
}
