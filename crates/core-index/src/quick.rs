//! The quick switcher: fuzzy matching over titles, aliases and paths.
//!
//! Matching uses `nucleo-matcher`, the fuzzy matcher behind fzf-style pickers. Every
//! whitespace-separated token of the query has to match, so the order of words does not matter.
//! Scoring runs over the title, the frontmatter aliases and the path without its extension; the
//! best match for each token counts. With no query, notes come back alphabetically by title.

use std::cmp::Reverse;

use core_vault::VaultPath;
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
        let tokens: Vec<&str> = query.split_whitespace().collect();
        if tokens.is_empty() {
            return alphabetical(self.notes.values(), limit);
        }

        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut needle_buffer = Vec::new();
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

            let mut score = 0;
            let mut matched = true;
            for token in &tokens {
                let needle = Utf32Str::new(token, &mut needle_buffer);
                let candidate = Utf32Str::new(&haystack, &mut haystack_buffer);
                match matcher.fuzzy_match(candidate, needle) {
                    Some(points) => score += u32::from(points),
                    None => {
                        matched = false;
                        break;
                    }
                }
            }
            if matched {
                matches.push(QuickMatch {
                    path: note.path.clone(),
                    title: note.title.clone(),
                    score,
                });
            }
        }

        matches.sort_by_cached_key(|entry| {
            (
                Reverse(entry.score),
                fold(&entry.title),
                entry.path.as_str().to_string(),
            )
        });
        matches.truncate(limit);
        matches
    }
}

fn alphabetical<'a>(notes: impl Iterator<Item = &'a Note>, limit: usize) -> Vec<QuickMatch> {
    let mut notes: Vec<&Note> = notes.collect();
    notes.sort_by_cached_key(|note| (fold(&note.title), note.path.as_str().to_string()));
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
