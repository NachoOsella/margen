//! Backlinks, inbound occurrences and unresolved links.
//!
//! Links are stored by their folded target, so the work of deciding which notes point at a note
//! happens only when a panel asks for it. The reverse lookup groups targets by basename, with and
//! without one `.md`, and then confirms each candidate with the resolver; relative and
//! slash-qualified links are found too. Resolution is a pure function of the indexed paths and the
//! source note, which keeps `upsert`, `remove` and `rename` cheap and makes the result follow
//! renames and competing notes automatically.

use std::collections::BTreeSet;
use std::ops::Range;

use core_markdown::LinkOccurrence;
use core_vault::VaultPath;

use crate::Index;
use crate::fold::{Folded, fold};
use crate::note::Note;
use crate::paths::{note_name_keys, path_keys};
use crate::text::{clip, line_of, line_span};

/// Bytes kept from the line around a link in a backlink context.
const CONTEXT_BYTES: usize = 240;

/// Unlinked mentions kept per source note.
pub const MENTIONS_PER_NOTE: usize = 3;

/// A note that links to the one asked about, and the line that does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Note that holds the link.
    pub source: VaultPath,
    /// 1-based line of the link in that note.
    pub line: usize,
    /// The line, trimmed and clipped around the link.
    pub context: String,
    /// Byte range of the link inside `context`, for highlighting the mention.
    pub highlight: Range<usize>,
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
    /// Entries are ordered by source path, case-insensitively, then by the link's position. The
    /// result is empty when `path` is not indexed.
    pub fn backlinks(&self, path: &VaultPath) -> Vec<Backlink> {
        self.inbound_occurrences(path)
            .into_iter()
            .filter_map(|(source, occurrence)| {
                let note = self.notes.get(&source)?;
                let (line, context, highlight) = position(note, &occurrence.span);
                Some(Backlink {
                    source,
                    line,
                    context,
                    highlight,
                })
            })
            .collect()
    }

    /// Number of backlink occurrences `backlinks` would return, without building their snippets.
    ///
    /// The status bar asks for this every frame, so it counts resolution results instead of
    /// clipping a context line per occurrence.
    pub fn backlink_count(&self, path: &VaultPath) -> usize {
        if !self.notes.contains_key(path) {
            return 0;
        }
        let mut count = 0;
        for source in self.inbound_sources(path) {
            let Some(note) = self.notes.get(&source) else {
                continue;
            };
            for link in &note.links {
                if link.target.trim().is_empty() {
                    continue;
                }
                if self.paths.resolve(&source, &link.target) == Some(path) {
                    count += 1;
                }
            }
        }
        count
    }

    /// Every link occurrence that resolves to `path`, with the note that holds it.
    ///
    /// This is the raw material for an app-level rename that rewrites links: the occurrence keeps
    /// its heading, alias and source span, so the caller can replace only the target text. The
    /// index itself never edits note sources.
    ///
    /// Ordered by source path, case-insensitively, then by position.
    pub fn inbound_occurrences(&self, path: &VaultPath) -> Vec<(VaultPath, LinkOccurrence)> {
        if !self.notes.contains_key(path) {
            return Vec::new();
        }

        let mut occurrences = Vec::new();
        for source in self.inbound_sources(path) {
            let Some(note) = self.notes.get(&source) else {
                continue;
            };
            for link in &note.links {
                if link.target.trim().is_empty() {
                    continue;
                }
                if self.paths.resolve(&source, &link.target) == Some(path) {
                    occurrences.push((source.clone(), link.clone()));
                }
            }
        }
        occurrences.sort_by(|(left_source, left), (right_source, right)| {
            fold(left_source.as_str())
                .cmp(&fold(right_source.as_str()))
                // Paths that fold alike stay grouped by their exact spelling, so a view never
                // sees `A.md` and `a.md` interleaved as one source.
                .then_with(|| left_source.as_str().cmp(right_source.as_str()))
                .then_with(|| left.span.start.cmp(&right.span.start))
        });
        occurrences
    }

    /// Places in other notes that mention the title or an alias of `path` without linking to it.
    ///
    /// A mention is a whole-word, case-insensitive match in prose: code, link labels and
    /// destinations, URLs, HTML and frontmatter do not count. At most `limit` entries come back,
    /// at most [`MENTIONS_PER_NOTE`] per source note, ordered by source path then position.
    ///
    /// The scan is linear in the prose it reads. A note whose folded text lacks every name is
    /// skipped with one substring search, and `stop` is polled between notes so a caller can
    /// cancel or enforce a time budget; `complete` is false when it cut the scan short.
    pub fn unlinked_mentions(
        &self,
        path: &VaultPath,
        limit: usize,
        stop: &dyn Fn() -> bool,
    ) -> UnlinkedScan {
        let mut scan = UnlinkedScan {
            hits: Vec::new(),
            complete: true,
        };
        let Some(target) = self.notes.get(path) else {
            return scan;
        };
        let mut names: Vec<String> = std::iter::once(&target.title)
            .chain(&target.aliases)
            .map(|name| fold(name.trim()))
            .filter(|name| !name.is_empty())
            .collect();
        names.sort();
        names.dedup();
        if names.is_empty() || limit == 0 {
            return scan;
        }
        for (source, note) in &self.notes {
            if stop() {
                scan.complete = false;
                break;
            }
            if source == path {
                continue;
            }
            let folded = note.folded.text();
            if !names.iter().any(|name| folded.contains(name.as_str())) {
                continue;
            }
            for span in note_mentions(note, &names) {
                let (line, context, highlight) = position(note, &span);
                scan.hits.push(Backlink {
                    source: source.clone(),
                    line,
                    context,
                    highlight,
                });
            }
            if scan.hits.len() >= limit {
                scan.hits.truncate(limit);
                break;
            }
        }
        scan
    }

    /// Notes that can hold a link to `path`, narrowed by the folded target and name indexes.
    fn inbound_sources(&self, path: &VaultPath) -> BTreeSet<VaultPath> {
        let mut sources = BTreeSet::new();
        for key in path_keys(path) {
            if let Some(linkers) = self.sources_by_target.get(&key) {
                sources.extend(linkers.iter().cloned());
            }
        }
        for key in note_name_keys(path) {
            if let Some(targets) = self.targets_by_name.get(&key) {
                for target in targets {
                    if let Some(linkers) = self.sources_by_target.get(target) {
                        sources.extend(linkers.iter().cloned());
                    }
                }
            }
        }
        sources
    }

    /// Every link in the index whose target does not resolve to a note.
    ///
    /// Only indexed entries can resolve a target. Attachments are not indexed in this iteration,
    /// so an embed such as `![[image.png]]` is reported until the caller indexes the file.
    ///
    /// Ordered by source path, then by position.
    pub fn unresolved_links(&self) -> Vec<UnresolvedLink> {
        let mut unresolved = Vec::new();
        for (source, note) in &self.notes {
            for link in &note.links {
                if link.target.trim().is_empty() {
                    continue;
                }
                if self.paths.resolve(source, &link.target).is_none() {
                    let line = line_of(&note.line_starts, link.span.start);
                    unresolved.push(UnresolvedLink {
                        source: source.clone(),
                        target: link.target.clone(),
                        line,
                    });
                }
            }
        }
        unresolved
    }
}

