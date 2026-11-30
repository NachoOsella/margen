use std::collections::{BTreeMap, BTreeSet};

use core_vault::VaultPath;

/// Case fold a path component for alias detection.
///
/// The final sigma maps to the medial one, as Unicode case folding does, so two names that differ
/// only by the Greek sigma form compare equal. File systems that are case-insensitive also treat
/// the case-folded names as one entry.
pub(crate) fn fold(text: &str) -> String {
    fn fold_char(character: char) -> impl Iterator<Item = char> {
        let character = if character == 'ς' { 'σ' } else { character };
        character.to_lowercase()
    }
    text.chars().flat_map(fold_char).collect()
}

/// The proper ancestor directories of a path, from the root down: `a/b/c.md` yields `a` and `a/b`.
pub(crate) fn ancestors(path: &VaultPath) -> impl Iterator<Item = &str> {
    path.as_str()
        .match_indices('/')
        .map(|(index, _)| &path.as_str()[..index])
}

/// Known file and directory paths, indexed for case-alias and file-versus-directory checks.
#[derive(Clone, Debug, Default)]
pub(crate) struct PathSet {
    /// Case-folded file path to the exact spellings seen.
    files: BTreeMap<String, BTreeSet<VaultPath>>,
    /// Case-folded directory path to the exact spellings seen.
    dirs: BTreeMap<String, BTreeSet<String>>,
}

impl PathSet {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn insert(&mut self, path: &VaultPath) {
        let key = fold(path.as_str());
        for ancestor in ancestors(path) {
            self.dirs
                .entry(fold(ancestor))
                .or_default()
                .insert(ancestor.to_owned());
        }
        self.files.entry(key).or_default().insert(path.clone());
    }

    /// Whether `path` would collide with a known path: the same name ignoring case, a directory
    /// spelled differently, a file where one of its parents must be a directory, or a directory
    /// where it wants to be a file.
    pub(crate) fn collides(&self, path: &VaultPath) -> bool {
        let key = fold(path.as_str());
        if self.files.contains_key(&key) || self.dirs.contains_key(&key) {
            return true;
        }
        self.has_file_ancestor(path) || self.has_aliased_dir_ancestor(path)
    }

    /// Whether a proper ancestor of `path` is a known file, so no name below that ancestor can
    /// be used as a file.
    pub(crate) fn has_file_ancestor(&self, path: &VaultPath) -> bool {
        ancestors(path).any(|ancestor| self.files.contains_key(&fold(ancestor)))
    }

    /// Whether one of `path`'s directories is known under another spelling or under two
    /// spellings.
    pub(crate) fn has_aliased_dir_ancestor(&self, path: &VaultPath) -> bool {
        ancestors(path).any(|ancestor| {
            self.dirs
                .get(&fold(ancestor))
                .is_some_and(|names| names.len() > 1 || !names.contains(ancestor))
        })
    }

    /// Whether the directory that would hold `path` is blocked, so changing the file name cannot
    /// help.
    pub(crate) fn has_blocked_ancestor(&self, path: &VaultPath) -> bool {
        self.has_file_ancestor(path) || self.has_aliased_dir_ancestor(path)
    }

    /// Case-folded directory paths that are known under more than one spelling.
    pub(crate) fn dir_alias_keys(&self) -> BTreeSet<String> {
        self.dirs
            .iter()
            .filter(|(_, names)| names.len() > 1)
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Groups of two or more exact paths that differ only by case.
    pub(crate) fn alias_groups(&self) -> impl Iterator<Item = &BTreeSet<VaultPath>> {
        self.files.values().filter(|paths| paths.len() > 1)
    }

    /// Pairs of a known file and a known descendant that needs the same name as a directory.
    pub(crate) fn file_dir_pairs(&self) -> Vec<(VaultPath, VaultPath)> {
        let mut pairs = Vec::new();
        for descendants in self.files.values() {
            for descendant in descendants {
                for ancestor in ancestors(descendant) {
                    if let Some(files) = self.files.get(&fold(ancestor)) {
                        for file in files {
                            pairs.push((file.clone(), descendant.clone()));
                        }
                    }
                }
            }
        }
        pairs
    }
}
