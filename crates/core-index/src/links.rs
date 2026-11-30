//! Backlinks and unresolved links.
//!
//! Links are stored by their folded target, so the work of deciding which notes point at a note
//! happens only when a panel asks for it. Resolution is a pure function of the indexed paths, which
//! keeps `upsert`, `remove` and `rename` cheap and makes the result follow renames automatically.

use crate::Index;
use crate::fold::fold;
use core_vault::VaultPath;

/// A note that links to the one asked about, and the line that does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Note that holds the link.
    pub source: VaultPath,
    /// 1-based line of the link in that note.
    pub line: usize,
    /// The line, trimmed and clipped around the link.
    pub context: String,
}

/// A link whose target does not exist in the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedLink {
    /// Note that holds the link.
    pub source: VaultPath,
    /// Target as written.
    pub target: String,
    /// 1-based line of the link in that note.
    pub line: usize,
}

impl Index {
    /// Notes that link to `path`, one entry per link occurrence.
    ///
    /// Entries are ordered by source path, case-insensitively, then by line. The result is empty
    /// when `path` is not indexed.
    pub fn backlinks(&self, path: &VaultPath) -> Vec<Backlink> {
        if !self.notes.contains_key(path) {
            return Vec::new();
        }
        let stem = note_stem(path);
        let Some(targets) = self.targets_by_stem.get(&stem) else {
            return Vec::new();
        };

        let mut sources = std::collections::BTreeSet::new();
        for target in targets {
            if self
                .paths
                .resolve(target)
                .is_some_and(|resolved| resolved == path)
                && let Some(linkers) = self.sources_by_target.get(target)
            {
                sources.extend(linkers.iter().cloned());
            }
        }

        let mut backlinks = Vec::new();
        for source in sources {
            let Some(note) = self.notes.get(&source) else {
                continue;
            };
            for link in &note.links {
                if self.paths.resolve(&link.target) == Some(path) {
                    backlinks.push(Backlink {
                        source: source.clone(),
                        line: link.line,
                        context: link.context.clone(),
                    });
                }
            }
        }
        backlinks.sort_by(|left, right| {
            fold(left.source.as_str())
                .cmp(&fold(right.source.as_str()))
                .then_with(|| left.line.cmp(&right.line))
        });
        backlinks
    }

    /// Number of backlink occurrences `backlinks` would return.
    pub fn backlink_count(&self, path: &VaultPath) -> usize {
        self.backlinks(path).len()
    }

    /// Every link in the index whose target does not resolve to a note.
    ///
    /// Only indexed entries can resolve a target. Attachments are not indexed in this iteration,
    /// so an embed such as `![[image.png]]` is reported until the caller indexes the file.
    ///
    /// Ordered by source path, then by line.
    pub fn unresolved_links(&self) -> Vec<UnresolvedLink> {
        let mut unresolved = Vec::new();
        for (source, note) in &self.notes {
            for link in &note.links {
                if self.paths.resolve(&link.target).is_none() {
                    unresolved.push(UnresolvedLink {
                        source: source.clone(),
                        target: link.target.clone(),
                        line: link.line,
                    });
                }
            }
        }
        unresolved
    }
}

/// Folded stem of a note path; every target that can resolve to the note carries this stem.
fn note_stem(path: &VaultPath) -> String {
    let name = path.file_name();
    if path.is_markdown() {
        fold(&name[..name.len() - 3])
    } else {
        fold(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Index;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    #[test]
    fn counts_one_entry_per_link_occurrence() {
        let mut index = Index::new();
        index.upsert(
            path("Daily/One.md"),
            "[[Target]] and [[Target]]\n\nAgain [[target|alias]].\n",
        );
        index.upsert(path("Target.md"), "Body.\n");

        let backlinks = index.backlinks(&path("Target.md"));
        assert_eq!(backlinks.len(), 3);
        assert_eq!(backlinks[0].line, 1);
        assert_eq!(backlinks[1].line, 1);
        assert_eq!(backlinks[2].line, 3);
        assert_eq!(index.backlink_count(&path("Target.md")), 3);
        assert_eq!(index.backlink_count(&path("Missing.md")), 0);
    }

    #[test]
    fn reports_links_whose_target_is_not_indexed() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "See [[Missing note]] on line one.\n");
        let unresolved = index.unresolved_links();
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].source.as_str(), "Note.md");
        assert_eq!(unresolved[0].target, "Missing note");
        assert_eq!(unresolved[0].line, 1);
    }
}
