//! Full-text search with the operators the search panel exposes.
//!
//! A query is a list of terms that must all match: bare words and `"exact phrases"` are
//! case-insensitive substrings, `/regex/` runs on the original text, and `tag:`, `path:` and
//! `file:` narrow the candidate notes. Matching happens on a case-folded copy of the note that
//! maps back to the source, so every reported range slices the original text.
//!
//! Each hit carries up to three matching lines. A snippet shows at most [`MAX_SNIPPET_BYTES`]
//! bytes around the first match on that line and reports the byte ranges to highlight.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use core_vault::VaultPath;
use regex::{Regex, RegexBuilder};

use crate::Index;
use crate::fold::fold;
use crate::note::Note;
use crate::text::{clip, line_of, line_span};

/// Matching lines reported per note.
const MAX_SNIPPETS: usize = 3;
/// Bytes of the line a snippet keeps.
const MAX_SNIPPET_BYTES: usize = 200;
/// Matches counted per term and note; keeps a one-letter query from allocating every match in
/// the vault.
const MAX_MATCHES: usize = 500;
/// Score added for every term that also matches the note title.
const TITLE_BONUS: u32 = 25;

impl Index {
    /// Search the vault. With an empty query or a limit of zero, the result is empty.
    ///
    /// Hits are ordered by score, then by title. A hit with no text terms, such as `tag:#ux`,
    /// carries no snippets.
    ///
    /// # Errors
    ///
    /// Returns [`QueryError`] when a quote, a regex delimiter or the regex itself is invalid, or
    /// when a `tag:`, `path:` or `file:` filter has no value.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, QueryError> {
        let query = Query::parse(query)?;
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let mut candidates: Vec<(&Note, u32)> = Vec::new();
        for note in self.notes.values() {
            let path_folded = if query.paths.is_empty() {
                String::new()
            } else {
                fold(note.path.as_str())
            };
            let file_folded = if query.files.is_empty() {
                String::new()
            } else {
                fold(note.path.file_name())
            };
            if !query.filters_match(note, &path_folded, &file_folded) {
                continue;
            }

            let title_folded = if query.text.is_empty() {
                String::new()
            } else {
                fold(&note.title)
            };
            let mut score = 0;
            let mut matched = true;
            for term in &query.text {
                let count = term.count(note);
                if count == 0 {
                    matched = false;
                    break;
                }
                score += count as u32;
                if term.matches_title(&note.title, &title_folded) {
                    score += TITLE_BONUS;
                }
            }
            if matched {
                candidates.push((note, score));
            }
        }

        candidates.sort_by_cached_key(|(note, score)| (Reverse(*score), fold(&note.title)));
        candidates.truncate(limit);
        Ok(candidates
            .into_iter()
            .map(|(note, score)| SearchHit {
                path: note.path.clone(),
                title: note.title.clone(),
                score,
                snippets: if query.text.is_empty() {
                    Vec::new()
                } else {
                    snippets(note, query.ranges(note))
                },
            })
            .collect())
    }
}

/// A note that matched a search query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub path: VaultPath,
    pub title: String,
    /// Higher is a better match. Counts occurrences and title matches.
    pub score: u32,
    /// Matching lines, in line order. Empty when the query only used filters.
    pub snippets: Vec<Snippet>,
}

/// One matching line of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    /// 1-based line number.
    pub line: usize,
    /// The line, trimmed and clipped around the match.
    pub text: String,
    /// Byte ranges in `text` to highlight, merged and in order.
    pub ranges: Vec<Range<usize>>,
}

/// Why a search query was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// A `"` opened a phrase that never closes.
    UnclosedQuote,
    /// A `/` opened a regular expression that never closes.
    UnclosedRegex,
    /// The regular expression does not compile.
    InvalidRegex(String),
    /// A `tag:`, `path:` or `file:` filter has no value.
    EmptyOperand,
}

impl fmt::Display for QueryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnclosedQuote => formatter.write_str("the quoted phrase is not closed"),
            Self::UnclosedRegex => formatter.write_str("the regular expression is not closed"),
            Self::InvalidRegex(message) => {
                write!(formatter, "the regular expression is invalid: {message}")
            }
            Self::EmptyOperand => formatter.write_str("a tag:, path: or file: filter has no value"),
        }
    }
}

