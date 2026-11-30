//! Editing frontmatter properties in place.
//!
//! The note's text stays the source of truth. An edit rewrites only the lines of the property it
//! touches (or appends one before the closing delimiter), so every other byte survives: comments,
//! quoting, key order, the body. A block that does not parse as a mapping is never rewritten.
//! After each edit the result is parsed again and must hold exactly the properties the edit
//! promised, otherwise the edit is refused and the caller keeps the original text.

use std::ops::Range;

use saphyr_parser::ScalarStyle;

use crate::frontmatter::{self, Yaml};
use crate::model::{PropertyValue, format_number};

/// The property types the panel offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyKind {
    Text,
    List,
    Number,
    Date,
    Checkbox,
}

impl PropertyKind {
    pub const ALL: [PropertyKind; 5] = [
        PropertyKind::Text,
        PropertyKind::List,
        PropertyKind::Number,
        PropertyKind::Date,
        PropertyKind::Checkbox,
    ];

    pub fn of(value: &PropertyValue) -> Self {
        match value {
            PropertyValue::Text(_) | PropertyValue::Empty => PropertyKind::Text,
            PropertyValue::List(_) => PropertyKind::List,
            PropertyValue::Number(_) => PropertyKind::Number,
            PropertyValue::Date(_) => PropertyKind::Date,
            PropertyValue::Bool(_) => PropertyKind::Checkbox,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PropertyKind::Text => "Text",
            PropertyKind::List => "List",
            PropertyKind::Number => "Number",
            PropertyKind::Date => "Date",
            PropertyKind::Checkbox => "Checkbox",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The frontmatter block is not a YAML mapping, so it is shown but not rewritten.
    Unparseable,
    /// The property is not in the note.
    Missing,
    /// A property with that name already exists.
    Duplicate,
    /// The key or value cannot be written as a property.
    Invalid(String),
    /// The edit would not have produced the requested properties. Nothing was changed.
    Refused,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::Unparseable => f.write_str("The properties block is not valid YAML"),
            EditError::Missing => f.write_str("The property no longer exists"),
            EditError::Duplicate => f.write_str("A property with that name already exists"),
            EditError::Invalid(reason) => f.write_str(reason),
            EditError::Refused => f.write_str("The properties could not be rewritten safely"),
        }
    }
}

impl std::error::Error for EditError {}

/// Whether properties can be edited: the note has no frontmatter, or its block is a valid mapping.
pub fn can_edit_properties(source: &str) -> bool {
    frontmatter::split(source).is_none_or(|block| block.valid)
}

/// Convert typed input to a value of `kind`. Lists split on commas.
pub fn value_from_text(kind: PropertyKind, text: &str) -> Result<PropertyValue, EditError> {
    let text = text.trim();
    match kind {
        PropertyKind::Text if text.is_empty() => Ok(PropertyValue::Empty),
        // The reader types any `YYYY-MM-DD` string as a date, quoted or not.
        PropertyKind::Text if frontmatter::is_iso_date(text) => {
            Ok(PropertyValue::Date(text.to_owned()))
        }
        PropertyKind::Text => Ok(PropertyValue::Text(text.to_owned())),
        PropertyKind::List => Ok(PropertyValue::List(
            text.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect(),
        )),
        PropertyKind::Number if text.is_empty() => Ok(PropertyValue::Empty),
        PropertyKind::Number => match text.parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(PropertyValue::Number(number)),
            _ => Err(EditError::Invalid(format!("\"{text}\" is not a number"))),
        },
        PropertyKind::Date if text.is_empty() => Ok(PropertyValue::Empty),
        PropertyKind::Date if frontmatter::is_iso_date(text) => {
            Ok(PropertyValue::Date(text.to_owned()))
        }
        PropertyKind::Date => Err(EditError::Invalid(
            "A date is written YYYY-MM-DD".to_owned(),
        )),
        PropertyKind::Checkbox => Ok(PropertyValue::Bool(text.eq_ignore_ascii_case("true"))),
    }
}

