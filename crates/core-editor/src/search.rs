use std::fmt;
use std::ops::Range;

use regex::{Regex, RegexBuilder};

use crate::Buffer;

/// How a find query is interpreted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMode {
    /// The query is matched literally; regex metacharacters are not special.
    #[default]
    Plain,
    Regex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub mode: SearchMode,
    /// Case-insensitive matching. Regex case folding still applies in both modes.
    pub case_insensitive: bool,
}

/// A query that could not be compiled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchError {
    message: String,
}

impl SearchError {
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SearchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SearchError {}

/// One match in the buffer, in characters. Empty matches are skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub range: Range<usize>,
}

fn compile(query: &str, options: SearchOptions) -> Result<Regex, SearchError> {
    let pattern = match options.mode {
        SearchMode::Plain => regex::escape(query),
        SearchMode::Regex => query.to_string(),
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(options.case_insensitive)
        .build()
        .map_err(|error| SearchError {
            message: error.to_string(),
        })
}

/// Every non-empty match of `query`, in document order.
pub fn find_all(
    buffer: &Buffer,
    query: &str,
    options: SearchOptions,
) -> Result<Vec<SearchMatch>, SearchError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let regex = compile(query, options)?;
    let text = buffer.text();
    Ok(regex
        .find_iter(&text)
        .filter(|found| found.start() < found.end())
        .map(|found| SearchMatch {
            range: buffer.byte_to_char(found.start())..buffer.byte_to_char(found.end()),
        })
        .collect())
}

/// Matches with the text that replaces each one. Plain replacements are literal; regex
/// replacements expand `$1` and `$name`. Empty matches are skipped so replacing cannot insert at
/// every character boundary.
pub(crate) fn replacements(
    buffer: &Buffer,
    query: &str,
    replacement: &str,
    options: SearchOptions,
) -> Result<Vec<(Range<usize>, String)>, SearchError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let regex = compile(query, options)?;
    let text = buffer.text();
    let mut out = Vec::new();
    for captures in regex.captures_iter(&text) {
        let Some(found) = captures.get(0) else {
            continue;
        };
        if found.start() == found.end() {
            continue;
        }
        let replaced = match options.mode {
            SearchMode::Plain => replacement.to_string(),
            SearchMode::Regex => {
                let mut expanded = String::new();
                captures.expand(replacement, &mut expanded);
                expanded
            }
        };
        out.push((
            buffer.byte_to_char(found.start())..buffer.byte_to_char(found.end()),
            replaced,
        ));
    }
    Ok(out)
}
