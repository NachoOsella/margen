//! Resolution of wikilink targets to vault paths.
//!
//! The rules follow Obsidian:
//!
//! - `./` and `../` targets resolve against the folder of the note that holds the link.
//! - A target with a slash matches a path that ends with that suffix, case-insensitively; a
//!   case-exact suffix wins over a case-insensitive one.
//! - Any other target matches an exact vault path, with or without the `.md` extension, and then a
//!   file stem. When a stem is ambiguous, the note in the source's folder wins, then the shortest
//!   path, then alphabetical order.
//!
//! Resolution is a pure function of the indexed paths and the source path, so adding or removing a
//! competing note changes how existing links resolve without re-indexing the notes that hold them.
//! Key generation is shared with the backlink lookup ([`path_keys`], [`note_name_keys`],
//! [`target_name_keys`] and [`target_stem`]), which keeps both sides of `[[Report.md]]` resolving
//! to `Report.md.md` consistent.

use std::collections::{BTreeSet, HashMap};

use core_vault::VaultPath;

use crate::fold::fold;

#[derive(Clone, Debug, Default)]
pub(crate) struct PathIndex {
    /// Folded full path and folded path without `.md` -> the notes with that key.
    by_path: HashMap<String, BTreeSet<VaultPath>>,
    /// Folded path suffix from any segment boundary -> the notes it names.
    by_suffix: HashMap<String, BTreeSet<VaultPath>>,
    /// Folded file stem -> the notes with that stem.
    by_stem: HashMap<String, BTreeSet<VaultPath>>,
}

impl PathIndex {
    pub(crate) fn insert(&mut self, path: &VaultPath) {
        for key in path_keys(path) {
            self.by_path.entry(key).or_default().insert(path.clone());
        }
        for key in suffix_keys(path) {
            self.by_suffix.entry(key).or_default().insert(path.clone());
        }
        self.by_stem
            .entry(note_stem(path))
            .or_default()
            .insert(path.clone());
    }

    pub(crate) fn remove(&mut self, path: &VaultPath) {
        for key in path_keys(path) {
            remove_from(&mut self.by_path, &key, path);
        }
        for key in suffix_keys(path) {
            remove_from(&mut self.by_suffix, &key, path);
        }
        remove_from(&mut self.by_stem, &note_stem(path), path);
    }

    /// Resolve a link target as written, without its heading and alias, from `source`.
    pub(crate) fn resolve(&self, source: &VaultPath, target: &str) -> Option<&VaultPath> {
        let target = target.trim().trim_end_matches('\\');
        if target.is_empty() {
            return None;
        }
        if let Some(relative) = relative_path(source, target) {
            return self
                .by_path
                .get(&fold(&relative))
                .and_then(|paths| exact_best(paths, &relative));
        }

        let key = fold(target);
        if let Some(paths) = self.by_path.get(&key)
            && let Some(path) = exact_best(paths, target)
        {
            return Some(path);
        }
        if key.contains('/') {
            return self
                .by_suffix
                .get(&key)
                .and_then(|paths| suffix_best(paths, source, target));
        }
        self.by_stem
            .get(&target_stem(&key))
            .and_then(|paths| stem_best(paths, source))
    }
}

fn remove_from(index: &mut HashMap<String, BTreeSet<VaultPath>>, key: &str, path: &VaultPath) {
    let Some(paths) = index.get_mut(key) else {
        return;
    };
    paths.remove(path);
    if paths.is_empty() {
        index.remove(key);
    }
}

/// Prefer the candidate whose suffix is written exactly like the target.
fn exact_best<'a>(paths: &'a BTreeSet<VaultPath>, target: &str) -> Option<&'a VaultPath> {
    paths.iter().min_by_key(|path| {
        let exact = path.as_str() == target || without_markdown(path.as_str()) == target;
        (u8::from(!exact), path.as_str().len(), path.as_str())
    })
}

/// Same as [`exact_best`] for the suffix a slash-qualified target names.
fn suffix_best<'a>(
    paths: &'a BTreeSet<VaultPath>,
    source: &VaultPath,
    target: &str,
) -> Option<&'a VaultPath> {
    let segments = target.matches('/').count() + 1;
    paths.iter().min_by_key(|path| {
        let suffix = path_suffix(path.as_str(), segments);
        let exact = suffix == target || without_markdown(suffix) == target;
        (
            u8::from(!exact),
            u8::from(path.parent() != source.parent()),
            path.as_str().len(),
            path.as_str(),
        )
    })
}

/// Prefer the note in the source's folder, then the shortest path.
fn stem_best<'a>(paths: &'a BTreeSet<VaultPath>, source: &VaultPath) -> Option<&'a VaultPath> {
    paths.iter().min_by_key(|path| {
        (
            u8::from(path.parent() != source.parent()),
            path.as_str().len(),
            path.as_str(),
        )
    })
}

/// Keys a note is reachable by: its full path and, for Markdown, the path without `.md`.
pub(crate) fn path_keys(path: &VaultPath) -> Vec<String> {
    let full = fold(path.as_str());
    let mut keys = vec![full.clone()];
    if path.is_markdown() {
        keys.push(without_markdown(&full).to_string());
    }
    keys
}

