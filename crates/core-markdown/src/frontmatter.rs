//! Frontmatter: split a leading YAML block off a note and map it onto ordered properties.

use std::ops::Range;

use serde_yaml_ng::Value;

use crate::model::{LinkOccurrence, PropertyValue};

/// A parsed frontmatter block.
pub(crate) struct Frontmatter {
    pub properties: Vec<(String, PropertyValue)>,
    /// Byte range of the whole block, delimiters included.
    pub span: Range<usize>,
    /// Wikilinks and embeds inside the values, in source order.
    pub links: Vec<LinkOccurrence>,
}

/// Split a note's frontmatter, when it has one.
///
/// A frontmatter block opens with a `---` line at the very start of the file, after an optional
/// UTF-8 BOM, and closes with a `---` or `...` line. An unterminated block is not frontmatter: it
/// stays in the body, as Obsidian treats it.
pub(crate) fn split(source: &str) -> Option<Frontmatter> {
    let (yaml, span, yaml_span) = locate(source)?;
    Some(Frontmatter {
        properties: properties(yaml),
        span,
        links: links(source, yaml_span),
    })
}

/// The YAML text, the span of the whole block, and the YAML text's own range in the source.
fn locate(source: &str) -> Option<(&str, Range<usize>, Range<usize>)> {
    // Editors on Windows may save a BOM. It belongs to the frontmatter span, so offsets stay
    // relative to the source the caller parsed.
    let (bom, source) = match source.strip_prefix('\u{feff}') {
        Some(rest) => (source.len() - rest.len(), rest),
        None => (0, source),
    };
    let rest = source.strip_prefix("---")?;
    let first_line_end = rest.find('\n')?;
    if !rest[..first_line_end].trim().is_empty() {
        return None;
    }
    let after_open = &rest[first_line_end + 1..];
    let content_start = bom + source.len() - after_open.len();
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            let content_end = content_start + offset;
            return Some((
                &after_open[..offset],
                0..content_end + line.len(),
                content_start..content_end,
            ));
        }
        offset += line.len();
    }
    None
}

fn properties(yaml: &str) -> Vec<(String, PropertyValue)> {
    let Ok(Value::Mapping(mapping)) = serde_yaml_ng::from_str::<Value>(yaml) else {
        return Vec::new();
    };
    mapping
        .iter()
        .map(|(key, value)| (key_text(key), property_value(value)))
        .collect()
}

fn key_text(key: &Value) -> String {
    match key {
        Value::String(text) => text.clone(),
        other => scalar_text(other),
    }
}

fn property_value(value: &Value) -> PropertyValue {
    match value {
        Value::Null => PropertyValue::Empty,
        Value::Bool(boolean) => PropertyValue::Bool(*boolean),
        Value::Number(number) => PropertyValue::Number(number.as_f64().unwrap_or_default()),
        Value::String(text) if is_iso_date(text) => PropertyValue::Date(text.clone()),
        Value::String(text) => PropertyValue::Text(text.clone()),
        Value::Sequence(items) => PropertyValue::List(items.iter().map(scalar_text).collect()),
        // The model has no nested property type; keep the structure readable instead of dropping
        // it, so the panel can show what the file holds.
        Value::Mapping(_) | Value::Tagged(_) => PropertyValue::Text(serialized(value)),
    }
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(boolean) => boolean.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        other => serialized(other),
    }
}

fn serialized(value: &Value) -> String {
    serde_yaml_ng::to_string(value)
        .map(|text| text.trim_end().to_string())
        .unwrap_or_default()
}

/// Wikilinks and embeds inside frontmatter values.
///
/// Keys and comments are skipped: a `[[note]]` used as a key is not a value, and `# see [[x]]` is a
/// comment. The span points at the construct as written, so the editor can highlight it.
fn links(source: &str, yaml: Range<usize>) -> Vec<LinkOccurrence> {
    let Some(block) = source.get(yaml.clone()) else {
        return Vec::new();
    };
    let mut links = Vec::new();
    let mut offset = 0;
    for line in block.split_inclusive('\n') {
        let line_start = yaml.start + offset;
        offset += line.len();
        let (comment, colon) = line_markers(line);
        let code = &line[..comment.unwrap_or(line.len())];
        let value_start = colon.map_or(0, |index| index + 1);
        scan_links(&code[value_start..], line_start + value_start, &mut links);
    }
    links
}

fn scan_links(text: &str, start: usize, links: &mut Vec<LinkOccurrence>) {
    let mut index = 0;
    while let Some(found) = text[index..].find("[[") {
        let open = index + found;
        let Some(close) = text[open + 2..].find("]]") else {
            break;
        };
        let inner_end = open + 2 + close;
        let end = inner_end + 2;
        let embed = text[..open].ends_with('!');
        let span_start = if embed { open - 1 } else { open };
        let (target, heading, alias) = crate::wikilink::split_inner(&text[open + 2..inner_end]);
        if !target.is_empty() || heading.is_some() {
            links.push(LinkOccurrence {
                target,
                heading,
                alias,
                embed,
                span: start + span_start..start + end,
            });
        }
        index = end;
    }
}

/// The byte offsets of the first YAML comment and of the first mapping colon in a line, ignoring
/// quoted text. A `#` opens a comment only at the start of the line or after whitespace.
fn line_markers(line: &str) -> (Option<usize>, Option<usize>) {
    let mut comment = None;
    let mut colon = None;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if let Some(active) = quote {
            match (active, character) {
                ('"', '\\') if !escaped => escaped = true,
                ('"', '"') if !escaped => quote = None,
                ('\'', '\'') => quote = None,
                _ => escaped = false,
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '#' if index == 0 || line[..index].ends_with(char::is_whitespace) => {
                comment = Some(index);
                break;
            }
            ':' if colon.is_none()
                && line[index + 1..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace) =>
            {
                colon = Some(index);
            }
            _ => {}
        }
    }
    (comment, colon)
}

/// `YYYY-MM-DD`. A timestamp with a time part stays text, since the panel edits dates.
fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
}
