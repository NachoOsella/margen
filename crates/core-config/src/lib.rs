//! Configuration for Margen: the TOML files that describe a vault and a device, the theme tokens
//! the shell paints with, and the hotkeys that run commands.
//!
//! Vault settings live in `.app/settings.toml` inside the vault and travel with it. Device
//! settings, such as the window size and the recent vaults, stay on the machine; the caller
//! chooses where that file lives. The crate does no I/O, so it builds for native and
//! `wasm32-unknown-unknown` alike.
//!
//! ```
//! use core_config::{KeySequence, Platform, Settings};
//!
//! let loaded = Settings::parse(
//!     r#"
//! [editor]
//! font_size = 18
//!
//! [hotkeys]
//! "switcher:open" = "Mod+Shift+K"
//! "#,
//!     Platform::Other,
//! )
//! .expect("valid TOML");
//!
//! assert_eq!(loaded.value.editor.font_size, 18.0);
//! assert_eq!(loaded.value.editor.line_width, 760.0);
//! assert_eq!(
//!     loaded.value.hotkeys.bindings_for("switcher:open"),
//!     [KeySequence::parse("Mod+Shift+K").unwrap()]
//! );
//! assert!(!loaded.has_warnings());
//! ```
//!
//! # Vault settings file
//!
//! ```toml
//! [general]
//! language = "auto"             # auto | en | es
//!
//! [editor]
//! font_size = 17.0              # note text, logical pixels
//! line_height = 1.6             # multiple of the font size
//! line_width = 760.0            # readable line length
//! readable_line_length = true
//! view_mode = "live"            # source | live | reading
//!
//! [vim]
//! enabled = false              # opt in to Vim input
//! escape_sequence = ""          # two printable ASCII keys, e.g. "jk", or empty
//!
//! [vim.normal]
//! "H" = "^"                     # optional Vim notation overrides
//!
//! [daily_notes]
//! folder = ""                   # empty means the vault root
//! date_format = "YYYY-MM-DD"    # moment tokens, as in Obsidian
//! template = ""                 # empty means no template
//!
//! [files]
//! attachment_folder = ""        # empty means the vault root
//! new_note_location = "root"    # root | current | folder
//! new_note_folder = ""
//! link_format = "wikilink"      # wikilink | markdown
//!
//! [study]
//! new_cards_per_day = 20        # 0 to 500
//! desired_retention = 0.90      # 0.70 to 0.99, the FSRS target for every day
//! exam_retention = 0.95         # 0.70 to 0.99, the target for an exam's final week
//!
//! [appearance]
//! theme = "obsidian-dark"
//! mode = "dark"                 # dark | light | system
//! ui_font = ""                  # empty means the platform font
//! text_font = ""
//! code_font = ""
//! ui_font_size = 14.0
//! code_font_size = 14.5
//! motion = "full"               # full | reduced | off
//!
//! [hotkeys]
//! "switcher:open" = "Mod+O"                         # one hotkey
//! "editor:demo" = ["Ctrl+K Ctrl+T", "Alt+D"]        # alternatives
//! "workspace:next-tab" = []                         # unbind a default
//! ```
//!
//! # Reading policy
//!
//! - A missing file means the defaults: the caller handles the I/O error and uses
//!   [`Settings::default`]. Text that is not TOML is the only failure.
//! - Unknown keys are ignored and reported as [`Warning`]s, so a file written by a newer version
//!   still opens. The file itself is never rewritten on load.
//! - An invalid value falls back to its default and is reported as a warning, so one typo never
//!   makes a vault unusable.
//! - Hotkey conflicts are detected after the file's bindings replace the defaults, for the
//!   [`Platform`] passed to [`Settings::parse`].
//!
//! # Writing policy
//!
//! [`edit::set`] and [`edit::remove`] change one value and keep the rest of the file, comments
//! and line endings included. [`Settings::to_toml`] and [`DeviceSettings::to_toml`] write a
//! complete file from the parsed values, which is what a first launch needs; they drop comments.
//! Hotkeys are written with `Mod` symbolic, never as the resolved Control or Command key, so a
//! settings file keeps working on another platform.
//!
//! # Defaults
//!
//! The defaults follow Obsidian's layout with a slightly larger scale: 17 px note text with a 1.6
//! line height, readable line length at 760 px, 14 px interface text, live preview, daily notes at the vault root with `YYYY-MM-DD`, new notes in the vault
//! root, wikilinks, Obsidian's dark palette and hotkeys such as `Mod+O` for the quick switcher.
//! Study starts at 20 new cards a day with a 90% retention target, raised to 95% in the final week
//! before an exam. `Mod` is Command on macOS and Control elsewhere. Themes, fonts and hotkeys are
//! configurable from files as the PRD requires. Every animation is on by default;
//! [`MotionPreference`] can reduce or turn them off. [`Keybindings::for_preset`] starts a new vault
//! from Obsidian's shortcuts, the default, or from [`HotkeyPreset::VsCode`].

mod ai_credentials;
mod credentials;
mod device;
pub mod edit;
mod error;
mod keys;
mod reader;
mod settings;
mod theme;
mod vim;
mod warn;

pub use ai_credentials::{AI_CREDENTIAL_FILENAME, AiCredential};
pub use credentials::{GITHUB_CREDENTIAL_PATH, GithubAuthKind, GithubCredential};
pub use device::{DeviceSettings, Sidebar, UI_ZOOM_MAX, UI_ZOOM_MIN, Window};
pub use edit::SettingValue;
pub use error::{ConfigError, Result};
pub use keys::commands;
pub use keys::{
    Chord, ChordError, Conflict, HotkeyPreset, Key, KeySequence, Keybindings, Modifiers, Platform,
};
pub use settings::{
    AI_MAX_AGENT_STEPS, AI_MIN_AGENT_STEPS, Ai, AiMode, AiPedagogy, Appearance, DailyNotes, Editor,
    Files, FlashcardTarget, General, Language, LinkFormat, MotionPreference, NewNoteLocation,
    Settings, Study, ThemeMode, ViewMode,
};
pub use theme::{
    ColorError, DEFAULT_THEME, MarkdownColors, Rgba, Theme, ThemePreset, load_theme,
    load_theme_with_base,
};
pub use vim::{
    VIM_MAX_ESCAPE_TIMEOUT_MS, VIM_MAX_HALF_PAGE_RATIO, VIM_MAX_SCROLL_STEP_LINES,
    VIM_MIN_ESCAPE_TIMEOUT_MS, VIM_MIN_HALF_PAGE_RATIO, VIM_MIN_SCROLL_STEP_LINES, Vim,
};
pub use warn::{Loaded, Warning, WarningKind};

/// Vault settings path, relative to the vault root. The file syncs with the notes.
pub const VAULT_SETTINGS_PATH: &str = ".app/settings.toml";
