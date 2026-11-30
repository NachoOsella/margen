//! Resolution of wikilink targets to vault paths.
//!
//! The rules follow Obsidian: a target matches an exact vault path, with or without the `.md`
//! extension, and otherwise a file stem. Stems are matched case-insensitively; when a stem names
//! more than one note, the shortest path wins and remaining ties break alphabetically, so the
//! resolution is stable between runs.

use std::collections::{BTreeSet, HashMap};

use core_vault::VaultPath;

use crate::fold::fold;

#[derive(Debug, Default)]
pub(crate) struct PathIndex {
    /// Folded full path and folded path without `.md` -> the notes with that key.
    by_path: HashMap<String, BTreeSet<VaultPath>>,
    /// Folded file stem -> the notes with that stem.
    by_stem: HashMap<String, BTreeSet<VaultPath>>,
}

impl PathIndex {
    pub(crate) fn insert(&mut self, path: &VaultPath) {
        for key in path_keys(path) {
            self.by_path.entry(key).or_default().insert(path.clone());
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
        remove_from(&mut self.by_stem, &note_stem(path), path);
    }

    /// Resolve a wikilink target as written, without its heading and alias.
    pub(crate) fn resolve(&self, target: &str) -> Option<&VaultPath> {
        let target = target.trim();
        if target.is_empty() {
            return None;
        }
        let key = fold(target);
        if let Some(path) = self.by_path.get(&key).and_then(shortest) {
            return Some(path);
        }
        self.by_stem.get(&target_stem(&key)).and_then(shortest)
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

fn shortest(paths: &BTreeSet<VaultPath>) -> Option<&VaultPath> {
    paths
        .iter()
        .min_by_key(|path| (path.as_str().len(), path.as_str()))
}

/// Keys a note is reachable by: its full path and, for Markdown, the path without `.md`.
fn path_keys(path: &VaultPath) -> Vec<String> {
    let full = fold(path.as_str());
    let mut keys = vec![full.clone()];
    if path.is_markdown() {
        keys.push(full[..full.len() - 3].to_string());
    }
    keys
}

/// Folded stem of a note: the file name without the `.md` extension.
fn note_stem(path: &VaultPath) -> String {
    let name = path.file_name();
    if path.is_markdown() {
        fold(&name[..name.len() - 3])
    } else {
        fold(name)
    }
}

/// Folded stem of a link target. `fold` already lowercased it, so `.md` is lowercase here.
pub(crate) fn target_stem(target: &str) -> String {
    let name = target.rsplit('/').next().unwrap_or(target);
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(paths: &[&str]) -> PathIndex {
        let mut index = PathIndex::default();
        for path in paths {
            index.insert(&VaultPath::new(path).unwrap());
        }
        index
    }

    #[test]
    fn resolves_full_paths_with_or_without_the_extension() {
        let index = index(&["Pitches/Example.md", "Welcome.md"]);
        assert_eq!(
            index.resolve("Pitches/Example").unwrap().as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(
            index.resolve("Pitches/Example.md").unwrap().as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(
            index.resolve("pitches/EXAMPLE.MD").unwrap().as_str(),
            "Pitches/Example.md"
        );
        assert_eq!(index.resolve("Welcome").unwrap().as_str(), "Welcome.md");
    }

    #[test]
    fn falls_back_to_a_case_insensitive_stem() {
        let index = index(&["Notes/UX/Affordances.md", "index/SKILL.md"]);
        assert_eq!(
            index.resolve("affordances").unwrap().as_str(),
            "Notes/UX/Affordances.md"
        );
        assert_eq!(
            index.resolve("skill.md").unwrap().as_str(),
            "index/SKILL.md"
        );
        assert!(index.resolve("missing").is_none());
        assert!(index.resolve("  ").is_none());
    }

    #[test]
    fn prefers_the_shortest_path_when_a_stem_is_ambiguous() {
        let index = index(&["Long/Folder/Note.md", "Note.md", "Also/Note.md"]);
        assert_eq!(index.resolve("Note").unwrap().as_str(), "Note.md");
        assert_eq!(index.resolve("Also/Note").unwrap().as_str(), "Also/Note.md");
    }

    #[test]
    fn removes_notes_from_both_maps() {
        let mut index = index(&["Folder/Note.md"]);
        let path = VaultPath::new("Folder/Note.md").unwrap();
        index.remove(&path);
        assert!(index.resolve("Folder/Note").is_none());
        assert!(index.resolve("Note").is_none());
    }
}
