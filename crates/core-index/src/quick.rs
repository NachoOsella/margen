//! The quick switcher: fuzzy matching over titles, aliases and paths.
//!
//! Matching uses `nucleo-matcher`'s pattern API, the fuzzy matcher behind fzf-style pickers. Every
//! whitespace-separated token has to match, so the order of words does not matter, and matching
//! ignores case and normalizes Latin script, so `AUDIO` finds `Audio.md` and `cafe` finds
//! `Café.md`. Scoring runs over the title, the frontmatter aliases and the path without its
//! extension. With no query, notes come back alphabetically by title.

use std::cmp::Reverse;

use core_vault::VaultPath;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::Index;
use crate::fold::fold;
use crate::note::Note;

/// One quick-switcher candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickMatch {
    pub path: VaultPath,
    pub title: String,
    /// Higher is a better match. Zero for the alphabetical listing.
    pub score: u32,
}

impl Index {
    /// Notes that fuzzy-match `query`, best first.
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<QuickMatch> {
        if limit == 0 {
            return Vec::new();
        }
        if query.trim().is_empty() {
            return alphabetical(self.notes.values(), limit);
        }
        // `Pattern::new` treats the query literally; `Pattern::parse` would read `!`, `^`, `$` and
        // `'` as match syntax, so a search for a note named `!Important` would exclude it.
        let pattern = Pattern::new(
            query,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );

        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut haystack_buffer = Vec::new();
        let mut haystack = String::new();
        let mut matches = Vec::new();

        for note in self.notes.values() {
            haystack.clear();
            haystack.push_str(&note.title);
            for alias in &note.aliases {
                haystack.push('\n');
                haystack.push_str(alias);
            }
            haystack.push('\n');
            haystack.push_str(path_text(&note.path));

            if let Some(score) =
                pattern.score(Utf32Str::new(&haystack, &mut haystack_buffer), &mut matcher)
            {
                matches.push(QuickMatch {
                    path: note.path.clone(),
                    title: note.title.clone(),
                    score,
                });
            }
        }

        // The sort is stable and the notes arrive in path order, so matches with the same score
        // and folded title keep that order and the key needs no path of its own.
        matches.sort_by_cached_key(|entry| (Reverse(entry.score), fold(&entry.title)));
        matches.truncate(limit);
        matches
    }
}

fn alphabetical<'a>(notes: impl Iterator<Item = &'a Note>, limit: usize) -> Vec<QuickMatch> {
    let mut notes: Vec<&Note> = notes.collect();
    notes.sort_by_cached_key(|note| fold(&note.title));
    notes
        .into_iter()
        .take(limit)
        .map(|note| QuickMatch {
            path: note.path.clone(),
            title: note.title.clone(),
            score: 0,
        })
        .collect()
}

/// The path used for matching, without the `.md` extension.
fn path_text(path: &VaultPath) -> &str {
    let full = path.as_str();
    if path.is_markdown() {
        &full[..full.len() - 3]
    } else {
        full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn titles(matches: &[QuickMatch]) -> Vec<&str> {
        matches.iter().map(|entry| entry.title.as_str()).collect()
    }

    #[test]
    fn lists_notes_alphabetically_without_a_query() {
        let mut index = Index::new();
        index.upsert(path("Zeta.md"), "");
        index.upsert(path("alpha.md"), "");
        index.upsert(path("Beta.md"), "");

        let matches = index.quick_switch("   ", 2);
        assert_eq!(titles(&matches), ["alpha", "Beta"]);
        assert_eq!(matches[0].score, 0);
        assert!(index.quick_switch("a", 0).is_empty());
    }

    #[test]
    fn ignores_case_and_normalizes_accents() {
        let mut index = Index::new();
        index.upsert(path("Audio.md"), "");
        index.upsert(path("Café notes.md"), "");

        assert_eq!(titles(&index.quick_switch("AUDIO", 5)), ["Audio"]);
        assert_eq!(titles(&index.quick_switch("cafe", 5)), ["Café notes"]);
    }

    #[test]
    fn treats_pattern_syntax_characters_literally() {
        let mut index = Index::new();
        index.upsert(path("!Important.md"), "");
        index.upsert(path("^Draft.md"), "");
        index.upsert(path("$Cost.md"), "");
        index.upsert(path("Don't panic.md"), "");

        assert_eq!(titles(&index.quick_switch("!Important", 5)), ["!Important"]);
        assert_eq!(titles(&index.quick_switch("^Draft", 5)), ["^Draft"]);
        assert_eq!(titles(&index.quick_switch("$Cost", 5)), ["$Cost"]);
        assert_eq!(titles(&index.quick_switch("don't", 5)), ["Don't panic"]);
    }

    #[test]
    fn matches_titles_aliases_and_paths() {
        let mut index = Index::new();
        index.upsert(
            path("Pitches/Local LLMs.md"),
            "---\naliases: [privacy essay]\n---\n\nBody.\n",
        );
        index.upsert(path("Notes/Unrelated.md"), "Body.\n");

        let matches = index.quick_switch("llm", 10);
        assert_eq!(titles(&matches), ["Local LLMs"]);

        let matches = index.quick_switch("privacy essay", 10);
        assert_eq!(titles(&matches), ["Local LLMs"]);

        let matches = index.quick_switch("pitches local", 10);
        assert_eq!(titles(&matches), ["Local LLMs"]);

        assert!(index.quick_switch("zzzz", 10).is_empty());
    }

    #[test]
    fn requires_every_token_but_not_their_order() {
        let mut index = Index::new();
        index.upsert(path("Notes/Private notes about LLMs.md"), "");

        assert_eq!(index.quick_switch("llm private", 5).len(), 1);
        assert_eq!(index.quick_switch("private llm", 5).len(), 1);
        assert!(index.quick_switch("private zzz", 5).is_empty());
    }
}