/// Folded suffixes of the path that a slash-qualified target can name.
fn suffix_keys(path: &VaultPath) -> Vec<String> {
    let full = fold(path.as_str());
    let mut keys = Vec::new();
    for (index, _) in full.match_indices('/') {
        let suffix = &full[index + 1..];
        keys.push(suffix.to_string());
        if path.is_markdown() {
            keys.push(without_markdown(suffix).to_string());
        }
    }
    keys
}

/// Folded stem of a note: the file name without the `.md` extension.
pub(crate) fn note_stem(path: &VaultPath) -> String {
    fold(without_markdown(path.file_name()))
}

/// Reverse-index keys of a note: its folded file name and the name without one `.md`.
///
/// A link target's basename is grouped by the same two forms, so `[[./Report.md]]` can find a note
/// named `Report.md.md` even though a single stem key would not.
pub(crate) fn note_name_keys(path: &VaultPath) -> Vec<String> {
    name_keys(path.file_name())
}

/// Reverse-index keys of an already folded link target: its basename and the basename without one
/// `.md`.
pub(crate) fn target_name_keys(target: &str) -> Vec<String> {
    let basename = target.rsplit('/').next().unwrap_or(target);
    folded_name_keys(basename)
}

/// Folded lookup keys the resolver uses for a file name or link target basename.
///
/// The first key is the case-folded name; when it ends in `.md`, the second is the folded name
/// without that extension. The fold maps final sigma to sigma, as the rest of the index does, so
/// `ΟΣ.md` and `οσ` share a key.
pub fn name_keys(name: &str) -> Vec<String> {
    folded_name_keys(&fold(name))
}

fn folded_name_keys(basename: &str) -> Vec<String> {
    let stripped = without_markdown(basename);
    if stripped == basename {
        vec![basename.to_string()]
    } else {
        vec![basename.to_string(), stripped.to_string()]
    }
}

/// Folded stem of a link target. `fold` already lowercased it, so `.md` is lowercase here.
pub(crate) fn target_stem(target: &str) -> String {
    let name = target.rsplit('/').next().unwrap_or(target);
    without_markdown(name).to_string()
}

/// Strip one trailing `.md`, in any casing, from a file name or path.
pub(crate) fn without_markdown(name: &str) -> &str {
    let Some(stem) = name
        .len()
        .checked_sub(3)
        .filter(|index| name.is_char_boundary(*index))
    else {
        return name;
    };
    if name[stem..].eq_ignore_ascii_case(".md") {
        &name[..stem]
    } else {
        name
    }
}

/// Normalize a `./` or `../` target against the source's folder. Returns `None` when the target
/// would leave the vault or when it is not relative.
fn relative_path(source: &VaultPath, target: &str) -> Option<String> {
    if !(target.starts_with("./") || target.starts_with("../") || target == "." || target == "..") {
        return None;
    }
    let mut segments: Vec<&str> = source
        .parent()
        .map(|folder| folder.split('/').collect())
        .unwrap_or_default();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}