/// Convert an existing value to another type, keeping what carries over.
pub fn convert_property(value: &PropertyValue, kind: PropertyKind) -> PropertyValue {
    if PropertyKind::of(value) == kind && !matches!(value, PropertyValue::Empty) {
        return value.clone();
    }
    let text = value.text();
    match kind {
        PropertyKind::Text if text.is_empty() => PropertyValue::Empty,
        PropertyKind::Text => PropertyValue::Text(text),
        PropertyKind::List => match value {
            PropertyValue::Empty => PropertyValue::List(Vec::new()),
            _ => PropertyValue::List(vec![text]),
        },
        PropertyKind::Number => match value_from_text(kind, &text) {
            Ok(PropertyValue::Number(number)) => PropertyValue::Number(number),
            _ => PropertyValue::Number(0.0),
        },
        // No clock in the core: a value that is not a date becomes empty and the caller asks for one.
        PropertyKind::Date => value_from_text(kind, &text).unwrap_or(PropertyValue::Empty),
        PropertyKind::Checkbox => PropertyValue::Bool(text.eq_ignore_ascii_case("true")),
    }
}

/// Set `key` to `value`: replace the property when it exists, append it otherwise.
pub fn set_property(source: &str, key: &str, value: &PropertyValue) -> Result<String, EditError> {
    check_key(key)?;
    let Some(block) = frontmatter::split(source) else {
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let bom = if source.starts_with('\u{feff}') { 3 } else { 0 };
        let mut edited = String::with_capacity(source.len() + 32);
        edited.push_str(&source[..bom]);
        edited.push_str("---");
        edited.push_str(newline);
        edited.push_str(&render(key, value, newline));
        edited.push_str("---");
        edited.push_str(newline);
        edited.push_str(&source[bom..]);
        let expected = vec![(key.to_owned(), value.clone())];
        return verify(edited, source, &expected, (key, key));
    };
    if !block.valid {
        return Err(EditError::Unparseable);
    }
    let (_, _, yaml) = frontmatter::locate(source).ok_or(EditError::Unparseable)?;
    let newline = line_ending(source);
    let rendered = render(key, value, newline);
    let mut expected = block.properties.clone();
    let mut edited = String::with_capacity(source.len() + rendered.len());
    match entries(source, &yaml)
        .into_iter()
        .find(|entry| entry.key == key)
    {
        Some(entry) => {
            edited.push_str(&source[..entry.lines.start]);
            let old = block.properties.iter().find(|(name, _)| name == key);
            let old_lines = &source[entry.lines.clone()];
            let rendered = match (old, value) {
                (Some((_, PropertyValue::List(old))), PropertyValue::List(new)) => {
                    keep_list_items(&rendered, old_lines, old, new, key, newline)
                }
                _ => rendered,
            };
            edited.push_str(&with_comments(&rendered, old_lines));
            edited.push_str(&source[entry.lines.end..]);
            if let Some(slot) = expected.iter_mut().find(|(name, _)| name == key) {
                slot.1 = value.clone();
            }
        }
        None => {
            edited.push_str(&source[..yaml.end]);
            // An entry's last line may lack its newline only at the very end of the file, which
            // cannot precede a closing delimiter, but a CR-less final line is still guarded.
            if yaml.end > yaml.start && !source[..yaml.end].ends_with('\n') {
                edited.push_str(newline);
            }
            edited.push_str(&rendered);
            edited.push_str(&source[yaml.end..]);
            expected.push((key.to_owned(), value.clone()));
        }
    }
    verify(edited, source, &expected, (key, key))
}

