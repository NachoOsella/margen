//! The vault index for the React reader, run inside a Web Worker.
//!
//! A thin wasm-bindgen layer over `core_index::Index`: the worker adds each note's source, then
//! asks for quick-switcher matches, backlinks and full-text hits. Results cross the boundary as
//! JSON strings, which keeps the API small and avoids a serde-wasm dependency. Every rule
//! (matching, link resolution, search syntax and snippets) is the desktop app's.

use core_index::{Backlink, Index, QuickMatch, SearchHit};
use core_vault::VaultPath;
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct QuickRow<'a> {
    path: &'a str,
    title: &'a str,
}

#[derive(Serialize)]
struct BacklinkRow<'a> {
    source: &'a str,
    line: usize,
    context: &'a str,
    /// UTF-16 offsets of the link inside `context`, ready for `String.slice` in JavaScript.
    highlight: [usize; 2],
    /// The link sits in the frontmatter, so the reader shows it as a property, not in the text.
    property: bool,
}

#[derive(Serialize)]
struct SnippetRow<'a> {
    line: usize,
    text: &'a str,
    ranges: Vec<[usize; 2]>,
}

#[derive(Serialize)]
struct HitRow<'a> {
    path: &'a str,
    title: &'a str,
    snippets: Vec<SnippetRow<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum SearchResult<'a> {
    Ok { hits: Vec<HitRow<'a>> },
    Invalid { message: String },
}

/// UTF-16 offset of byte `at` in `text`.
fn utf16(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].encode_utf16().count()
}

fn range16(text: &str, range: &std::ops::Range<usize>) -> [usize; 2] {
    [utf16(text, range.start), utf16(text, range.end)]
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

#[wasm_bindgen]
pub struct VaultIndex {
    index: Index,
}

#[wasm_bindgen]
impl VaultIndex {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            index: Index::new(),
        }
    }

    /// Indexes one note. Returns false for a path the vault model rejects.
    pub fn add(&mut self, path: &str, source: &str) -> bool {
        match VaultPath::new(path) {
            Ok(path) => {
                self.index.upsert(path, source);
                true
            }
            Err(_) => false,
        }
    }

    /// `Index::quick_switch` as JSON: `[{ path, title }]`, best first.
    pub fn quick(&self, query: &str, limit: usize) -> String {
        let matches: Vec<QuickMatch> = self.index.quick_switch(query, limit);
        let rows: Vec<QuickRow> = matches
            .iter()
            .map(|entry| QuickRow {
                path: entry.path.as_str(),
                title: &entry.title,
            })
            .collect();
        json(&rows)
    }

    /// `Index::backlinks` as JSON: `[{ source, line, context, highlight }]`.
    pub fn backlinks(&self, path: &str) -> String {
        let Ok(path) = VaultPath::new(path) else {
            return "[]".to_owned();
        };
        let entries: Vec<Backlink> = self.index.backlinks(&path);
        // `backlinks` is built from `inbound_occurrences` in the same order, so the two line up;
        // the occurrence says whether a link is in the frontmatter.
        let occurrences = self.index.inbound_occurrences(&path);
        let rows: Vec<BacklinkRow> = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| BacklinkRow {
                source: entry.source.as_str(),
                line: entry.line,
                context: &entry.context,
                highlight: range16(&entry.context, &entry.highlight),
                property: occurrences
                    .get(i)
                    .is_some_and(|(source, link)| source == &entry.source && link.style.is_some()),
            })
            .collect();
        json(&rows)
    }

    /// `Index::search` as JSON: `{ status: "ok", hits }` or `{ status: "invalid", message }`.
    pub fn search(&self, query: &str, limit: usize) -> String {
        match self.index.search(query, limit) {
            Ok(hits) => {
                let hits: Vec<HitRow> = hits.iter().map(hit_row).collect();
                json(&SearchResult::Ok { hits })
            }
            Err(error) => json(&SearchResult::Invalid {
                message: error.to_string(),
            }),
        }
    }
}

impl Default for VaultIndex {
    fn default() -> Self {
        Self::new()
    }
}

fn hit_row(hit: &SearchHit) -> HitRow<'_> {
    HitRow {
        path: hit.path.as_str(),
        title: &hit.title,
        snippets: hit
            .snippets
            .iter()
            .map(|snippet| SnippetRow {
                line: snippet.line,
                text: &snippet.text,
                ranges: snippet
                    .ranges
                    .iter()
                    .map(|range| range16(&snippet.text, range))
                    .collect(),
            })
            .collect(),
    }
}
