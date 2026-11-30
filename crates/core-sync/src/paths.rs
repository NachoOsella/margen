use std::collections::{BTreeMap, BTreeSet};

use core_vault::VaultPath;
use unicode_normalization::UnicodeNormalization;

/// Conservative identity key for collision detection.
///
/// Unicode NFC makes `Café` and `Cafe\u{301}` the same path, matching file systems that
/// normalize names. ASCII case folding then makes `Note.md` and `note.md` the same key. Non-ASCII
/// case pairs are left distinct rather than guessed at, because the sync contract only promises
/// canonical normalization and ASCII case.
pub(crate) fn identity(text: &str) -> String {
    text.nfc().collect::<String>().to_ascii_lowercase()
}

/// The proper ancestor directories of a path, from the root down: `a/b/c.md` yields `a` and `a/b`.
pub(crate) fn ancestors(path: &VaultPath) -> impl Iterator<Item = &str> {
    path.as_str()
        .match_indices('/')
        .map(|(index, _)| &path.as_str()[..index])
}

/// Known file and directory paths, indexed for alias and file-versus-directory checks.
#[derive(Clone, Debug, Default)]
pub(crate) struct PathSet {
    /// Identity key of a file path to the exact spellings seen.
    files: BTreeMap<String, BTreeSet<VaultPath>>,
    /// Identity key of a directory path to the exact spellings seen.
    dirs: BTreeMap<String, BTreeSet<String>>,
}

impl PathSet {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn insert(&mut self, path: &VaultPath) {
        let key = identity(path.as_str());
        for ancestor in ancestors(path) {
            self.dirs
                .entry(identity(ancestor))
                .or_default()
                .insert(ancestor.to_owned());
        }
        self.files.entry(key).or_default().insert(path.clone());
    }

    /// Whether `path` would collide with a known path: the same identity key, a directory
    /// spelled differently, a file where one of its parents must be a directory, or a directory
    /// where it wants to be a file.
    pub(crate) fn collides(&self, path: &VaultPath) -> bool {
        let key = identity(path.as_str());
        if self.files.contains_key(&key) || self.dirs.contains_key(&key) {
            return true;
        }
        self.has_file_ancestor(path) || self.has_aliased_dir_ancestor(path)
    }

    /// Whether a proper ancestor of `path` is a known file, so no name below that ancestor can
    /// be used as a file.
    pub(crate) fn has_file_ancestor(&self, path: &VaultPath) -> bool {
        ancestors(path).any(|ancestor| self.files.contains_key(&identity(ancestor)))
    }

    /// Whether one of `path`'s directories is known under another spelling or under two
    /// spellings.
    pub(crate) fn has_aliased_dir_ancestor(&self, path: &VaultPath) -> bool {
        ancestors(path).any(|ancestor| {
            self.dirs
                .get(&identity(ancestor))
                .is_some_and(|names| names.len() > 1 || !names.contains(ancestor))
        })
    }

    /// Whether the directory that would hold `path` is blocked, so changing the file name cannot
    /// help.
    pub(crate) fn has_blocked_ancestor(&self, path: &VaultPath) -> bool {
        self.has_file_ancestor(path) || self.has_aliased_dir_ancestor(path)
    }

    /// Identity keys of directory paths that are known under more than one spelling.
    pub(crate) fn dir_alias_keys(&self) -> BTreeSet<String> {
        self.dirs
            .iter()
            .filter(|(_, names)| names.len() > 1)
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Groups of two or more exact paths that share an identity key.
    pub(crate) fn alias_groups(&self) -> impl Iterator<Item = &BTreeSet<VaultPath>> {
        self.files.values().filter(|paths| paths.len() > 1)
    }

    /// Pairs of a known file and a known descendant that needs the same name as a directory.
    pub(crate) fn file_dir_pairs(&self) -> Vec<(VaultPath, VaultPath)> {
        let mut pairs = Vec::new();
        for descendants in self.files.values() {
            for descendant in descendants {
                for ancestor in ancestors(descendant) {
                    if let Some(files) = self.files.get(&identity(ancestor)) {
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