/// The result of [`Index::unlinked_mentions`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnlinkedScan {
    pub hits: Vec<Backlink>,
    /// False when the caller's `stop` ended the scan before every note was read.
    pub complete: bool,
}

/// The first [`MENTIONS_PER_NOTE`] non-overlapping prose matches of `names` in `note`, in order.
fn note_mentions(note: &Note, names: &[String]) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for prose in &note.prose {
        let Some(text) = note.source.get(prose.clone()) else {
            continue;
        };
        let folded = Folded::new(text);
        let haystack = folded.text();
        // Each name contributes enough matches that overlaps cannot starve the cap.
        let per_name = MENTIONS_PER_NOTE * names.len();
        let mut local: Vec<Range<usize>> = Vec::new();
        for name in names {
            let mut from = 0;
            let mut taken = 0;
            while taken < per_name
                && let Some(at) = haystack[from..].find(name.as_str())
            {
                let start = from + at;
                let end = start + name.len();
                from = end;
                if whole_word(haystack, start, end) && !in_url(text, &folded, start..end) {
                    local.push(folded.source_range(text, start..end));
                    taken += 1;
                }
            }
        }
        local.sort_by_key(|span| span.start);
        let mut last_end = 0;
        for span in local {
            if span.start < last_end {
                continue;
            }
            last_end = span.end;
            found.push(prose.start + span.start..prose.start + span.end);
            if found.len() == MENTIONS_PER_NOTE {
                return found;
            }
        }
    }
    found
}

/// Whether the whitespace-delimited word around a match holds `://`, which marks a bare URL.
fn in_url(text: &str, folded: &Folded, range: Range<usize>) -> bool {
    let span = folded.source_range(text, range);
    let start = text[..span.start]
        .char_indices()
        .rfind(|(_, ch)| ch.is_whitespace())
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let end = text[span.end..]
        .find(char::is_whitespace)
        .map_or(text.len(), |at| span.end + at);
    text[start..end].contains("://")
}

/// Whether `folded[start..end]` is not glued to letters or digits on either side.
fn whole_word(folded: &str, start: usize, end: usize) -> bool {
    let before = folded[..start].chars().next_back();
    let after = folded[end..].chars().next();
    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
}

