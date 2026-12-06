//! Device settings: window size, interface zoom, recent vaults, last open notes and sidebar
//! widths.
//!
//! These never sync. The caller chooses where the file lives, usually the platform's application
//! configuration folder, and resolves the paths inside it.

use std::collections::BTreeMap;

use serde::Serialize;
use toml::{Table, Value};

use crate::error::{ConfigError, Result};
use crate::reader;
use crate::warn::{Loaded, Warnings};

/// Window size and state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Window {
    /// Width in logical pixels.
    pub width: f32,
    /// Height in logical pixels.
    pub height: f32,
    /// Whether the window was maximized when the app last closed.
    pub maximized: bool,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 800.0,
            maximized: false,
        }
    }
}

impl Window {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "window");
        let window = Self {
            width: reader::take_positive(warnings, "window", &mut table, "width", defaults.width),
            height: reader::take_positive(
                warnings,
                "window",
                &mut table,
                "height",
                defaults.height,
            ),
            maximized: reader::take(
                warnings,
                "window",
                &mut table,
                "maximized",
                defaults.maximized,
            ),
        };
        reader::unknown(warnings, "window", &table);
        window
    }
}

/// The smallest interface zoom a device file may hold, as a factor of the default size.
pub const UI_ZOOM_MIN: f32 = 0.7;
/// The largest interface zoom a device file may hold.
pub const UI_ZOOM_MAX: f32 = 2.0;

/// One sidebar's width and collapsed state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sidebar {
    /// Width in logical pixels.
    pub width: f32,
    /// Whether the sidebar is collapsed.
    pub collapsed: bool,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            width: 260.0,
            collapsed: false,
        }
    }
}

impl Sidebar {
    fn read(warnings: &mut Warnings, root: &mut Table, key: &str, defaults: Self) -> Self {
        let mut table = reader::table(warnings, "", root, key);
        let sidebar = Self {
            width: reader::take_positive(warnings, key, &mut table, "width", defaults.width),
            collapsed: reader::take(warnings, key, &mut table, "collapsed", defaults.collapsed),
        };
        reader::unknown(warnings, key, &table);
        sidebar
    }

    /// The right sidebar starts collapsed, as in Obsidian.
    fn collapsed_by_default() -> Self {
        Self {
            collapsed: true,
            ..Self::default()
        }
    }
}

/// Settings that belong to this device: what to reopen and how the window looked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DeviceSettings {
    /// Vault folders, most recently opened first. The caller decides what a path means.
    pub recent_vaults: Vec<String>,
    /// Notes to reopen per vault, most recent first. The key is the entry in
    /// [`Self::recent_vaults`]; the values are vault-relative paths.
    pub last_open_files: BTreeMap<String, Vec<String>>,
    pub window: Window,
    pub left_sidebar: Sidebar,
    pub right_sidebar: Sidebar,
    /// The width ratio of the left pane when a pane splits in two, between 0 and 1.
    pub split_ratio: f32,
    /// The whole interface's zoom, 1 at the default size, between [`UI_ZOOM_MIN`] and
    /// [`UI_ZOOM_MAX`]. Each device keeps its own: a laptop and an external monitor want
    /// different sizes.
    pub ui_zoom: f32,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            recent_vaults: Vec::new(),
            last_open_files: BTreeMap::new(),
            window: Window::default(),
            left_sidebar: Sidebar::default(),
            right_sidebar: Sidebar::collapsed_by_default(),
            split_ratio: 0.5,
            ui_zoom: 1.0,
        }
    }
}

impl DeviceSettings {
    /// Reads a device settings file. A missing file is the caller's concern: use
    /// [`Self::default`] or [`Loaded::new`].
    pub fn parse(source: &str) -> Result<Loaded<Self>> {
        let mut root: Table =
            toml::from_str(source).map_err(|error| ConfigError::Parse(error.to_string()))?;
        let mut warnings = Warnings::default();
        let defaults = Self::default();

        let recent_vaults = reader::take(
            &mut warnings,
            "",
            &mut root,
            "recent_vaults",
            defaults.recent_vaults,
        );
        let last_open_files = read_last_open_files(&mut warnings, &mut root);
        let window = Window::read(&mut warnings, &mut root);
        let left_sidebar = Sidebar::read(
            &mut warnings,
            &mut root,
            "left_sidebar",
            defaults.left_sidebar,
        );
        let right_sidebar = Sidebar::read(
            &mut warnings,
            &mut root,
            "right_sidebar",
            defaults.right_sidebar,
        );
        let split_ratio = reader::take_ratio(
            &mut warnings,
            "",
            &mut root,
            "split_ratio",
            defaults.split_ratio,
        );
        let ui_zoom = read_ui_zoom(&mut warnings, &mut root, defaults.ui_zoom);
        reader::unknown(&mut warnings, "", &root);

        Ok(Loaded {
            value: Self {
                recent_vaults,
                last_open_files,
                window,
                left_sidebar,
                right_sidebar,
                split_ratio,
                ui_zoom,
            },
            warnings: warnings.finish(),
        })
    }

    /// Writes the whole device settings file.
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|error| ConfigError::Serialize(error.to_string()))
    }
}

/// The interface zoom, falling back to the default when it is outside the supported range.
fn read_ui_zoom(warnings: &mut Warnings, root: &mut Table, default: f32) -> f32 {
    let value = reader::take::<f32>(warnings, "", root, "ui_zoom", default);
    if value.is_finite() && (UI_ZOOM_MIN..=UI_ZOOM_MAX).contains(&value) {
        value
    } else {
        warnings.invalid(
            reader::path("", "ui_zoom"),
            format!(
                "expected a zoom between {UI_ZOOM_MIN} and {UI_ZOOM_MAX}, found {value}; using the default"
            ),
        );
        default
    }
}

fn read_last_open_files(
    warnings: &mut Warnings,
    root: &mut Table,
) -> BTreeMap<String, Vec<String>> {
    let mut table = reader::table(warnings, "", root, "last_open_files");
    let mut last_open_files = BTreeMap::new();
    for (vault, value) in std::mem::take(&mut table) {
        let key = reader::path("last_open_files", &vault);
        match read_paths(value) {
            Ok(paths) => {
                last_open_files.insert(vault, paths);
            }
            Err(detail) => warnings.invalid(
                key,
                format!("{detail}; forgetting the notes for this vault"),
            ),
        }
    }
    last_open_files
}

fn read_paths(value: Value) -> std::result::Result<Vec<String>, String> {
    match value {
        Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                Value::String(path) => Ok(path),
                other => Err(format!("expected note paths, found {}", other.type_str())),
            })
            .collect(),
        other => Err(format!(
            "expected an array of note paths, found {}",
            other.type_str()
        )),
    }
}