/// The last `segments` segments of `path`.
fn path_suffix(path: &str, segments: usize) -> &str {
    let mut skipped = 0;
    for (index, _) in path.match_indices('/').rev() {
        skipped += 1;
        if skipped == segments {
            return &path[index + 1..];
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn index(paths: &[&str]) -> PathIndex {
        let mut index = PathIndex::default();
        for value in paths {
            index.insert(&path(value));
        }
        index
    }

    #[test]
    fn resolves_full_paths_with_or_without_the_extension() {
        let index = index(&["Pitches/Example.md", "Welcome.md"]);
        let source = path("index/Note.md");
        assert_eq!(
            index.resolve(&source, "Pitches/Example").unwrap().as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(
            index
                .resolve(&source, "Pitches/Example.md")
                .unwrap()
                .as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(
            index
                .resolve(&source, "pitches/EXAMPLE.MD")
                .unwrap()
                .as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(
            index.resolve(&source, "Welcome").unwrap().as_str(),
            "Welcome.md"
        );
    }

    #[test]
    fn falls_back_to_a_case_insensitive_stem() {
        let index = index(&["Notes/UX/Affordances.md", "index/SKILL.md"]);
        let source = path("Welcome.md");
        assert_eq!(
            index.resolve(&source, "affordances").unwrap().as_str(),
            "Notes/UX/Affordances.md"
        );
        assert_eq!(
            index.resolve(&source, "skill.md").unwrap().as_str(),
            "index/SKILL.md"
        );
        assert!(index.resolve(&source, "missing").is_none());
        assert!(index.resolve(&source, "  ").is_none());
    }

    #[test]
    fn slash_targets_must_match_a_path_suffix() {
        let index = index(&["Other/Exact.md", "Deep/Other/Exact.md"]);
        let source = path("Daily/Note.md");
        assert!(index.resolve(&source, "Missing/Exact").is_none());
        assert_eq!(
            index.resolve(&source, "Other/Exact").unwrap().as_str(),
            "Other/Exact.md"
        );
        assert_eq!(
            index.resolve(&source, "other/exact.md").unwrap().as_str(),
            "Other/Exact.md"
        );
        assert_eq!(
            index.resolve(&source, "Deep/Other/Exact").unwrap().as_str(),
            "Deep/Other/Exact.md"
        );
    }

    #[test]
    fn prefers_a_case_exact_suffix() {
        let index = index(&["A/Note.md", "a/Note.md"]);
        let source = path("Daily/Source.md");
        assert_eq!(
            index.resolve(&source, "a/Note").unwrap().as_str(),
            "a/Note.md"
        );
        assert_eq!(
            index.resolve(&source, "A/Note").unwrap().as_str(),
            "A/Note.md"
        );
    }

    #[test]
    fn prefers_a_case_exact_suffix_across_folders() {
        let index = index(&["Deep/A/Note.md", "Deep/a/Note.md"]);
        let source = path("Daily/Source.md");
        assert_eq!(
            index.resolve(&source, "A/Note").unwrap().as_str(),
            "Deep/A/Note.md"
        );
        assert_eq!(
            index.resolve(&source, "a/Note").unwrap().as_str(),
            "Deep/a/Note.md"
        );
    }

    #[test]
    fn prefers_the_source_folder_for_ambiguous_stems() {
        let index = index(&["A/Note.md", "B/Note.md", "C/Deep/Note.md"]);
        assert_eq!(
            index
                .resolve(&path("A/Source.md"), "Note")
                .unwrap()
                .as_str(),
            "A/Note.md"
        );
        assert_eq!(
            index
                .resolve(&path("B/Source.md"), "Note")
                .unwrap()
                .as_str(),
            "B/Note.md"
        );
        assert_eq!(
            index
                .resolve(&path("Daily/Source.md"), "Note")
                .unwrap()
                .as_str(),
            "A/Note.md"
        );
    }

    #[test]
    fn resolution_follows_added_and_removed_competitors() {
        let mut index = index(&["Other/Config.md"]);
        let source = path("Daily/One.md");
        assert_eq!(
            index.resolve(&source, "Config").unwrap().as_str(),
            "Other/Config.md"
        );

        index.insert(&path("Daily/Config.md"));
        assert_eq!(
            index.resolve(&source, "Config").unwrap().as_str(),
            "Daily/Config.md"
        );

        index.remove(&path("Daily/Config.md"));
        assert_eq!(
            index.resolve(&source, "Config").unwrap().as_str(),
            "Other/Config.md"
        );
    }

    #[test]
    fn resolves_relative_targets() {
        let index = index(&["Notes/Deep/Target.md", "Notes/Other.md", "Root.md"]);
        let source = path("Notes/Deep/Source.md");
        assert_eq!(
            index.resolve(&source, "./Target").unwrap().as_str(),
            "Notes/Deep/Target.md"
        );
        assert_eq!(
            index.resolve(&source, "../Other").unwrap().as_str(),
            "Notes/Other.md"
        );
        assert_eq!(
            index.resolve(&source, "../../Root.md").unwrap().as_str(),
            "Root.md"
        );
        assert!(index.resolve(&source, "../../../Outside.md").is_none());
        // Relative targets do not fall back to stems.
        assert!(index.resolve(&source, "./Missing").is_none());
    }

    #[test]
    fn the_report_md_stem_is_symmetric() {
        let index = index(&["Report.md.md"]);
        let source = path("Daily/Note.md");
        assert_eq!(
            index.resolve(&source, "Report.md").unwrap().as_str(),
            "Report.md.md"
        );
        assert_eq!(target_stem("report.md"), "report");
        assert_eq!(without_markdown("Report.MD"), "Report");
    }

    #[test]
    fn reverse_index_keys_cover_both_extension_forms() {
        assert_eq!(
            note_name_keys(&path("Folder/Report.md.md")),
            ["report.md.md", "report.md"]
        );
        assert_eq!(note_name_keys(&path("Note.md")), ["note.md", "note"]);
        assert_eq!(note_name_keys(&path("Assets/photo.png")), ["photo.png"]);
        assert_eq!(
            target_name_keys("reports/report.md"),
            ["report.md", "report"]
        );
        assert_eq!(target_name_keys("./report.md"), ["report.md", "report"]);
        assert_eq!(target_name_keys("report"), ["report"]);
    }

    #[test]
    fn removes_notes_from_every_map() {
        let mut index = index(&["Folder/Note.md"]);
        index.remove(&path("Folder/Note.md"));
        let source = path("Daily/Source.md");
        assert!(index.resolve(&source, "Folder/Note").is_none());
        assert!(index.resolve(&source, "Note").is_none());
    }

    #[test]
    fn name_keys_fold_names_and_strip_one_markdown_extension() {
        assert_eq!(name_keys("ΟΣ.md"), ["οσ.md", "οσ"]);
        assert_eq!(name_keys("Ος.md"), ["οσ.md", "οσ"]);
        assert_eq!(name_keys("οσ"), ["οσ"]);
        assert_eq!(name_keys("Note.MD"), ["note.md", "note"]);
        assert_eq!(name_keys("photo.png"), ["photo.png"]);
    }
}
