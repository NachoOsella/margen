//! Tag scanning inside a text run.
//!
//! The parser splits text runs produced by the CommonMark parser, never the source, so tags inside
//! code spans, code blocks or HTML are untouched by construction.

use crate::model::Inline;

/// Push `text` onto `out` as [`Inline::Text`], with `#tag` runs lifted out as [`Inline::Tag`].
pub(crate) fn push_text(out: &mut Vec<Inline>, text: &str, allow_tags: bool) {
    if !allow_tags || !text.contains('#') {
        push_text_run(out, text);
        return;
    }

    let mut rest = 0;
    let mut index = 0;
    while let Some(found) = text[index..].find('#') {
        let hash = index + found;
        index = hash + 1;
        let Some(name) = tag_name_at(text, hash) else {
            continue;
        };
        push_text_run(out, &text[rest..hash]);
        out.push(Inline::Tag {
            name: name.to_string(),
        });
        rest = hash + 1 + name.len();
        index = rest;
    }
    push_text_run(out, &text[rest..]);
}

fn push_text_run(out: &mut Vec<Inline>, text: &str) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Inline::Text(previous)) => previous.push_str(text),
        _ => out.push(Inline::Text(text.to_string())),
    }
}

/// The tag name that starts at the `#` at `hash`, when the `#` starts a valid tag.
fn tag_name_at(text: &str, hash: usize) -> Option<&str> {
    if !starts_tag(text, hash) {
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

/// A `#` opens a tag only at the start of a run or after something that is not part of a word,
/// so `foo#bar`, `##bar` and `&#39;` stay text.
fn starts_tag(text: &str, hash: usize) -> bool {
    match text[..hash].chars().next_back() {
        None => true,
        Some(previous) => {
            !previous.is_alphanumeric()
                && !matches!(previous, '_' | '#' | '&' | '/' | '-' | '\\' | ':')
        }
    }
}

fn is_tag_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
}

/// Obsidian rejects tags that are only digits, and tags with an empty path segment.
fn is_valid_tag_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("//")
        && name.chars().any(|character| !character.is_ascii_digit())
}
