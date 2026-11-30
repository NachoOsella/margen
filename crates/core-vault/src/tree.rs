use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::time::SystemTime;

use crate::{Entry, VaultPath};

/// Controls which files appear in a [`VaultTree`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeOptions {
    /// Include files that are not Markdown notes, such as images and PDFs. Folders always
    /// appear, even when they hold no note.
    pub include_attachments: bool,
}

/// The file explorer's tree, built from a [`Storage::list`](crate::Storage::list) result.
///
/// Every folder lists its folders first, then its files, each in case-insensitive natural
/// order (as Obsidian does): `Note 2` sorts before `Note 10`, and `apple` before `Banana`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultTree {
    children: Vec<Node>,
}

impl VaultTree {
    /// Builds a tree with Markdown notes and folders only.
    pub fn build(entries: &[Entry]) -> Self {
        Self::build_with(entries, TreeOptions::default())
    }

    /// Builds a tree with the given options.
    pub fn build_with(entries: &[Entry], options: TreeOptions) -> Self {
        let mut root = Directory::default();
        for entry in entries {
            root.insert(entry, options);
        }
        Self {
            children: root.into_nodes(""),
        }
    }

    /// The top-level folders and files, sorted for display.
    pub fn children(&self) -> &[Node] {
        &self.children
    }
}

/// A folder or file in a [`VaultTree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Path relative to the vault root.
    pub path: VaultPath,
    /// Whether the node is a folder.
    pub is_dir: bool,
    /// Size in bytes for files; `0` for folders.
    pub size: u64,
    /// Last modification time when the listing reported one.
    pub modified: Option<SystemTime>,
    /// Sorted children of a folder; empty for files.
    pub children: Vec<Node>,
}

/// Builds nested folders before sorting them, because listings arrive in any order and may
/// omit a folder entry when the storage only reports files.
#[derive(Default)]
struct Directory {
    entry: Option<Entry>,
    directories: BTreeMap<String, Directory>,
    files: Vec<Entry>,
}

impl Directory {
    fn insert(&mut self, entry: &Entry, options: TreeOptions) {
        let segments: Vec<&str> = entry.path.as_str().split('/').collect();
        let mut directory = self;
        for (index, segment) in segments.iter().enumerate() {
            if index + 1 < segments.len() {
                directory = directory
                    .directories
                    .entry((*segment).to_owned())
                    .or_default();
                continue;
            }

            if entry.is_dir {
                directory
                    .directories
                    .entry((*segment).to_owned())
                    .or_default()
                    .entry
                    .get_or_insert_with(|| entry.clone());
            } else if options.include_attachments || entry.path.is_markdown() {
                directory.files.push(entry.clone());
            }
        }
    }

    fn into_nodes(self, parent: &str) -> Vec<Node> {
        let mut directories: Vec<(String, Directory)> = self.directories.into_iter().collect();
        directories.sort_by(|(a, _), (b, _)| natural_cmp(a, b));

        let mut files = self.files;
        files.sort_by(|a, b| natural_cmp(a.path.file_name(), b.path.file_name()));

        let mut nodes = Vec::with_capacity(directories.len() + files.len());
        for (name, directory) in directories {
            let (size, modified) = directory
                .entry
                .as_ref()
                .map_or((0, None), |entry| (entry.size, entry.modified));
            let path = child_path(parent, &name);
            let children = directory.into_nodes(path.as_str());
            nodes.push(Node {
                path,
                is_dir: true,
                size,
                modified,
                children,
            });
        }
        nodes.extend(files.into_iter().map(|entry| Node {
            path: entry.path,
            is_dir: false,
            size: entry.size,
            modified: entry.modified,
            children: Vec::new(),
        }));
        nodes
    }
}

fn child_path(parent: &str, name: &str) -> VaultPath {
    let raw = if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    };
    VaultPath::new(&raw).expect("segments came from a valid vault path")
}