/// 1-based line, clipped line text around an occurrence's span and the link's range in it.
fn position(note: &Note, span: &Range<usize>) -> (usize, String, Range<usize>) {
    let line = line_of(&note.line_starts, span.start);
    let bounds = line_span(&note.source, &note.line_starts, line);
    let text = note.source.get(bounds.clone()).unwrap_or_default();
    let focus = span.start.saturating_sub(bounds.start)..span.end.saturating_sub(bounds.start);
    let window = clip(text, focus.clone(), CONTEXT_BYTES);
    let highlight = window
        .map(focus)
        .map(|range| range.start.min(window.text.len())..range.end.min(window.text.len()))
        .unwrap_or(0..0);
    (line, window.text, highlight)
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
        assert!(backlinks[0].context.contains("[[Target]]"));
        assert_eq!(
            &backlinks[0].context[backlinks[0].highlight.clone()],
            "[[Target]]",
            "the highlight covers the mention inside the context"
        );
        assert_eq!(
            &backlinks[2].context[backlinks[2].highlight.clone()],
            "[[target|alias]]"
        );
        assert_eq!(index.backlink_count(&path("Target.md")), 3);
        assert_eq!(index.backlink_count(&path("Missing.md")), 0);
    }

    fn mentions(index: &Index, target: &str, limit: usize) -> Vec<(String, usize)> {
        index
            .unlinked_mentions(&path(target), limit, &|| false)
            .hits
            .iter()
            .map(|hit| (hit.source.as_str().to_owned(), hit.line))
            .collect()
    }

    #[test]
    fn unlinked_mentions_skip_links_partial_words_and_the_note_itself() {
        let mut index = Index::new();
        index.upsert(
            path("Local LLMs.md"),
            "---\naliases: [Llamas]\n---\nLocal LLMs are fine.\n",
        );
        index.upsert(
            path("A.md"),
            "We use local llms daily.\nSee [[Local LLMs]] too.\nThe llamas run.\nNo locals llmsx here.\n",
        );
        index.upsert(path("B.md"), "Only [[Local LLMs|local llms]] here.\n");

        let found = index.unlinked_mentions(&path("Local LLMs.md"), 10, &|| false);
        assert_eq!(
            mentions(&index, "Local LLMs.md", 10),
            [("A.md".to_owned(), 1), ("A.md".to_owned(), 3)]
        );
        assert_eq!(
            &found.hits[0].context[found.hits[0].highlight.clone()],
            "local llms"
        );
        assert_eq!(mentions(&index, "Local LLMs.md", 1).len(), 1);
        assert!(mentions(&index, "Missing.md", 5).is_empty());
    }

    #[test]
    fn unlinked_mentions_read_prose_only() {
        let mut index = Index::new();
        index.upsert(path("Alpha.md"), "Body.\n");
        index.upsert(
            path("Code.md"),
            "Inline `alpha` code.\n\n```\nalpha\n```\n\nSee [alpha](https://x.com/alpha) and https://alpha.com/p.\n\n![alpha](alpha.png)\n\n<span>alpha</span>\n",
        );
        index.upsert(path("Front.md"), "---\ntitle: alpha\n---\nNothing here.\n");
        index.upsert(path("Prose.md"), "A real alpha mention.\n");
        assert_eq!(
            mentions(&index, "Alpha.md", 10),
            [("Prose.md".to_owned(), 1)]
        );
    }

    #[test]
    fn unlinked_mentions_stop_at_the_per_note_cap_and_when_asked() {
        let mut index = Index::new();
        index.upsert(path("A.md"), "Body.\n");
        index.upsert(path("Many.md"), &"A and A. ".repeat(5000));
        index.upsert(path("Other.md"), "An A here.\n");
        assert_eq!(
            mentions(&index, "A.md", 100).len(),
            MENTIONS_PER_NOTE + 1,
            "three from one note, one from the other"
        );
        let cancelled = index.unlinked_mentions(&path("A.md"), 100, &|| true);
        assert!(!cancelled.complete);
        assert!(cancelled.hits.is_empty());
    }

    #[test]
    fn highlights_the_link_inside_a_clipped_context() {
        let mut index = Index::new();
        index.upsert(path("Target.md"), "Body.\n");
        let line = format!("{} [[Target]] {}", "a".repeat(300), "b".repeat(300));
        index.upsert(path("Long.md"), &line);

        let backlinks = index.backlinks(&path("Target.md"));
        assert_eq!(backlinks.len(), 1);
        assert!(backlinks[0].context.starts_with("..."));
        assert_eq!(
            &backlinks[0].context[backlinks[0].highlight.clone()],
            "[[Target]]",
            "the highlight follows the window clipping"
        );
    }

    #[test]
    fn backlinks_group_case_variant_sources_by_exact_path() {
        let mut index = Index::new();
        index.upsert(path("Target.md"), "Body.\n");
        index.upsert(path("A.md"), "See [[Target]].\n");
        index.upsert(path("a.md"), "[[Target]] again.\n");

        let sources: Vec<String> = index
            .backlinks(&path("Target.md"))
            .into_iter()
            .map(|backlink| backlink.source.as_str().to_owned())
            .collect();
        assert_eq!(sources, ["A.md", "a.md"], "exact paths break the fold tie");
        assert_eq!(index.backlink_count(&path("Target.md")), 2);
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

    #[test]
    fn skips_same_note_links_and_yaml_comments() {
        let mut index = Index::new();
        index.upsert(
            path("Note.md"),
            "---\n# [[Commented]]\n---\n\nSee [[#Heading]] and [[Missing]].\n",
        );
        let unresolved = index.unresolved_links();
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].target, "Missing");
    }

    #[test]
    fn finds_links_that_resolve_through_a_path_key_instead_of_the_stem() {
        let mut index = Index::new();
        index.upsert(path("Report.md.md"), "Body.\n");
        index.upsert(
            path("Daily/One.md"),
            "See [[Report.md]] and [[report.md.md]].\n",
        );

        assert_eq!(index.backlink_count(&path("Report.md.md")), 2);
        assert!(index.unresolved_links().is_empty());
    }

    #[test]
    fn follows_competing_notes_without_reindexing_the_sources() {
        let mut index = Index::new();
        index.upsert(path("Other/Config.md"), "Body.\n");
        index.upsert(path("Daily/One.md"), "See [[Config]].\n");
        assert_eq!(index.backlink_count(&path("Other/Config.md")), 1);

        index.upsert(path("Daily/Config.md"), "Body.\n");
        assert_eq!(index.backlink_count(&path("Other/Config.md")), 0);
        assert_eq!(index.backlink_count(&path("Daily/Config.md")), 1);

        index.remove(&path("Daily/Config.md"));
        assert_eq!(index.backlink_count(&path("Other/Config.md")), 1);
    }

    #[test]
    fn finds_relative_and_suffix_links_that_resolve() {
        let mut index = Index::new();
        index.upsert(path("Folder/Report.md.md"), "Body.\n");
        index.upsert(path("Deep/Sub/Report.md.md"), "Body.\n");
        index.upsert(
            path("Folder/One.md"),
            "See [[./Report.md]] and [[Sub/Report.md]].\n",
        );

        let relative = index.inbound_occurrences(&path("Folder/Report.md.md"));
        assert_eq!(relative.len(), 1);
        assert_eq!(relative[0].0.as_str(), "Folder/One.md");
        assert_eq!(relative[0].1.target, "./Report.md");
        assert_eq!(index.backlink_count(&path("Folder/Report.md.md")), 1);

        let suffix = index.inbound_occurrences(&path("Deep/Sub/Report.md.md"));
        assert_eq!(suffix.len(), 1);
        assert_eq!(suffix[0].0.as_str(), "Folder/One.md");
        assert_eq!(suffix[0].1.target, "Sub/Report.md");
        assert_eq!(index.backlink_count(&path("Deep/Sub/Report.md.md")), 1);
    }

    #[test]
    fn returns_inbound_occurrences_with_heading_alias_and_span() {
        let mut index = Index::new();
        index.upsert(path("Target.md"), "Body.\n");
        index.upsert(
            path("Notes/Source.md"),
            "See [[Target#Heading|the target]].\n",
        );

        let inbound = index.inbound_occurrences(&path("Target.md"));
        assert_eq!(inbound.len(), 1);
        let (source, occurrence) = &inbound[0];
        assert_eq!(source.as_str(), "Notes/Source.md");
        assert_eq!(occurrence.heading.as_deref(), Some("Heading"));
        assert_eq!(occurrence.alias.as_deref(), Some("the target"));
        let note = index.note(source).expect("the source is indexed");
        assert_eq!(
            &note.source()[occurrence.span.clone()],
            "[[Target#Heading|the target]]"
        );
    }

    #[test]
    fn unlinked_mentions_handle_multibyte_unicode_whitespace() {
        let mut index = Index::new();
        index.upsert(path("Target.md"), "Body.\n");
        index.upsert(
            path("Notes/Nbsp.md"),
            "word\u{00a0}Target\n\u{2003}Target\u{00a0}tail\nhttps://example.com/Target\u{00a0}Target\n",
        );

        let hits = mentions(&index, "Target.md", 10);
        assert_eq!(
            hits,
            vec![
                ("Notes/Nbsp.md".to_owned(), 1),
                ("Notes/Nbsp.md".to_owned(), 2),
                ("Notes/Nbsp.md".to_owned(), 3),
            ]
        );
    }
}
