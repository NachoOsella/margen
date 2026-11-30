//! Tag scanning inside a text run.
//!
//! The parser splits text runs produced by the CommonMark parser, never the source, so tags inside
//! code spans, code blocks, math or HTML are untouched by construction. Escapes and entities are
//! resolved by the parser beforehand, so the run's source slice decides whether a `#` was literal:
//! pulldown-cmark starts a new run at every escaped character, and decodes entities into runs of
//! their own.

use crate::model::Inline;

/// Push `text` onto `out`, lifting `#tag` runs out as [`Inline::Tag`].
///
/// `escaped_first` marks a run whose first character came from a backslash escape. That character
/// is literal text, so a `#` there cannot open a tag.
pub(crate) fn push_text(out: &mut Vec<Inline>, text: &str, escaped_first: bool) {
    if !text.contains('#') {
        push_plain(out, text);
        return;
    }
    // A run split off by an escape or an entity continues the previous word, so the boundary check
    // needs the text already emitted.
    let (previous_char, previous_token) = match out.last() {
        Some(Inline::Text(previous)) => {
            let trimmed = previous.trim_end();
            let start = trimmed
                .rfind(char::is_whitespace)
                .map_or(0, |index| index + 1);
            (
                previous.chars().next_back(),
                Some(trimmed[start..].to_string()),
            )
        }
        _ => (None, None),
    };
    let mut rest = 0;
    let mut index = 0;
    while let Some(found) = text[index..].find('#') {
        let hash = index + found;
        index = hash + 1;
        if hash == 0 && escaped_first {
            continue;
        }
        let Some(name) = tag_name_at(text, hash, previous_char, previous_token.as_deref()) else {
            continue;
        };
        push_plain(out, &text[rest..hash]);
        out.push(Inline::Tag {
            name: name.to_string(),
        });
        rest = hash + 1 + name.len();
        index = rest;
    }
    push_plain(out, &text[rest..]);
}

/// Push text the parser decoded from an entity or an escape. It cannot open a tag, so `&#35;` and
/// `\#` stay text.
pub(crate) fn push_decoded(out: &mut Vec<Inline>, text: &str) {
    push_plain(out, text);
}

fn push_plain(out: &mut Vec<Inline>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Inline::Text(previous)) => previous.push_str(text),
        _ => out.push(Inline::Text(text.to_string())),
    }
}

/// The tag name that starts at the `#` at `hash`, when the `#` opens a valid tag.
fn tag_name_at<'a>(
    text: &'a str,
    hash: usize,
    previous_char: Option<char>,
    previous_token: Option<&str>,
) -> Option<&'a str> {
    if !starts_tag(text, hash, previous_char, previous_token) {
        return None;
    }
    let name_start = hash + 1;
    let mut name_end = name_start;
    for character in text[name_start..].chars() {
        if !is_tag_character(character) {
            break;
        }
        name_end += character.len_utf8();
    }
    let name = &text[name_start..name_end];
    is_valid_tag_name(name).then_some(name)
}

/// A `#` opens a tag only after something that is not part of a word and outside a URL, so
/// `foo#bar`, `##bar` and `https://example.com/#frag` stay text.
fn starts_tag(
    text: &str,
    hash: usize,
    previous_char: Option<char>,
    previous_token: Option<&str>,
) -> bool {
    let before = text[..hash].chars().next_back().or(previous_char);
    if let Some(before) = before
        && (before.is_alphanumeric() || matches!(before, '_' | '#' | '&' | '/' | '-' | '\\' | ':'))
    {
        return false;
    }
    !opens_inside_url(previous_token, &text[..hash])
}

/// A `#` that continues a URL is a fragment, not a tag: `https://example.com/page#frag`.
fn opens_inside_url(previous_token: Option<&str>, prefix: &str) -> bool {
    let is_url_token = |token: &str| token.contains("://") || token.starts_with("www.");
    match prefix.rfind(char::is_whitespace) {
        Some(index) => is_url_token(prefix[index..].trim_start()),
        None => {
            // The token may have started in the run an escape or entity split off.
            let mut token = String::from(previous_token.unwrap_or_default());
            token.push_str(prefix);
            is_url_token(&token)
        }
    }
}

fn is_tag_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
}

/// Obsidian rejects tags that are only digits, in any script (`#٢` and `#2026` are not tags), and
/// tags with an empty path segment.
fn is_valid_tag_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("//")
        && name.chars().any(|character| !character.is_numeric())
}