/// Case-insensitive natural comparison: digit runs compare by value, everything else by
/// lowercase character. Ties fall back to the exact bytes so the order is deterministic.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a_index, mut b_index) = (0, 0);
    while a_index < a.len() && b_index < b.len() {
        let a_rest = &a[a_index..];
        let b_rest = &b[b_index..];
        let (a_char, a_len) = next_char(a_rest);
        let (b_char, b_len) = next_char(b_rest);

        if a_char.is_ascii_digit() && b_char.is_ascii_digit() {
            let a_digits = digit_run(a_rest);
            let b_digits = digit_run(b_rest);
            let ordering = compare_numbers(a_digits, b_digits);
            if ordering != Ordering::Equal {
                return ordering;
            }
            // Numerically equal runs can differ in leading zeros; keep comparing after them.
            a_index += a_digits.len();
            b_index += b_digits.len();
        } else {
            let ordering = lowercase(a_char).cmp(&lowercase(b_char));
            if ordering != Ordering::Equal {
                return ordering;
            }
            a_index += a_len;
            b_index += b_len;
        }
    }
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn next_char(text: &str) -> (char, usize) {
    let character = text.chars().next().expect("the slice is not empty");
    (character, character.len_utf8())
}

fn lowercase(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

fn digit_run(text: &str) -> &str {
    let end = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    &text[..end]
}

fn compare_numbers(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(path: &str) -> Entry {
        Entry::directory(VaultPath::new(path).unwrap(), None)
    }

    fn file(path: &str) -> Entry {
        Entry::file(VaultPath::new(path).unwrap(), 1, None)
    }

    fn names(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(|node| node.path.file_name()).collect()
    }

    #[test]
    fn sorts_folders_first_and_files_in_natural_order() {
        let entries = [
            file("Welcome.md"),
            file("Note 10.md"),
            directory("Zeta"),
            file("note 2.md"),
            directory("alpha"),
            file("Note 1.md"),
            file("banana.md"),
            file("Apple.md"),
        ];
        let tree = VaultTree::build(&entries);
        assert_eq!(
            names(tree.children()),
            [
                "alpha",
                "Zeta",
                "Apple.md",
                "banana.md",
                "Note 1.md",
                "note 2.md",
                "Note 10.md",
                "Welcome.md"
            ]
        );
    }

    #[test]
    fn keeps_empty_folders_and_builds_missing_parents() {
        let entries = [directory("Assets"), file("Notes/UX/Hierarchy.md")];
        let tree = VaultTree::build(&entries);
        assert_eq!(names(tree.children()), ["Assets", "Notes"]);

        let notes = &tree.children()[1];
        assert_eq!(names(&notes.children), ["UX"]);
        let ux = &notes.children[0];
        assert_eq!(names(&ux.children), ["Hierarchy.md"]);
        assert_eq!(ux.children[0].path.as_str(), "Notes/UX/Hierarchy.md");
        assert!(!ux.children[0].is_dir);
    }

    #[test]
    fn hides_non_markdown_files_unless_attachments_are_requested() {
        let entries = [
            file("Notes/Photo.PNG"),
            file("Notes/note.md"),
            file("Notes/README"),
            directory("Notes"),
        ];

        let notes_only = VaultTree::build(&entries);
        assert_eq!(names(&notes_only.children()[0].children), ["note.md"]);

        let with_attachments = VaultTree::build_with(
            &entries,
            TreeOptions {
                include_attachments: true,
            },
        );
        assert_eq!(
            names(&with_attachments.children()[0].children),
            ["note.md", "Photo.PNG", "README"]
        );
    }

    #[test]
    fn sorts_nested_folders_like_the_top_level() {
        let entries = [
            file("Notes/UX/b.md"),
            file("Notes/UX/a.md"),
            directory("Notes/UX"),
            directory("Notes"),
        ];
        let tree = VaultTree::build(&entries);
        let notes = &tree.children()[0];
        assert_eq!(names(&notes.children), ["UX"]);
        assert_eq!(names(&notes.children[0].children), ["a.md", "b.md"]);
    }

    #[test]
    fn natural_order_compares_numbers_by_value() {
        assert_eq!(natural_cmp("Note 2", "Note 10"), Ordering::Less);
        assert_eq!(natural_cmp("Note 10", "Note 2"), Ordering::Greater);
        assert_eq!(natural_cmp("2026-08-10", "2026-08-11"), Ordering::Less);
        // Numerically equal digit runs fall back to the exact bytes, so the order is stable.
        assert_eq!(natural_cmp("a02", "a2"), Ordering::Greater);
    }
}
