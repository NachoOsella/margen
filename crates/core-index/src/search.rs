//! Full-text search with the operators the search panel exposes.
//!
//! A query is a list of terms that must all match: bare words and `"exact phrases"` are
//! case-insensitive substrings unless [`SearchOptions::match_case`] asks for the query's case,
//! `/regex/` runs on the original text and follows the same option, and `tag:`, `path:` and
//! `file:` narrow the candidate notes. Matching happens on a case-folded copy of the note that
//! maps back to the source, so every reported range slices the original text; a case-sensitive
//! term scans the source directly.
//!
//! Each hit carries up to three matching lines. A snippet shows at most [`MAX_SNIPPET_BYTES`]
//! bytes around the first match on that line and reports the byte ranges to highlight.
//!
//! Matching a query means reading every note's text, so on native targets the scan is split
//! across threads and the results are merged back into one ordered list. The order does not
//! depend on how the work was split: score first, then the folded title, then the path.
//!
//! A search box asks once per pause, and each query is usually the previous one with a character
//! added or removed. [`SearchSession`] keeps the notes the queries just before it accepted, so a
//! query that can only narrow one of them rescans those notes instead of the vault. Only the
//! input set is reused: every reported result is scored and ordered from the note text, so a
//! reused scan and a cold one return the same list.

use std::cmp::Ordering;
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
/// Note text each thread needs for a split scan to pay for its start. Starting a thread costs
/// about as long as scanning this much text; below it the spawn costs more than it saves.
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_CHUNK_BYTES: usize = 128 * 1024;

/// How a query is matched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Match the case the query is written in.
    ///
    /// Bare words, quoted phrases and regular expressions then match their own case; a `tag:`,
    /// `path:` or `file:` filter stays case-insensitive, since tags and paths name the same
    /// note in any case.
    pub match_case: bool,
}

impl Index {
    /// Search the vault. With an empty query or a limit of zero, the result is empty.
    ///
    /// Hits are ordered by score, then by title, then by path. A hit with no text terms, such as
    /// `tag:#ux`, carries no snippets. Text terms match case-insensitively; [`Index::search_with`]
    /// can match the query's case instead.
    ///
    /// # Errors
    ///
    /// Returns [`QueryError`] when a quote, a regex delimiter or the regex itself is invalid, or
    /// when a `tag:`, `path:` or `file:` filter has no value.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, QueryError> {
        self.search_with(query, limit, SearchOptions::default())
    }

    /// [`Index::search`] with `options`.
    ///
    /// The limit applies after case matching, so a `match_case` query lists `limit` files that
    /// really match in that case.
    ///
    /// # Errors
    ///
    /// The same as [`Index::search`].
    pub fn search_with(
        &self,
        query: &str,
        limit: usize,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, QueryError> {
        let query = Query::parse(query, options)?;
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let candidates = self.candidates(&query);
        Ok(ordered_hits(&query, candidates, limit))
    }

    /// Score the notes `query` accepts, splitting the scan across threads on native targets.
    fn candidates(&self, query: &Query) -> Vec<Candidate<'_>> {
        let notes: Vec<&Note> = self.notes.values().collect();
        let positions = index_positions(notes.len());
        let terms = query.ordered_terms();
        scan_everything(query, &terms, &notes, &positions)
    }
}

/// Keeps the work of a search between queries that differ by a character or a term.
///
/// The session belongs to the view that asks, not to the index: it holds no lock and changes
/// nothing about [`Index::search`], which remains the straight scan. Reuse is only ever an input
/// filter. A query that adds a character to a term, or another term, accepts a subset of the
/// notes the previous query accepted, so those notes are scored again and every hit, score and
/// snippet is recomputed exactly as a cold scan would. A repeated query scans the candidates it
/// kept, and any change to the index starts from a full scan.
#[derive(Debug, Default)]
pub struct SearchSession {
    /// Scans just before this one, newest first, so a backspace or a repeated pause is cheap.
    recent: Vec<RecentScan>,
}

#[derive(Debug)]
struct RecentScan {
    revision: u64,
    options: SearchOptions,
    source: String,
    query: Query,
    /// Positions in `Index::notes` of every note the query accepted, ascending.
    candidates: Vec<u32>,
}

/// Queries kept for a backspace or a repeated pause.
const RECENT_QUERIES: usize = 4;

