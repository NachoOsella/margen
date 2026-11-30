//! Frontmatter: split a leading YAML block off a note and map it onto ordered properties.

use std::ops::Range;

use serde_yaml_ng::Value;

use crate::model::PropertyValue;

/// Split the note into properties and the span of the raw frontmatter block.
///
/// A frontmatter block opens with a `---` line at the very start of the file, after an optional
/// UTF-8 BOM, and closes with a `---` or `...` line. An unterminated block is not frontmatter: it
/// stays in the body, as Obsidian treats it.
pub(crate) fn split(source: &str) -> (Vec<(String, PropertyValue)>, Option<Range<usize>>) {
    let Some((yaml, span)) = locate(source) else {
        return (Vec::new(), None);
    };
    (properties(yaml), Some(span))
}

fn locate(source: &str) -> Option<(&str, Range<usize>)> {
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
    let open_end = source.len() - after_open.len();
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            return Some((
                &after_open[..offset],
                0..bom + open_end + offset + line.len(),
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
