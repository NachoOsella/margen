//! Vault preferences for Vim input.

use std::collections::BTreeMap;

use serde::Serialize;
use toml::{Table, Value};

use crate::{reader, warn::Warnings};

pub const VIM_MIN_ESCAPE_TIMEOUT_MS: u64 = 50;
pub const VIM_MAX_ESCAPE_TIMEOUT_MS: u64 = 2000;
pub const VIM_MIN_SCROLL_STEP_LINES: u32 = 1;
pub const VIM_MAX_SCROLL_STEP_LINES: u32 = 50;
pub const VIM_MIN_HALF_PAGE_RATIO: f32 = 0.1;
pub const VIM_MAX_HALF_PAGE_RATIO: f32 = 1.0;

/// Optional modal editing, reading, and navigation preferences.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Vim {
    pub enabled: bool,
    pub editor_motions: bool,
    pub reading_motions: bool,
    pub navigation_motions: bool,
    pub start_in_insert_mode: bool,
    pub use_system_clipboard: bool,
    /// Two non-whitespace ASCII characters, or empty to disable.
    pub escape_sequence: String,
    pub escape_timeout_ms: u64,
    pub scroll_step_lines: u32,
    pub scroll_half_page_ratio: f32,
    pub show_mode_indicator: bool,
    /// Editor key sequence overrides. Empty targets disable the binding.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub normal: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub visual: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub insert: BTreeMap<String, String>,
    /// Reader key sequences mapped to action IDs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub reading: BTreeMap<String, String>,
    /// Explorer key sequences mapped to action IDs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub navigation: BTreeMap<String, String>,
}

impl Default for Vim {
    fn default() -> Self {
        Self {
            enabled: false,
            editor_motions: true,
            reading_motions: true,
            navigation_motions: true,
            start_in_insert_mode: false,
            use_system_clipboard: true,
            escape_sequence: String::new(),
            escape_timeout_ms: 300,
            scroll_step_lines: 3,
            scroll_half_page_ratio: 0.5,
            show_mode_indicator: true,
            normal: BTreeMap::new(),
            visual: BTreeMap::new(),
            insert: BTreeMap::new(),
            reading: BTreeMap::new(),
            navigation: BTreeMap::new(),
        }
    }
}

impl Vim {
    pub(crate) fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "vim");
        let mut escape_sequence = reader::take(
            warnings,
            "vim",
            &mut table,
            "escape_sequence",
            defaults.escape_sequence,
        );
        if !escape_sequence.is_empty()
            && !(escape_sequence.len() == 2
                && escape_sequence.bytes().all(|b| b.is_ascii_graphic()))
        {
            warnings.invalid(
                "vim.escape_sequence",
                "expected two printable non-whitespace ASCII characters; using the default",
            );
            escape_sequence.clear();
        }
        let mut ratio = reader::take(
            warnings,
            "vim",
            &mut table,
            "scroll_half_page_ratio",
            f64::from(defaults.scroll_half_page_ratio),
        );
        if !ratio.is_finite() {
            warnings.invalid(
                "vim.scroll_half_page_ratio",
                "expected a finite number; using the default",
            );
            ratio = f64::from(defaults.scroll_half_page_ratio);
        }
        let vim = Self {
            enabled: reader::take(warnings, "vim", &mut table, "enabled", defaults.enabled),
            editor_motions: reader::take(
                warnings,
                "vim",
                &mut table,
                "editor_motions",
                defaults.editor_motions,
            ),
            reading_motions: reader::take(
                warnings,
                "vim",
                &mut table,
                "reading_motions",
                defaults.reading_motions,
            ),
            navigation_motions: reader::take(
                warnings,
                "vim",
                &mut table,
                "navigation_motions",
                defaults.navigation_motions,
            ),
            start_in_insert_mode: reader::take(
                warnings,
                "vim",
                &mut table,
                "start_in_insert_mode",
                defaults.start_in_insert_mode,
            ),
            use_system_clipboard: reader::take(
                warnings,
                "vim",
                &mut table,
                "use_system_clipboard",
                defaults.use_system_clipboard,
            ),
            escape_sequence,
            escape_timeout_ms: integer(
                warnings,
                &mut table,
                "escape_timeout_ms",
                defaults.escape_timeout_ms as i64,
                VIM_MIN_ESCAPE_TIMEOUT_MS as i64,
                VIM_MAX_ESCAPE_TIMEOUT_MS as i64,
            ) as u64,
            scroll_step_lines: integer(
                warnings,
                &mut table,
                "scroll_step_lines",
                i64::from(defaults.scroll_step_lines),
                i64::from(VIM_MIN_SCROLL_STEP_LINES),
                i64::from(VIM_MAX_SCROLL_STEP_LINES),
            ) as u32,
            scroll_half_page_ratio: clamp(
                warnings,
                "scroll_half_page_ratio",
                ratio as f32,
                VIM_MIN_HALF_PAGE_RATIO,
                VIM_MAX_HALF_PAGE_RATIO,
                f32::clamp,
            ),
            show_mode_indicator: reader::take(
                warnings,
                "vim",
                &mut table,
                "show_mode_indicator",
                defaults.show_mode_indicator,
            ),
            normal: keymap(warnings, &mut table, "normal"),
            visual: keymap(warnings, &mut table, "visual"),
            insert: keymap(warnings, &mut table, "insert"),
            reading: keymap(warnings, &mut table, "reading"),
            navigation: keymap(warnings, &mut table, "navigation"),
        };
        reader::unknown(warnings, "vim", &table);
        vim
    }
}

fn integer(
    warnings: &mut Warnings,
    table: &mut Table,
    key: &str,
    default: i64,
    min: i64,
    max: i64,
) -> i64 {
    let value = reader::take(warnings, "vim", table, key, default);
    clamp(warnings, key, value, min, max, i64::clamp)
}

fn clamp<T: Copy + PartialEq + std::fmt::Display>(
    warnings: &mut Warnings,
    key: &str,
    value: T,
    min: T,
    max: T,
    clamp: impl FnOnce(T, T, T) -> T,
) -> T {
    let clamped = clamp(value, min, max);
    if clamped != value {
        warnings.invalid(
            reader::path("vim", key),
            format!("expected {min} to {max}, found {value}; using {clamped}"),
        );
    }
    clamped
}

fn keymap(warnings: &mut Warnings, table: &mut Table, section: &str) -> BTreeMap<String, String> {
    let path = reader::path("vim", section);
    reader::table(warnings, "vim", table, section)
        .into_iter()
        .filter_map(|(key, value)| match value {
            Value::String(target) if !key.is_empty() => Some((key, target)),
            _ => {
                warnings.invalid(
                    reader::path(&path, &key),
                    "expected a non-empty key and a string target; ignoring the binding",
                );
                None
            }
        })
        .collect()
}