impl SearchSession {
    /// [`Index::search_with`] reusing the previous query where it can.
    ///
    /// # Errors
    ///
    /// The same as [`Index::search`]. A rejected query leaves the session unchanged.
    pub fn search_with(
        &mut self,
        index: &Index,
        query: &str,
        limit: usize,
        options: SearchOptions,
    ) -> Result<Vec<SearchHit>, QueryError> {
        let parsed = Query::parse(query, options)?;
        if parsed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let revision = index.revision();
        let reused = self
            .recent
            .iter()
            .find(|recent| {
                recent.revision == revision
                    && recent.options == options
                    && (recent.source == query || recent.query.narrows_to(&parsed))
            })
            .map(|recent| recent.candidates.as_slice());
        let candidates = match reused {
            Some(positions) => scan_selected(index, &parsed, positions),
            None => {
                let notes: Vec<&Note> = index.notes.values().collect();
                let positions = index_positions(notes.len());
                let terms = parsed.ordered_terms();
                scan_everything(&parsed, &terms, &notes, &positions)
            }
        };
        let positions: Vec<u32> = candidates.iter().map(|c| c.position).collect();
        let hits = ordered_hits(&parsed, candidates, limit);
        self.recent.retain(|recent| {
            recent.revision != revision || recent.options != options || recent.source != query
        });
        self.recent.insert(
            0,
            RecentScan {
                revision,
                options,
                source: query.to_owned(),
                query: parsed,
                candidates: positions,
            },
        );
        self.recent.truncate(RECENT_QUERIES);
        Ok(hits)
    }

    /// [`Index::search`] with the session's reuse.
    ///
    /// # Errors
    ///
    /// The same as [`Index::search`].
    pub fn search(
        &mut self,
        index: &Index,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, QueryError> {
        self.search_with(index, query, limit, SearchOptions::default())
    }
}

/// Sort, limit and shape the accepted notes into hits.
fn ordered_hits(query: &Query, mut candidates: Vec<Candidate<'_>>, limit: usize) -> Vec<SearchHit> {
    if candidates.len() > limit {
        // Only `limit` hits are reported, so partition before sorting: a query that matches most
        // of the vault must not order every note.
        candidates.select_nth_unstable_by(limit - 1, best_first);
        candidates.truncate(limit);
    }
    candidates.sort_unstable_by(best_first);
    candidates
        .into_iter()
        .map(|candidate| SearchHit {
            path: candidate.note.path.clone(),
            title: candidate.note.title.clone(),
            score: candidate.score,
            snippets: if query.text.is_empty() {
                Vec::new()
            } else {
                snippets(candidate.note, query.ranges(candidate.note))
            },
        })
        .collect()
}

/// A note that passed every term, with the key the order needs.
struct Candidate<'a> {
    note: &'a Note,
    /// Position in `Index::notes`, so a session can scan the accepted notes again.
    position: u32,
    score: u32,
    /// Folded title: the title bonus and the tie-break both read it, so it is folded once.
    title_key: String,
}

/// The positions of the notes in `Index::notes`, in the order a scan visits them.
fn index_positions(count: usize) -> Vec<u32> {
    (0..count as u32).collect()
}

/// Score `notes` against `query`. `positions[i]` is `notes[i]`'s position in `Index::notes`.
fn scan_notes<'a>(
    query: &Query,
    terms: &[&TextTerm],
    notes: &[&'a Note],
    positions: &[u32],
) -> Vec<Candidate<'a>> {
    let mut candidates = Vec::new();
    for (offset, &note) in notes.iter().enumerate() {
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

        let mut score = 0;
        let mut matched = true;
        for term in terms {
            let count = term.count(note, query.match_case);
            if count == 0 {
                matched = false;
                break;
            }
            score += count as u32;
        }
        if !matched {
            continue;
        }

        // The folded title is the tie-break the order needs and the text the title bonus reads,
        // so it is folded once per surviving note and never for the notes the terms rejected.
        let title_key = fold(&note.title);
        for term in &query.text {
            if term.matches_title(&note.title, &title_key, query.match_case) {
                score += TITLE_BONUS;
            }
        }
        candidates.push(Candidate {
            note,
            position: positions[offset],
            score,
            title_key,
        });
    }
    candidates
}

