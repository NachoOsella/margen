//! Tag counts, with nested tags counted the way Obsidian shows them.
//!
//! A note tagged `#area/ux` contributes one to `area/ux` and one to `area`. Identity is
//! case-insensitive, so `#Draft` and `#draft` are the same tag, and a note counts once for a tag
//! even when it names both the tag and a subtag.

use std::collections::{BTreeMap, HashSet};

use crate::Index;
use crate::fold::fold;

/// The identity the index folds a tag to.
///
/// `#Area/UX` and `#area/ux` are one tag; a view that nests or deduplicates tags keys them by
/// this value and shows the first spelling the vault used.
pub fn canonical_tag(tag: &str) -> String {
    fold(tag)
}

/// A tag and how many notes carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCount {
    /// First spelling seen, without the leading `#`.
    pub tag: String,
    /// Notes whose tags include this tag or a nested tag under it.
    pub count: usize,
}

impl Index {
    /// Every tag in the vault, most used first, ties by tag name.
    pub fn tags(&self) -> Vec<TagCount> {
        let mut counts: BTreeMap<String, TagCount> = BTreeMap::new();
        for note in self.notes.values() {
            let mut seen = HashSet::new();
            for tag in &note.tags {
                for prefix in prefixes(tag) {
                    if !seen.insert(fold(prefix)) {
                        continue;
                    }
                    counts
                        .entry(fold(prefix))
                        .or_insert_with(|| TagCount {
                            tag: prefix.to_string(),
                            count: 0,
                        })
                        .count += 1;
                }
            }
        }
        let mut tags: Vec<TagCount> = counts.into_values().collect();
        tags.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| fold(&left.tag).cmp(&fold(&right.tag)))
        });
        tags
    }
}

fn prefixes(tag: &str) -> impl Iterator<Item = &str> {
    tag.match_indices('/')
        .map(|(index, _)| &tag[..index])
        .chain(std::iter::once(tag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Index;
    use core_vault::VaultPath;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn count(index: &Index, tag: &str) -> usize {
        index
            .tags()
            .into_iter()
            .find(|entry| entry.tag.eq_ignore_ascii_case(tag))
            .map_or(0, |entry| entry.count)
    }

    #[test]
    fn counts_nested_prefixes_once_per_note() {
        let mut index = Index::new();
        index.upsert(path("One.md"), "#area/ux #area/ux #other\n");
        index.upsert(path("Two.md"), "#Area/UX/deep\n");

        assert_eq!(count(&index, "area"), 2);
        assert_eq!(count(&index, "area/ux"), 2);
        assert_eq!(count(&index, "area/ux/deep"), 1);
        assert_eq!(count(&index, "other"), 1);
        assert_eq!(count(&index, "missing"), 0);

        let tags = index.tags();
        assert_eq!(
            tags[0],
            TagCount {
                tag: "area".into(),
                count: 2
            }
        );
    }

    #[test]
    fn canonical_tags_ignore_case_and_final_sigma() {
        assert_eq!(canonical_tag("Area/UX"), "area/ux");
        assert_eq!(canonical_tag("ΟΣ"), canonical_tag("ος"));
        assert_ne!(canonical_tag("area"), canonical_tag("areas"));
    }

    #[test]
    fn counts_frontmatter_tags_and_body_tags_together() {
        let mut index = Index::new();
        index.upsert(
            path("Note.md"),
            "---\ntags: [Work/Deep, draft]\n---\n\n#work\n",
        );
        assert_eq!(count(&index, "work"), 1);
        assert_eq!(count(&index, "work/deep"), 1);
        assert_eq!(count(&index, "draft"), 1);
    }
}