/// A block list rewritten with the original text of every item whose value did not change, so a
/// single-quoted or commented element keeps its bytes. Any other layout (flow lists, multi-line
/// items) falls back to `rendered`.
fn keep_list_items(
    rendered: &str,
    old_lines: &str,
    old: &[String],
    new: &[String],
    key: &str,
    newline: &str,
) -> String {
    let lines: Vec<&str> = old_lines.split_inclusive('\n').skip(1).collect();
    let items: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let is_item = |line: &&str| line.trim_start().starts_with("- ");
    let first = old_lines.lines().next().unwrap_or_default();
    let head_is_bare = first.split_once(':').is_some_and(|(_, rest)| {
        let rest = rest.trim();
        rest.is_empty() || rest.starts_with('#')
    });
    if !head_is_bare || items.len() != old.len() || !items.iter().all(is_item) || new.is_empty() {
        return rendered.to_owned();
    }
    let mut out = format!("{}:{newline}", render_key(key));
    for (index, item) in new.iter().enumerate() {
        match items.get(index) {
            Some(line) if old.get(index) == Some(item) => {
                out.push_str(line.trim_end_matches(['\r', '\n']));
                out.push_str(newline);
            }
            _ => {
                out.push_str("  - ");
                out.push_str(&scalar(item, false));
                out.push_str(newline);
            }
        }
    }
    out
}

/// `rendered` with the comments of the entry it replaces: the trailing comment of the key line
/// goes on the first new line, and comment-only lines inside the old entry follow the new one.
/// Block scalar content is not scanned, since a `#` there is text and not a comment.
fn with_comments(rendered: &str, old: &str) -> String {
    let mut lines = old.split_inclusive('\n');
    let first = lines
        .next()
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n']);
    let comment = trailing_comment(first);
    let block_scalar = first
        .split_once(':')
        .is_some_and(|(_, value)| value.trim_start().starts_with(['|', '>']));
    let mut out = String::with_capacity(rendered.len() + old.len());
    let newline = if rendered.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    match (comment, rendered.find('\n')) {
        (Some(comment), Some(end)) => {
            let line_end = if rendered[..end].ends_with('\r') {
                end - 1
            } else {
                end
            };
            out.push_str(&rendered[..line_end]);
            out.push(' ');
            out.push_str(comment);
            out.push_str(&rendered[line_end..]);
        }
        _ => out.push_str(rendered),
    }
    if !block_scalar {
        for line in lines {
            if line.trim_start().starts_with('#') {
                out.push_str(line.trim_end_matches(['\r', '\n']));
                out.push_str(newline);
            }
        }
    }
    out
}

/// The `# comment` ending a `key: value` line, when there is one outside quotes.
fn trailing_comment(line: &str) -> Option<&str> {
    let mut quote = None;
    let mut previous = ' ';
    for (at, character) in line.char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '"' | '\'')
                && (previous.is_whitespace() || matches!(previous, ':' | '[' | '{' | ',')) =>
            {
                quote = Some(character)
            }
            None if character == '#' && previous.is_whitespace() && at > 0 => {
                return Some(line[at..].trim_end());
            }
            None => {}
        }
        previous = character;
    }
    None
}

/// Remove `key`, leaving every other line as it was.
pub fn remove_property(source: &str, key: &str) -> Result<String, EditError> {
    let (block, yaml) = editable(source)?;
    let entry = entries(source, &yaml)
        .into_iter()
        .find(|entry| entry.key == key)
        .ok_or(EditError::Missing)?;
    let mut edited = String::with_capacity(source.len());
    edited.push_str(&source[..entry.lines.start]);
    edited.push_str(&source[entry.lines.end..]);
    let mut expected = block.properties;
    if let Some(position) = expected.iter().position(|(name, _)| name == key) {
        expected.remove(position);
    }
    verify(edited, source, &expected, (key, key))
}

