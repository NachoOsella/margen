//! Typed reads from a parsed TOML table that never fail.
//!
//! Every getter removes its key from the table and returns the caller's default when the key is
//! missing or has the wrong type. What remains after a section has been read is reported as
//! unknown keys, which is how forward compatibility works without `deny_unknown_fields`.

use serde::de::DeserializeOwned;
use toml::{Table, Value};

use crate::warn::Warnings;

/// Joins a parent path such as `editor` with a key such as `font_size`.
pub(crate) fn path(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_owned()
    } else {
        format!("{parent}.{key}")
    }
}

/// Removes `key` and reads it as a table.
///
/// A missing key is an empty table, so every field inside falls back to its default. A value of
/// another type is a warning and an empty table.
pub(crate) fn table(warnings: &mut Warnings, parent: &str, table: &mut Table, key: &str) -> Table {
    match table.remove(key) {
        None => Table::new(),
        Some(Value::Table(table)) => table,
        Some(other) => {
            warnings.invalid(
                path(parent, key),
                format!(
                    "expected a table, found {}; using the defaults",
                    other.type_str()
                ),
            );
            Table::new()
        }
    }
}

/// Removes `key` and deserializes it, returning `default` when the key is missing or invalid.
///
/// Integers are accepted where a float is expected, so `font_size = 18` and `font_size = 18.0`
/// both work.
pub(crate) fn take<T: DeserializeOwned>(
    warnings: &mut Warnings,
    parent: &str,
    table: &mut Table,
    key: &str,
    default: T,
) -> T {
    let Some(value) = table.remove(key) else {
        return default;
    };
    match T::deserialize(value) {
        Ok(value) => value,
        Err(error) => {
            warnings.invalid(path(parent, key), format!("{error}; using the default"));
            default
        }
    }
}

/// Like [`take`], but the value must also be finite and greater than zero.
///
/// Font sizes, line heights, the readable width and window sizes have no upper bound: the window
/// manager and the layout clamp what does not fit. Zero and negative values would make a pane or
/// a line disappear, so they fall back to the default.
pub(crate) fn take_positive(
    warnings: &mut Warnings,
    parent: &str,
    table: &mut Table,
    key: &str,
    default: f32,
) -> f32 {
    let value = take::<f32>(warnings, parent, table, key, default);
    if value.is_finite() && value > 0.0 {
        value
    } else {
        warnings.invalid(
            path(parent, key),
            format!("expected a positive number, found {value}; using the default"),
        );
        default
    }
}

/// Like [`take`], but the value must also be finite and within `0..=1`.
///
/// A ratio outside that range would put a pane outside its row, so it falls back to the default.
pub(crate) fn take_ratio(
    warnings: &mut Warnings,
    parent: &str,
    table: &mut Table,
    key: &str,
    default: f32,
) -> f32 {
    let value = take::<f32>(warnings, parent, table, key, default);
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        value
    } else {
        warnings.invalid(
            path(parent, key),
            format!("expected a ratio between 0 and 1, found {value}; using the default"),
        );
        default
    }
}

/// Reports every key left in `table` as unknown.
pub(crate) fn unknown(warnings: &mut Warnings, parent: &str, table: &Table) {
    for key in table.keys() {
        warnings.unknown(path(parent, key));
    }
}