/// Score the notes at `positions`, in index order. The positions come from a previous scan and
/// are ascending, so one pass over the index finds them without a lookup per note.
fn scan_selected<'a>(index: &'a Index, query: &Query, positions: &[u32]) -> Vec<Candidate<'a>> {
    let terms = query.ordered_terms();
    let mut wanted = positions.iter().copied().peekable();
    let mut found: Vec<u32> = Vec::with_capacity(positions.len());
    let mut notes: Vec<&Note> = Vec::with_capacity(positions.len());
    for (position, note) in index.notes.values().enumerate() {
        let Some(&target) = wanted.peek() else {
            break;
        };
        if target != position as u32 {
            continue;
        }
        wanted.next();
        found.push(position as u32);
        notes.push(note);
    }
    scan_everything(query, &terms, &notes, &found)
}

/// Scan a whole vault or the accepted part of one, across threads where the target has them.
fn scan_everything<'a>(
    query: &Query,
    terms: &[&TextTerm],
    notes: &[&'a Note],
    positions: &[u32],
) -> Vec<Candidate<'a>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = scan_threads();
        if threads > 1 {
            let bytes: usize = notes.iter().map(|note| note.source.len()).sum();
            if bytes >= threads * PARALLEL_CHUNK_BYTES {
                return scan_parallel(query, terms, notes, positions, threads, bytes);
            }
        }
    }
    scan_notes(query, terms, notes, positions)
}

/// Scan each chunk on its own thread. A chunk whose thread cannot be created runs on this
/// thread, so a constrained process still answers.
#[cfg(not(target_arch = "wasm32"))]
fn scan_parallel<'a>(
    query: &Query,
    terms: &[&TextTerm],
    notes: &[&'a Note],
    positions: &[u32],
    threads: usize,
    bytes: usize,
) -> Vec<Candidate<'a>> {
    // Chunks hold about the same amount of text, so one long note does not own a thread.
    let target = bytes.div_ceil(threads).max(1);
    let mut bounds = Vec::with_capacity(threads + 1);
    bounds.push(0);
    let mut taken = 0;
    for (index, note) in notes.iter().enumerate() {
        taken += note.source.len();
        if taken >= target && bounds.len() < threads && index + 1 < notes.len() {
            bounds.push(index + 1);
            taken = 0;
        }
    }
    bounds.push(notes.len());

    std::thread::scope(|scope| {
        let mut parts = Vec::with_capacity(threads);
        for pair in bounds.windows(2) {
            let part = &notes[pair[0]..pair[1]];
            let part_positions = &positions[pair[0]..pair[1]];
            let spawned = std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    scan_notes(query, terms, part, part_positions)
                })
                .ok();
            parts.push((part, part_positions, spawned));
        }
        parts
            .into_iter()
            .flat_map(|(part, part_positions, spawned)| match spawned {
                Some(handle) => handle.join().expect("a note scan does not panic"),
                None => scan_notes(query, terms, part, part_positions),
            })
            .collect()
    })
}

/// Best hit first: higher score, then the folded title, then the path. The path breaks the last
/// tie, so the order is total and the same however the notes were split.
fn best_first(a: &Candidate<'_>, b: &Candidate<'_>) -> Ordering {
    b.score
        .cmp(&a.score)
        .then_with(|| a.title_key.cmp(&b.title_key))
        .then_with(|| a.note.path.cmp(&b.note.path))
}

/// Threads a search may use. The count is read once: a query asks for it on every keystroke and
/// asking the OS costs tens of microseconds.
#[cfg(not(target_arch = "wasm32"))]
fn scan_threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(|| std::thread::available_parallelism().map_or(1, usize::from))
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
    match_case: bool,
}

#[derive(Debug)]
enum TextTerm {
    /// A bare word or a quoted phrase, folded and as written.
    Text {
        folded: String,
        literal: String,
    },
    Regex(Regex),
}