/// Rename `old` to `new`, keeping its value text untouched.
pub fn rename_property(source: &str, old: &str, new: &str) -> Result<String, EditError> {
    check_key(new)?;
    if old == new {
        return Ok(source.to_owned());
    }
    let (block, yaml) = editable(source)?;
    let found = entries(source, &yaml);
    if found.iter().any(|entry| entry.key == new) {
        return Err(EditError::Duplicate);
    }
    let entry = found
        .into_iter()
        .find(|entry| entry.key == old)
        .ok_or(EditError::Missing)?;
    let mut edited = String::with_capacity(source.len() + new.len());
    edited.push_str(&source[..entry.key_span.start]);
    edited.push_str(&render_key(new));
    edited.push_str(&source[entry.key_span.end..]);
    let mut expected = block.properties;
    if let Some(slot) = expected.iter_mut().find(|(name, _)| name == old) {
        slot.0 = new.to_owned();
    }
    verify(edited, source, &expected, (old, new))
}

fn editable(source: &str) -> Result<(frontmatter::Frontmatter, Range<usize>), EditError> {
    let block = frontmatter::split(source).ok_or(EditError::Missing)?;
    if !block.valid {
        return Err(EditError::Unparseable);
    }
    let (_, _, yaml) = frontmatter::locate(source).ok_or(EditError::Unparseable)?;
    Ok((block, yaml))
}

/// Accept an edit only when the result parses to `expected` and the text outside the frontmatter
/// is the original, byte for byte.
fn verify(
    edited: String,
    original: &str,
    expected: &[(String, PropertyValue)],
    keys: (&str, &str),
) -> Result<String, EditError> {
    let before = frontmatter::split(original);
    let after = frontmatter::split(&edited).ok_or(EditError::Refused)?;
    let body = |source: &str, block: Option<&frontmatter::Frontmatter>| {
        let start = block.map_or(0, |block| block.span.end);
        source[start.min(source.len())..].to_owned()
    };
    // A note without frontmatter keeps its start after the new block; the BOM is not body text.
    let same_body = if before.is_none() {
        edited.ends_with(original.trim_start_matches('\u{feff}'))
    } else {
        body(&edited, Some(&after)) == body(original, before.as_ref())
    };
    if !after.valid || !same_body || after.properties.as_slice() != expected {
        return Err(EditError::Refused);
    }
    // The model flattens types and aliases, so an anchor redefined by the edit can change what
    // another property means without changing the model. Everything outside the edited key must
    // keep its typed value.
    let others = |block: &frontmatter::Frontmatter, key: &str| {
        block
            .raw
            .iter()
            .filter(|(name, _)| name != key)
            .map(|entry| format!("{entry:?}"))
            .collect::<Vec<_>>()
    };
    let unchanged = before
        .as_ref()
        .is_none_or(|before| others(before, keys.0) == others(&after, keys.1));
    if !unchanged {
        return Err(EditError::Refused);
    }
    Ok(edited)
}

fn check_key(key: &str) -> Result<(), EditError> {
    if key.trim().is_empty() {
        return Err(EditError::Invalid("A property needs a name".to_owned()));
    }
    if key.contains(['\n', '\r']) {
        return Err(EditError::Invalid("A property name is one line".to_owned()));
    }
    Ok(())
}

