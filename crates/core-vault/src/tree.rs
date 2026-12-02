use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::time::SystemTime;

use crate::{Entry, VaultPath};

/// The order within each group of sibling folders or files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    NameAsc,
    NameDesc,
    ModifiedDesc,
    ModifiedAsc,
}

/// Controls which files appear in a [`VaultTree`] and how they are ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeOptions {
    /// Include files that are not Markdown notes, such as images and PDFs. Folders always
    /// appear, even when they hold no note.
    pub include_attachments: bool,
    pub sort: SortOrder,
}

/// The file explorer's tree, built from a [`Storage::list`](crate::Storage::list) result.
///
/// Every folder lists its folders first, then its files. By default, names use case-insensitive
/// natural order: `Note 2` sorts before `Note 10`, and `apple` before `Banana`.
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
        let mut tree = Self {
            children: root.into_nodes(""),
        };
        tree.resort(options.sort);
        tree
    }

    /// Reorders all siblings, leaving unknown modification dates last in either date order.
    pub fn resort(&mut self, order: SortOrder) {
        sort_nodes(&mut self.children, order);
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
        let mut nodes = Vec::with_capacity(self.directories.len() + self.files.len());
        for (name, directory) in self.directories {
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
        nodes.extend(self.files.into_iter().map(|entry| Node {
            path: entry.path,
            is_dir: false,
            size: entry.size,
            modified: entry.modified,
            children: Vec::new(),
        }));
        nodes
    }
}