impl Query {
    fn parse(source: &str, options: SearchOptions) -> Result<Self, QueryError> {
        let mut query = Self {
            match_case: options.match_case,
            ..Self::default()
        };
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
                    .case_insensitive(!options.match_case)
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
            self.text.push(TextTerm::Text {
                folded: fold(value),
                literal: value.to_owned(),
            });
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

    /// The terms longest first, so a rare term rejects a note before the common ones are counted.
    ///
    /// The score is a sum, so the order does not change the result: it only decides which term
    /// makes a note fail first. Regular expressions go last because their length says nothing
    /// about how many notes they reject.
    fn ordered_terms(&self) -> Vec<&TextTerm> {
        let mut terms: Vec<&TextTerm> = self.text.iter().collect();
        terms.sort_by_key(|term| std::cmp::Reverse(term.length(self.match_case)));
        terms
    }

    /// Whether every note `next` accepts was also accepted by `self`.
    ///
    /// True when each term only grew on the right, an unchanged regular expression stayed, and
    /// any new terms were appended; filters have to be equal for the note set to be a subset.
    /// Extending a term can only turn a substring match into a narrower one, so the previous
    /// accepted notes are the only candidates left to score.
    fn narrows_to(&self, next: &Self) -> bool {
        self.match_case == next.match_case
            && self.tags == next.tags
            && self.paths == next.paths
            && self.files == next.files
            && next.text.len() >= self.text.len()
            && self
                .text
                .iter()
                .zip(&next.text)
                .all(|(before, after)| before.extends_to(after, self.match_case))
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
            .flat_map(|term| term.ranges(note, self.match_case))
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
    /// The bytes a note has to contain for this term, used to try the most selective term first.
    fn length(&self, match_case: bool) -> usize {
        match self {
            Self::Text { literal, .. } if match_case => literal.len(),
            Self::Text { folded, .. } => folded.len(),
            Self::Regex(_) => 0,
        }
    }

    /// Whether a match for `next` always contains a match for `self`.
    fn extends_to(&self, next: &Self, match_case: bool) -> bool {
        match (self, next) {
            (
                Self::Text {
                    folded: before,
                    literal: before_literal,
                },
                Self::Text {
                    folded: after,
                    literal: after_literal,
                },
            ) => {
                after.starts_with(before.as_str())
                    && (!match_case || after_literal.starts_with(before_literal.as_str()))
            }
            (Self::Regex(before), Self::Regex(after)) => before.as_str() == after.as_str(),
            _ => false,
        }
    }

    fn count(&self, note: &Note, match_case: bool) -> usize {
        match self {
            Self::Text { folded, literal } if match_case => note
                .source
                .match_indices(literal.as_str())
                .take(MAX_MATCHES)
                .count(),
            Self::Text { folded, .. } => note
                .folded
                .text()
                .match_indices(folded.as_str())
                .take(MAX_MATCHES)
                .count(),
            Self::Regex(regex) => regex.find_iter(&note.source).take(MAX_MATCHES).count(),
        }
    }

    fn ranges(&self, note: &Note, match_case: bool) -> Vec<Range<usize>> {
        match self {
            Self::Text { literal, .. } if match_case => note
                .source
                .match_indices(literal.as_str())
                .take(MAX_MATCHES)
                .map(|(start, found)| start..start + found.len())
                .collect(),
            Self::Text { folded, .. } => note
                .folded
                .text()
                .match_indices(folded.as_str())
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

    fn matches_title(&self, title: &str, title_folded: &str, match_case: bool) -> bool {
        match self {
            Self::Text { literal, .. } if match_case => title.contains(literal.as_str()),
            Self::Text { folded, .. } => title_folded.contains(folded.as_str()),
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

    fn case_sensitive() -> SearchOptions {
        SearchOptions { match_case: true }
    }

    #[test]
    fn match_case_keeps_only_the_query_case_before_scoring() {
        let mut index = Index::new();
        index.upsert(
            path("Notes/Local.md"),
            "Local models keep notes private.\n\nThe local install is three commands.\n",
        );
        index.upsert(path("Notes/lower.md"), "local only, twice local.\n");
        index.upsert(path("Notes/LOCAL.md"), "LOCAL only.\n");

        let folded = index.search("local", 10).unwrap();
        assert_eq!(folded.len(), 3, "the default ignores case");

        let exact = index.search_with("local", 10, case_sensitive()).unwrap();
        assert_eq!(exact.len(), 2, "the all-caps note is gone");
        assert!(!paths(&exact).contains(&"Notes/LOCAL.md"));
        let hit = exact
            .iter()
            .find(|hit| hit.path.as_str() == "Notes/Local.md")
            .expect("the mixed-case note keeps its lowercase match");
        assert_eq!(hit.score, 1, "only the lowercase occurrence counts");
        let matched: Vec<&str> = hit
            .snippets
            .iter()
            .flat_map(|snippet| {
                snippet
                    .ranges
                    .iter()
                    .map(|range| &snippet.text[range.clone()])
            })
            .collect();
        assert_eq!(matched, ["local"], "the capitalized word is not a match");
    }

    #[test]
    fn match_case_applies_to_phrases_and_regexes() {
        let mut index = Index::new();
        index.upsert(
            path("Phrase.md"),
            "Local models run here.\n\nlocal models run there.\n",
        );

        let folded = index.search("\"local models\"", 10).unwrap();
        assert_eq!(folded[0].snippets.len(), 2);

        let exact = index
            .search_with("\"Local models\"", 10, case_sensitive())
            .unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].snippets.len(), 1);
        assert_eq!(exact[0].snippets[0].line, 1);

        assert_eq!(
            index
                .search_with("/local models/", 10, case_sensitive())
                .unwrap()[0]
                .snippets
                .len(),
            1
        );
        assert_eq!(
            index.search("/local models/", 10).unwrap()[0]
                .snippets
                .len(),
            2
        );
    }

    #[test]
    fn filters_stay_case_insensitive_under_match_case() {
        let index = index();
        assert_eq!(
            paths(
                &index
                    .search_with("tag:#PRIVACY", 10, case_sensitive())
                    .unwrap()
            ),
            ["Notes/UX/Privacy.md"]
        );
        assert_eq!(
            paths(
                &index
                    .search_with("path:NOTES", 10, case_sensitive())
                    .unwrap()
            ),
            ["Notes/UX/Privacy.md"]
        );
        assert_eq!(
            paths(
                &index
                    .search_with("file:LOCAL", 10, case_sensitive())
                    .unwrap()
            ),
            ["Pitches/Local LLMs.md"]
        );
    }

    #[test]
    fn the_limit_applies_after_case_filtering() {
        let mut index = Index::new();
        for (file, source) in [
            ("One.md", "local one\n"),
            ("Two.md", "local two\n"),
            ("Three.md", "LOCAL three\n"),
        ] {
            index.upsert(path(file), source);
        }
        let hits = index.search_with("local", 1, case_sensitive()).unwrap();
        assert_eq!(hits.len(), 1, "one case-matching file survives the limit");
        assert_ne!(hits[0].path.as_str(), "Three.md");
        assert_eq!(
            index
                .search_with("local", 2, case_sensitive())
                .unwrap()
                .len(),
            2
        );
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

    #[test]
    fn the_limit_returns_the_best_hits_in_order() {
        let mut index = Index::new();
        for (file, source) in [
            ("One.md", "word word word\n"),
            ("Two.md", "word word\n"),
            ("Three.md", "word\n"),
            ("Four.md", "word\n"),
            ("Five.md", "word local\n"),
        ] {
            index.upsert(path(file), source);
        }

        let all = index.search("word", 10).unwrap();
        assert_eq!(all.len(), 5);
        for limit in 1..all.len() {
            assert_eq!(
                index.search("word", limit).unwrap(),
                all[..limit],
                "limit {limit} keeps the best hits in order"
            );
        }
    }

    #[test]
    fn equal_scores_and_titles_are_ordered_by_path() {
        let mut index = Index::new();
        for file in ["Two/Note.md", "One/Note.md", "Three/Note.md"] {
            index.upsert(path(file), "shared words\n");
        }

        let hits = index.search("shared", 10).unwrap();
        assert_eq!(
            paths(&hits),
            ["One/Note.md", "Three/Note.md", "Two/Note.md"],
            "a tie falls back to the path, whatever order the notes were indexed in"
        );
    }

    fn session_matches(
        session: &mut SearchSession,
        index: &Index,
        query: &str,
        limit: usize,
        options: SearchOptions,
    ) {
        let cold = index.search_with(query, limit, options);
        let mut reused = session.search_with(index, query, limit, options);
        assert_eq!(reused, cold, "{query:?} limit {limit} {options:?}");
        // A second ask must not change what the first returned.
        let again = session.search_with(index, query, limit, options);
        if let Ok(hits) = &mut reused {
            hits.clear();
        }
        assert_eq!(again, cold, "{query:?} repeated");
    }

    #[test]
    fn a_session_returns_the_same_hits_as_a_cold_search() {
        let mut index = Index::new();
        for number in 0..40 {
            let file = format!("Folder {}/Note {number:02}.md", number % 4);
            let source = format!(
                "# Note {number}\n\nlocal models keep the latency budget private #{}.\n\n{}\n",
                if number % 2 == 0 {
                    "draft"
                } else {
                    "privacy/deep"
                },
                "The reading queue keeps growing. ".repeat(number % 5)
            );
            index.upsert(path(&file), &source);
        }

        let mut session = SearchSession::default();
        let queries = [
            "",
            "l",
            "lo",
            "loc",
            "loca",
            "local",
            "local m",
            "local mo",
            "local models",
            "local models private",
            "local zzz",
            "latency",
            "lat",
            "privacy",
            "priv",
            "the reading queue",
            "tag:#draft",
            "tag:#privacy/deep local",
            "path:folder file:note",
            "\"local models\"",
            "\"local models\" priv",
            "/latenc[a-z]/",
            "/latenc[a-z]/ local",
            "/zzz/",
        ];
        for query in queries {
            for limit in [1, 3, 60] {
                session_matches(&mut session, &index, query, limit, SearchOptions::default());
            }
            session_matches(&mut session, &index, query, 60, case_sensitive());
        }

        // Backspace walks back through the recent queries and the prefixes it kept.
        for query in [
            "local mode",
            "local mod",
            "local mo",
            "local m",
            "local ",
            "loc",
            "lo",
            "l",
        ] {
            session_matches(&mut session, &index, query, 60, SearchOptions::default());
        }
    }

    #[test]
    fn a_session_does_not_reuse_results_across_diverging_snapshots() {
        let note = path("Note.md");
        let mut left = Index::new();
        left.upsert(note.clone(), "old text");
        let mut right = left.clone();
        left.upsert(note.clone(), "still old");
        right.upsert(note.clone(), "new text");

        let mut session = SearchSession::default();
        assert!(session.search(&left, "new", 10).unwrap().is_empty());
        assert_eq!(session.search(&right, "new", 10).unwrap()[0].path, note);
    }

    #[test]
    fn a_session_starts_over_when_the_index_changes() {
        let mut index = index();
        let mut session = SearchSession::default();
        session_matches(&mut session, &index, "loc", 10, SearchOptions::default());
        session_matches(&mut session, &index, "local", 10, SearchOptions::default());

        index.upsert(path("Added.md"), "A local note that appears later.\n");
        session_matches(&mut session, &index, "local", 10, SearchOptions::default());

        assert!(index.remove(&path("Added.md")));
        session_matches(&mut session, &index, "local", 10, SearchOptions::default());
    }

    #[test]
    fn appended_terms_and_unchanged_regexes_reuse_the_previous_notes() {
        let mut index = Index::new();
        for number in 0..12 {
            index.upsert(
                path(&format!("Note {number:02}.md")),
                &format!("local models {number} keep the latency record.\n"),
            );
        }
        let mut session = SearchSession::default();
        for query in [
            "/local/",
            "/local/ models",
            "/local/ models latency",
            "/local/ model",
            "/local/",
            "local",
            "local models",
            "local models latency",
            "local",
        ] {
            session_matches(&mut session, &index, query, 60, SearchOptions::default());
        }
    }

    #[test]
    fn a_session_never_reuses_notes_across_a_narrower_filter() {
        let index = index();
        let mut session = SearchSession::default();
        for query in [
            "local",
            "local path:pitches",
            "local path:notes",
            "local path:pitches tag:#privacy",
            "local",
        ] {
            session_matches(&mut session, &index, query, 10, SearchOptions::default());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_scan_merges_back_into_one_order() {
        let mut index = Index::new();
        for number in 0..64 {
            let file = format!("Notes/Note {number:02}.md");
            let source = if number % 3 == 0 {
                format!("# Note {number}\n\nlocal models keep notes private.\n")
            } else {
                "# Note\n\nlocal models keep notes private.\n".to_owned()
            };
            index.upsert(path(&file), &source);
        }

        let query = Query::parse("local private", SearchOptions::default()).expect("valid query");
        let terms = query.ordered_terms();
        let notes: Vec<&Note> = index.notes.values().collect();
        let positions = index_positions(notes.len());
        let bytes: usize = notes.iter().map(|note| note.source.len()).sum();
        let sequential: Vec<(String, u32)> = scan_notes(&query, &terms, &notes, &positions)
            .into_iter()
            .map(|candidate| (candidate.note.path.as_str().to_owned(), candidate.score))
            .collect();
        for threads in [1, 2, 3, 8] {
            let split: Vec<(String, u32)> =
                scan_parallel(&query, &terms, &notes, &positions, threads, bytes)
                    .into_iter()
                    .map(|candidate| (candidate.note.path.as_str().to_owned(), candidate.score))
                    .collect();
            assert_eq!(split, sequential, "{threads} threads");
        }
    }
}