fn line_ending(source: &str) -> &'static str {
    match source.find('\n') {
        Some(at) if source[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// One top-level `key: value` entry of the frontmatter mapping.
struct Entry {
    key: String,
    /// The key as written, quotes included.
    key_span: Range<usize>,
    /// The key line through the last line of its value, trailing blanks and comments excluded.
    lines: Range<usize>,
}

/// Top-level entries start at a line with no indentation that is not a comment. The caller has
/// checked the block parses as a mapping, and [`verify`] checks the edit against the real parser,
/// so an unusual layout is refused rather than mangled.
fn entries(source: &str, yaml: &Range<usize>) -> Vec<Entry> {
    let mut found: Vec<Entry> = Vec::new();
    let mut offset = yaml.start;
    for line in source[yaml.clone()].split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() || trimmed.trim_start().starts_with('#') {
            // Blank and comment lines belong to no entry until a value line follows them.
            continue;
        }
        let key = if trimmed.starts_with([' ', '\t']) {
            None
        } else {
            key_of(trimmed)
        };
        match (key, found.last_mut()) {
            (Some((key, span)), _) => found.push(Entry {
                key,
                key_span: start + span.start..start + span.end,
                lines: start..offset,
            }),
            // Indented lines and column-0 sequence items continue the previous entry.
            (None, Some(last)) => last.lines.end = offset,
            (None, None) => {}
        }
    }
    found
}

/// The key of a `key: ...` line and where it sits in the line.
fn key_of(line: &str) -> Option<(String, Range<usize>)> {
    let first = line.chars().next()?;
    if first == '"' || first == '\'' {
        let close = quoted_end(line, first)?;
        let after = line[close + 1..].trim_start();
        if !(after.starts_with(':') && (after.len() == 1 || after[1..].starts_with([' ', '\t']))) {
            return None;
        }
        let inner = &line[1..close];
        let key = if first == '"' {
            frontmatter::decode_double_quoted(inner)
        } else {
            inner.replace("''", "'")
        };
        return Some((key, 0..close + 1));
    }
    if line.starts_with(['-', '?', '[', '{', '!', '&', '*', '|', '>', '%', '@', '`']) {
        // A `- ` line is a sequence item of the previous key. Plain keys may start with `-`
        // only when no space follows.
        if line.starts_with("- ") || line == "-" || !line.starts_with('-') {
            return None;
        }
    }
    let mut search = 0;
    while let Some(found) = line[search..].find(':') {
        let at = search + found;
        let rest = &line[at + 1..];
        if rest.is_empty() || rest.starts_with([' ', '\t']) {
            let key = line[..at].trim_end();
            return (!key.is_empty()).then(|| (key.to_owned(), 0..key.len()));
        }
        search = at + 1;
    }
    None
}

fn quoted_end(line: &str, quote: char) -> Option<usize> {
    let mut characters = line.char_indices().skip(1);
    let mut escaped = false;
    while let Some((at, character)) = characters.next() {
        if quote == '"' {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Some(at);
            }
        } else if character == '\'' {
            if line[at + 1..].starts_with('\'') {
                characters.next();
            } else {
                return Some(at);
            }
        }
    }
    None
}

fn render(key: &str, value: &PropertyValue, newline: &str) -> String {
    let key = render_key(key);
    match value {
        PropertyValue::Empty => format!("{key}:{newline}"),
        PropertyValue::List(items) if items.is_empty() => format!("{key}: []{newline}"),
        PropertyValue::List(items) => {
            let mut text = format!("{key}:{newline}");
            for item in items {
                text.push_str("  - ");
                text.push_str(&scalar(item, false));
                text.push_str(newline);
            }
            text
        }
        PropertyValue::Text(text) => format!("{key}: {}{newline}", scalar(text, false)),
        PropertyValue::Date(text) => format!("{key}: {}{newline}", scalar(text, true)),
        PropertyValue::Number(number) => format!("{key}: {}{newline}", format_number(*number)),
        PropertyValue::Bool(boolean) => format!("{key}: {boolean}{newline}"),
    }
}

fn render_key(key: &str) -> String {
    scalar(key, false)
}

/// A string as a YAML scalar: plain when it reads back as the same string, double-quoted
/// otherwise. `is_date` lets an ISO date stay unquoted so it keeps its type.
fn scalar(text: &str, is_date: bool) -> String {
    let plain_safe = !text.is_empty()
        && text.trim() == text
        && !text.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|',
        ])
        && !text.starts_with(['>', '\'', '"', '%', '@', '`'])
        && !text.contains(": ")
        && !text.ends_with(':')
        && !text.contains(" #")
        && !text.contains(['\n', '\r', '\t'])
        && !text.chars().any(char::is_control)
        && match frontmatter::resolve(text, ScalarStyle::Plain, None) {
            Yaml::String(resolved) => {
                resolved == text && (is_date || !frontmatter::is_iso_date(text))
            }
            _ => false,
        };
    if plain_safe {
        return text.to_owned();
    }
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            character if character.is_control() => {
                quoted.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}