impl std::error::Error for QueryError {}

#[derive(Debug, Default)]
struct Query {
    text: Vec<TextTerm>,
    tags: Vec<String>,
    paths: Vec<String>,
    files: Vec<String>,
}

#[derive(Debug)]
enum TextTerm {
    /// A bare word or a quoted phrase, folded.
    Text(String),
    Regex(Regex),
}

impl Query {
    fn parse(source: &str) -> Result<Self, QueryError> {
        let mut query = Self::default();
        let mut rest = source;
        while let Some(first) = rest.chars().next() {
            if first.is_whitespace() {
                rest = &rest[first.len_utf8()..];
                continue;
            }
            if first == '"' {
                let inner = &rest[1..];
                let Some(end) = closing(inner, '"') else {
                    return Err(QueryError::UnclosedQuote);
                };
                query.push_text(&unescape(&inner[..end]));
                rest = &inner[end + 1..];
                continue;
            }
            if first == '/' {
                let inner = &rest[1..];
                let Some(end) = closing(inner, '/') else {
                    return Err(QueryError::UnclosedRegex);
                };
                let pattern = &inner[..end];
                if pattern.is_empty() {
                    return Err(QueryError::InvalidRegex("the pattern is empty".into()));
                }
                let regex = RegexBuilder::new(pattern)
                    .case_insensitive(true)
                    .build()
                    .map_err(|error| QueryError::InvalidRegex(error.to_string()))?;
                query.text.push(TextTerm::Regex(regex));
                rest = &inner[end + 1..];
                continue;
            }

            let mut operator = None;
            for (prefix, filter) in [
                ("tag:", Filter::Tag),
                ("path:", Filter::Path),
                ("file:", Filter::File),
            ] {
                if rest
                    .get(..prefix.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
                {
                    operator = Some((prefix.len(), filter));
                    break;
                }
            }

            match operator {
                Some((length, filter)) => {
                    let (value, remaining) = take_value(&rest[length..])?;
                    query.push_filter(filter, value)?;
                    rest = remaining;
                }
                None => {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    query.push_text(&rest[..end]);
                    rest = &rest[end..];
                }
            }
        }
        Ok(query)
    }

    fn push_text(&mut self, value: &str) {
        let value = value.trim();
        if !value.is_empty() {
            self.text.push(TextTerm::Text(fold(value)));
        }
    }

    fn push_filter(&mut self, filter: Filter, value: &str) -> Result<(), QueryError> {
        let value = unescape(value);
        let value = value.trim();
        let value = match filter {
            Filter::Tag => value.trim_start_matches('#'),
            Filter::Path | Filter::File => value,
        };
        if value.is_empty() {
            return Err(QueryError::EmptyOperand);
        }
        let value = fold(value);
        match filter {
            Filter::Tag => self.tags.push(value),
            Filter::Path => self.paths.push(value),
            Filter::File => self.files.push(value),
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.tags.is_empty()
            && self.paths.is_empty()
            && self.files.is_empty()
    }

    fn filters_match(&self, note: &Note, path_folded: &str, file_folded: &str) -> bool {
        self.tags
            .iter()
            .all(|wanted| note.tags.iter().any(|tag| tag_matches(&fold(tag), wanted)))
            && self.paths.iter().all(|wanted| path_folded.contains(wanted))
            && self.files.iter().all(|wanted| file_folded.contains(wanted))
    }

    fn ranges(&self, note: &Note) -> Vec<Range<usize>> {
        self.text
            .iter()
            .flat_map(|term| term.ranges(note))
            .collect()
    }
}

#[derive(Clone, Copy)]
enum Filter {
    Tag,
    Path,
    File,
}

impl TextTerm {
    fn count(&self, note: &Note) -> usize {
        match self {
            Self::Text(term) => note
                .folded
                .text()
                .match_indices(term.as_str())
                .take(MAX_MATCHES)
                .count(),
            Self::Regex(regex) => regex.find_iter(&note.source).take(MAX_MATCHES).count(),
        }
    }

    fn ranges(&self, note: &Note) -> Vec<Range<usize>> {
        match self {
            Self::Text(term) => note
                .folded
                .text()
                .match_indices(term.as_str())
                .take(MAX_MATCHES)
                .map(|(start, found)| {
                    note.folded
                        .source_range(&note.source, start..start + found.len())
                })
                .collect(),
            Self::Regex(regex) => regex
                .find_iter(&note.source)
                .take(MAX_MATCHES)
                .map(|found| found.range())
                .collect(),
        }
    }

    fn matches_title(&self, title: &str, title_folded: &str) -> bool {
        match self {
            Self::Text(term) => title_folded.contains(term.as_str()),
            Self::Regex(regex) => regex.is_match(title),
        }
    }
}

fn tag_matches(tag: &str, wanted: &str) -> bool {
    tag == wanted
        || tag
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Resolve `\"` and `\\` escapes inside a quoted value.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some(next @ ('"' | '\\')) => out.push(next),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn closing(text: &str, delimiter: char) -> Option<usize> {
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == delimiter {
            return Some(index);
        }
    }
    None
}

/// Read an operator value, quoted or up to the next whitespace, and return what follows.
fn take_value(text: &str) -> Result<(&str, &str), QueryError> {
    if let Some(inner) = text.strip_prefix('"') {
        let Some(end) = closing(inner, '"') else {
            return Err(QueryError::UnclosedQuote);
        };
        Ok((&inner[..end], &inner[end + 1..]))
    } else {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        Ok((&text[..end], &text[end..]))
    }
}

/// Group ranges by line and turn each line into a snippet with mapped highlight ranges.
fn snippets(note: &Note, mut ranges: Vec<Range<usize>>) -> Vec<Snippet> {
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| (range.start, range.end));

    let mut by_line: BTreeMap<usize, Vec<Range<usize>>> = BTreeMap::new();
    for range in ranges {
        by_line
            .entry(line_of(&note.line_starts, range.start))
            .or_default()
            .push(range);
    }

    let mut snippets = Vec::new();
    for (line, ranges) in by_line {
        if snippets.len() == MAX_SNIPPETS {
            break;
        }
        let span = line_span(&note.source, &note.line_starts, line);
        let Some(line_text) = note.source.get(span.clone()) else {
            continue;
        };
        let first = &ranges[0];
        let focus = first.start.saturating_sub(span.start)..first.end.saturating_sub(span.start);
        let window = clip(line_text, focus, MAX_SNIPPET_BYTES);
        let mut mapped: Vec<Range<usize>> = ranges
            .iter()
            .filter_map(|range| {
                window.map(
                    range.start.saturating_sub(span.start)..range.end.saturating_sub(span.start),
                )
            })
            .collect();
        if mapped.is_empty() {
            continue;
        }
        mapped.sort_by_key(|range| (range.start, range.end));
        snippets.push(Snippet {
            line,
            text: window.text,
            ranges: merge(mapped),
        });
    }
    snippets
}

fn merge(ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_vault::VaultPath;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    fn index() -> Index {
        let mut index = Index::new();
        index.upsert(
            path("Pitches/Local LLMs.md"),
            "# Pitch\n\nLocal models keep notes private.\n\nThe local install is three commands.\n",
        );
        index.upsert(
            path("Notes/UX/Privacy.md"),
            "---\ntags: [privacy/deep]\n---\n\nPrivacy is a feature.\n",
        );
        index
    }

    fn paths(hits: &[SearchHit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.path.as_str()).collect()
    }

    #[test]
    fn bare_words_are_case_insensitive_substrings_and_anded() {
        let index = index();
        let hits = index.search("LOCAL private", 10).unwrap();
        assert_eq!(paths(&hits), ["Pitches/Local LLMs.md"]);
        assert!(index.search("local zzz", 10).unwrap().is_empty());
        assert!(index.search("", 10).unwrap().is_empty());
        assert!(index.search("local", 0).unwrap().is_empty());
    }

    #[test]
    fn exact_phrases_stay_in_order() {
        let index = index();
        let hits = index.search("\"notes private\"", 10).unwrap();
        assert_eq!(paths(&hits), ["Pitches/Local LLMs.md"]);
        assert!(index.search("\"private notes\"", 10).unwrap().is_empty());
    }

    #[test]
    fn tag_filters_match_nested_tags() {
        let index = index();
        let hits = index.search("tag:#privacy", 10).unwrap();
        assert_eq!(paths(&hits), ["Notes/UX/Privacy.md"]);
        assert!(hits[0].snippets.is_empty());
        assert_eq!(index.search("tag:privacy/deep", 10).unwrap().len(), 1);
        assert!(index.search("tag:missing", 10).unwrap().is_empty());
    }

    #[test]
    fn path_and_file_filters_narrow_the_candidates() {
        let index = index();
        let hits = index.search("privacy path:notes", 10).unwrap();
        assert_eq!(paths(&hits), ["Notes/UX/Privacy.md"]);
        let hits = index.search("private file:local", 10).unwrap();
        assert_eq!(paths(&hits), ["Pitches/Local LLMs.md"]);
        assert!(
            index
                .search("path:pitches file:privacy", 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn regex_queries_match_the_original_text() {
        let index = index();
        let hits = index.search("/local (install|models)/", 10).unwrap();
        assert_eq!(paths(&hits), ["Pitches/Local LLMs.md"]);
        assert_eq!(hits[0].snippets.len(), 2);
        assert_eq!(index.search("/LOCAL INSTALL/", 10).unwrap().len(), 1);

        assert!(matches!(
            index.search("/[unclosed/", 10),
            Err(QueryError::InvalidRegex(_))
        ));
        assert_eq!(index.search("\"open", 10), Err(QueryError::UnclosedQuote));
        assert_eq!(index.search("/open", 10), Err(QueryError::UnclosedRegex));
    }

    #[test]
    fn snippets_report_ranges_that_slice_the_text() {
        let index = index();
        let hits = index.search("local", 10).unwrap();
        let hit = &hits[0];
        assert!(!hit.snippets.is_empty());
        for snippet in &hit.snippets {
            for range in &snippet.ranges {
                assert!(range.end <= snippet.text.len());
                let matched = &snippet.text[range.clone()];
                assert!(matched.eq_ignore_ascii_case("local"), "{matched:?}");
            }
        }
        assert_eq!(hit.snippets[0].line, 3);
    }

    #[test]
    fn case_folding_maps_ranges_over_characters_that_change_length() {
        let mut index = Index::new();
        index.upsert(path("Kelvin.md"), "A \u{212A} value and a K value.\n");

        let hits = index.search("k", 10).unwrap();
        assert_eq!(paths(&hits), ["Kelvin.md"]);
        let matched: Vec<&str> = hits[0]
            .snippets
            .iter()
            .flat_map(|snippet| {
                snippet
                    .ranges
                    .iter()
                    .map(|range| &snippet.text[range.clone()])
            })
            .collect();
        assert_eq!(matched, ["\u{212A}", "K"]);
    }

    #[test]
    fn sigma_variants_match_and_ranges_slice_the_source() {
        let mut index = Index::new();
        index.upsert(path("Sigma.md"), "Greek ΟΣ here.\n");

        for query in ["ΟΣ", "Ος", "ος", "οσ"] {
            let hits = index.search(query, 10).unwrap();
            assert_eq!(paths(&hits), ["Sigma.md"], "{query}");
            let matched: Vec<&str> = hits[0]
                .snippets
                .iter()
                .flat_map(|snippet| {
                    snippet
                        .ranges
                        .iter()
                        .map(|range| &snippet.text[range.clone()])
                })
                .collect();
            assert_eq!(matched, ["ΟΣ"], "{query}");
        }
    }

    #[test]
    fn rejects_empty_filter_operands() {
        let index = index();
        for query in ["tag:", "path:", "file:", "tag:#", "tag:\"\"", "path:\" \""] {
            assert_eq!(
                index.search(query, 10),
                Err(QueryError::EmptyOperand),
                "{query}"
            );
        }
    }

    #[test]
    fn unescapes_quotes_inside_phrases_and_filters() {
        let mut index = Index::new();
        index.upsert(
            path("Quotes.md"),
            "A \"quoted\" phrase and a path C:\\notes.\n",
        );

        let hits = index.search("\"\\\"quoted\\\" phrase\"", 10).unwrap();
        assert_eq!(paths(&hits), ["Quotes.md"]);

        let hits = index.search("\"C:\\\\notes\"", 10).unwrap();
        assert_eq!(paths(&hits), ["Quotes.md"]);

        let hits = index.search("file:\"Quotes\"", 10).unwrap();
        assert_eq!(paths(&hits), ["Quotes.md"]);
    }
}
