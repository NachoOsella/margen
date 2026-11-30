//! Editing one setting without rewriting the file.
//!
//! The settings screen changes one value at a time. `toml_edit` keeps every other byte: comments,
//! key order, blank lines and the user's formatting. Prefer these functions over
//! [`Settings::to_toml`](crate::Settings::to_toml), which writes the whole file from the parsed
//! values and drops comments.

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::error::{ConfigError, Result};

/// A value the settings screen can write into a file.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    /// A TOML string.
    String(String),
    /// A TOML array of strings, as hotkey alternatives and recent vaults use.
    Strings(Vec<String>),
    /// A TOML boolean.
    Bool(bool),
    /// A TOML integer.
    Integer(i64),
    /// A TOML float. Written with a decimal point so TOML keeps it a float.
    Float(f64),
}

impl SettingValue {
    fn into_value(self) -> Value {
        match self {
            Self::String(text) => Value::from(text),
            Self::Strings(items) => Value::Array(items.into_iter().map(Value::from).collect()),
            Self::Bool(flag) => Value::from(flag),
            Self::Integer(number) => Value::from(number),
            Self::Float(number) => Value::from(number),
        }
    }
}

impl From<&str> for SettingValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for SettingValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<bool> for SettingValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for SettingValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<f64> for SettingValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<f32> for SettingValue {
    fn from(value: f32) -> Self {
        Self::Float(f64::from(value))
    }
}

impl From<Vec<String>> for SettingValue {
    fn from(value: Vec<String>) -> Self {
        Self::Strings(value)
    }
}

/// Replaces one setting and returns the whole document.
///
/// `path` names the key from the root, one segment per table, so a key that itself contains a
/// dot stays addressable: `set(source, &["hotkeys", "switcher:open"], "Mod+K")`.
///
/// Missing tables on the way are created. A path segment that is not a table, or a key that is a
/// section rather than a setting, is a [`ConfigError::Edit`]; text that is not TOML is a
/// [`ConfigError::Parse`]. The setting keeps its indentation, the comments above it and the
/// trailing comment on its line. A file that uses CRLF throughout still does after the edit.
pub fn set(source: &str, path: &[&str], value: impl Into<SettingValue>) -> Result<String> {
    let (segments, key) = split_path(path)?;
    let full = path.join(".");
    let mut document = parse(source)?;
    let table = table_mut(document.as_table_mut(), segments)?;

    // Never replace a section with a scalar: that would drop every setting inside it.
    if let Some(item) = table.get(key)
        && !item
            .as_value()
            .is_some_and(|value| !value.is_inline_table())
    {
        return Err(ConfigError::Edit(format!(
            "`{full}` is a section or a list, not a setting"
        )));
    }

    let mut value = value.into().into_value();
    // Replacing the value in place keeps the key's decor too, which is where toml_edit stores the
    // comments and blank lines above the setting. The value's own decor holds the spacing and the
    // trailing comment on its line.
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(existing) => {
            *value.decor_mut() = existing.decor().clone();
            *existing = value;
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
    Ok(with_line_endings(source, document.to_string()))
}

/// Removes one setting so its default applies again and returns the whole document.
///
/// Removing a key that is already absent, or from a section that does not exist, returns the
/// source unchanged. A path segment that is not a table, or a key that is a section rather than
/// a setting, is a [`ConfigError::Edit`]: removing `[editor]` would drop every setting inside it.
/// Line endings are preserved the same way as in [`set`].
pub fn remove(source: &str, path: &[&str]) -> Result<String> {
    let (segments, key) = split_path(path)?;
    let full = path.join(".");
    let mut document = parse(source)?;
    let mut table: &mut dyn TableLike = document.as_table_mut();
    let mut walked = String::new();
    for segment in segments {
        if !walked.is_empty() {
            walked.push('.');
        }
        walked.push_str(segment);
        let Some(item) = table.get_mut(segment) else {
            // The section does not exist, so neither does the setting.
            return Ok(source.to_owned());
        };
        table = item
            .as_table_like_mut()
            .ok_or_else(|| ConfigError::Edit(format!("`{walked}` is not a table")))?;
    }
    let Some(item) = table.get(key) else {
        return Ok(source.to_owned());
    };
    if item.is_table_like() || item.is_array_of_tables() {
        return Err(ConfigError::Edit(format!(
            "`{full}` is a section or a list, not a setting"
        )));
    }
    table.remove(key);
    Ok(with_line_endings(source, document.to_string()))
}

/// `toml_edit` writes LF; a file that uses CRLF throughout keeps CRLF.
fn with_line_endings(source: &str, output: String) -> String {
    if uses_crlf(source) {
        output.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        output
    }
}

/// Whether every line break in `source` is a CRLF.
fn uses_crlf(source: &str) -> bool {
    let bytes = source.as_bytes();
    source.contains('\n')
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| *byte != b'\n' || (index > 0 && bytes[index - 1] == b'\r'))
}

fn parse(source: &str) -> Result<DocumentMut> {
    source
        .parse::<DocumentMut>()
        .map_err(|error| ConfigError::Parse(error.to_string()))
}

fn split_path<'a>(path: &'a [&'a str]) -> Result<(&'a [&'a str], &'a str)> {
    let Some((key, segments)) = path.split_last() else {
        return Err(ConfigError::Edit("a setting path needs a key".to_owned()));
    };
    if key.is_empty() || segments.iter().any(|segment| segment.is_empty()) {
        return Err(ConfigError::Edit(
            "a setting path cannot contain an empty key".to_owned(),
        ));
    }
    Ok((segments, key))
}

fn table_mut<'a>(root: &'a mut dyn TableLike, segments: &[&str]) -> Result<&'a mut dyn TableLike> {
    let mut table = root;
    let mut walked = String::new();
    for segment in segments {
        if !walked.is_empty() {
            walked.push('.');
        }
        walked.push_str(segment);
        if !table.contains_key(segment) {
            // Creating a regular table is what prints a `[section]` header for a new section.
            table.insert(segment, Item::Table(Table::new()));
        }
        let item = table
            .get_mut(segment)
            .ok_or_else(|| ConfigError::Edit(format!("`{walked}` does not exist")))?;
        table = item
            .as_table_like_mut()
            .ok_or_else(|| ConfigError::Edit(format!("`{walked}` is not a table")))?;
    }
    Ok(table)
}