fn sort_nodes(nodes: &mut [Node], order: SortOrder) {
    nodes.sort_by(|a, b| {
        let name = || natural_cmp(a.path.file_name(), b.path.file_name());
        b.is_dir.cmp(&a.is_dir).then_with(|| match order {
            SortOrder::NameAsc => name(),
            SortOrder::NameDesc => name().reverse(),
            SortOrder::ModifiedDesc | SortOrder::ModifiedAsc => a
                .modified
                .is_none()
                .cmp(&b.modified.is_none())
                .then_with(|| match order {
                    SortOrder::ModifiedDesc => b.modified.cmp(&a.modified),
                    _ => a.modified.cmp(&b.modified),
                })
                .then_with(name),
        })
    });
    for node in nodes {
        sort_nodes(&mut node.children, order);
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

/// Case-insensitive natural comparison: digit runs compare by value, then by the length of the
/// run (leading zeros), everything else by lowercase character. If one semantic stream is a
/// prefix of the other, the shorter one wins; the exact bytes break a tie only once both streams
/// are exhausted, which keeps the order total even when case folding changes byte lengths.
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
            let ordering = compare_numbers(a_digits, b_digits)
                .then_with(|| a_digits.len().cmp(&b_digits.len()));
            if ordering != Ordering::Equal {
                return ordering;
            }
            // Equal value and length means the runs are identical, so both can be skipped.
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
    if a_index == a.len() && b_index == b.len() {
        a.cmp(b)
    } else if a_index == a.len() {
        // The shorter semantic stream is a prefix of the other.
        Ordering::Less
    } else {
        Ordering::Greater
    }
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
                ..TreeOptions::default()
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
    fn builds_and_resorts_nested_siblings_in_each_order() {
        use std::time::{Duration, UNIX_EPOCH};

        let mut entries = [
            directory("Zeta"),
            directory("Alpha"),
            file("root.md"),
            file("Alpha/Note 2.md"),
            file("Alpha/Note 10.md"),
            file("Alpha/Older.md"),
            file("Alpha/Absent.md"),
        ];
        let recent = Some(UNIX_EPOCH + Duration::from_secs(1));
        entries[0].modified = recent;
        entries[1].modified = Some(UNIX_EPOCH);
        entries[3].modified = recent;
        entries[4].modified = recent;
        entries[5].modified = Some(UNIX_EPOCH);

        let mut resorted = VaultTree::build(&entries);
        for (sort, folders, files) in [
            (
                SortOrder::NameAsc,
                ["Alpha", "Zeta"],
                ["Absent.md", "Note 2.md", "Note 10.md", "Older.md"],
            ),
            (
                SortOrder::NameDesc,
                ["Zeta", "Alpha"],
                ["Older.md", "Note 10.md", "Note 2.md", "Absent.md"],
            ),
            (
                SortOrder::ModifiedDesc,
                ["Zeta", "Alpha"],
                ["Note 2.md", "Note 10.md", "Older.md", "Absent.md"],
            ),
            (
                SortOrder::ModifiedAsc,
                ["Alpha", "Zeta"],
                ["Older.md", "Note 2.md", "Note 10.md", "Absent.md"],
            ),
        ] {
            let built = VaultTree::build_with(
                &entries,
                TreeOptions {
                    sort,
                    ..TreeOptions::default()
                },
            );
            resorted.resort(sort);
            assert_eq!(built, resorted);
            assert_eq!(names(built.children()), [folders[0], folders[1], "root.md"]);
            let alpha = built
                .children()
                .iter()
                .find(|node| node.path.as_str() == "Alpha")
                .unwrap();
            assert_eq!(names(&alpha.children), files);
        }
    }

    #[test]
    fn natural_order_compares_numbers_by_value() {
        assert_eq!(natural_cmp("Note 2", "Note 10"), Ordering::Less);
        assert_eq!(natural_cmp("Note 10", "Note 2"), Ordering::Greater);
        assert_eq!(natural_cmp("2026-08-10", "2026-08-11"), Ordering::Less);
        // Equal values still order by the run length, so leading zeros never form a cycle.
        assert_eq!(natural_cmp("a2", "a02"), Ordering::Less);
    }

    #[test]
    fn natural_order_handles_case_folding_that_changes_byte_lengths() {
        // U+212A KELVIN SIGN lowercases to ASCII k but takes three bytes. Comparing byte
        // lengths after the semantic streams ended used to make these three names cycle.
        let kelvin = "\u{212a}";
        assert_eq!(natural_cmp(kelvin, "kaaa"), Ordering::Less);
        assert_eq!(natural_cmp("kaaa", "kz"), Ordering::Less);
        assert_eq!(natural_cmp("kz", kelvin), Ordering::Greater);
    }

    #[test]
    fn natural_order_is_total_and_transitive() {
        let names = [
            "",
            "0",
            "00",
            "01",
            "1",
            "2",
            "10",
            "a",
            "A",
            "a0",
            "a00",
            "a000",
            "a0000",
            "a0aaa",
            "a0b",
            "a0z",
            "a1",
            "a01",
            "a001",
            "a1b",
            "a10",
            "a2",
            "a02",
            "a000b",
            "a0bbb",
            "a-b",
            "a b",
            "aΩ",
            "apple",
            "Banana",
            "K",
            "\u{212a}",
            "kaaa",
            "kz",
            "Note 2",
            "Note 10",
            "note 02",
            "2026-08-10",
            "2026-08-11",
            "z",
            "Z",
        ];

        for a in names {
            for b in names {
                assert_eq!(
                    natural_cmp(a, b),
                    natural_cmp(b, a).reverse(),
                    "antisymmetry failed for {a:?} and {b:?}"
                );
            }
        }

        for a in names {
            for b in names {
                for c in names {
                    if natural_cmp(a, b) != Ordering::Greater
                        && natural_cmp(b, c) != Ordering::Greater
                    {
                        assert_ne!(
                            natural_cmp(a, c),
                            Ordering::Greater,
                            "transitivity failed: {a:?} <= {b:?} <= {c:?}"
                        );
                    }
                    if natural_cmp(a, b) == Ordering::Less && natural_cmp(b, c) == Ordering::Less {
                        assert_eq!(
                            natural_cmp(a, c),
                            Ordering::Less,
                            "strict transitivity failed: {a:?} < {b:?} < {c:?}"
                        );
                    }
                }
            }
        }
    }
}
