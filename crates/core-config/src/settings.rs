//! Vault settings: the TOML file in `.app/` that travels with the notes.
//!
//! Every default follows Obsidian unless Margen's shell needs another value, so a vault without
//! a settings file looks like Obsidian with its default theme.

use serde::{Deserialize, Serialize};
use toml::Table;

use crate::error::{ConfigError, Result};
use crate::keys::{Keybindings, Platform};
use crate::reader;
use crate::theme::{DEFAULT_THEME, Theme};
use crate::vim::Vim;
use crate::warn::{Loaded, Warnings};

/// Most new cards a day a vault may ask for. A larger number is almost always a typo, and reading
/// it as "every card" would hide that.
const MAX_NEW_CARDS_PER_DAY: usize = 500;

/// The narrowest retention FSRS supports: below it every review is due almost at once.
const MIN_RETENTION: f64 = 0.70;

/// The widest retention FSRS supports: above it the schedule never settles.
const MAX_RETENTION: f64 = 0.99;

/// Which view a note opens in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// Raw Markdown.
    Source,
    /// Markdown with live preview, Obsidian's default editing view.
    #[default]
    Live,
    /// Rendered notes.
    Reading,
}

/// Whether the palette is dark, light, or follows the operating system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// The dark palette.
    #[default]
    Dark,
    /// The light palette.
    Light,
    /// The palette that matches the operating system.
    System,
}

/// How much of the interface animates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreference {
    /// Every animation the shell has.
    #[default]
    Full,
    /// Only transitions that explain where something went, such as a panel opening.
    Reduced,
    /// No animation: every change is instant.
    Off,
}

/// Where a note created without a target folder goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewNoteLocation {
    /// The vault root, Obsidian's default.
    #[default]
    Root,
    /// The folder of the note in the active tab.
    Current,
    /// The folder named by [`Files::new_note_folder`].
    Folder,
}

/// How the editor writes a link to another note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkFormat {
    /// `[[Note]]`, Obsidian's default.
    #[default]
    Wikilink,
    /// `[Note](Note.md)`.
    Markdown,
}

/// The language of the interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Follow the operating system's locale.
    #[default]
    Auto,
    /// English.
    En,
    /// Spanish.
    Es,
}

/// Settings that are not tied to one part of the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct General {
    /// The interface language.
    pub language: Language,
}

impl General {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "general");
        let general = Self {
            language: reader::take(
                warnings,
                "general",
                &mut table,
                "language",
                defaults.language,
            ),
        };
        reader::unknown(warnings, "general", &table);
        general
    }
}

/// Editor metrics and the default view.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Editor {
    /// Note text size in logical pixels.
    pub font_size: f32,
    /// Line height as a multiple of the font size. The default 1.6 gives 17 px text a 27 px line.
    pub line_height: f32,
    /// Widest a line of note text may get, in logical pixels.
    pub line_width: f32,
    /// Centers note text and limits it to [`Self::line_width`], as Obsidian does by default.
    pub readable_line_length: bool,
    /// The view a note opens in.
    pub view_mode: ViewMode,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            font_size: 17.0,
            line_height: 1.6,
            line_width: 760.0,
            readable_line_length: true,
            view_mode: ViewMode::Live,
        }
    }
}

impl Editor {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "editor");
        let editor = Self {
            font_size: reader::take_positive(
                warnings,
                "editor",
                &mut table,
                "font_size",
                defaults.font_size,
            ),
            line_height: reader::take_positive(
                warnings,
                "editor",
                &mut table,
                "line_height",
                defaults.line_height,
            ),
            line_width: reader::take_positive(
                warnings,
                "editor",
                &mut table,
                "line_width",
                defaults.line_width,
            ),
            readable_line_length: reader::take(
                warnings,
                "editor",
                &mut table,
                "readable_line_length",
                defaults.readable_line_length,
            ),
            view_mode: reader::take(
                warnings,
                "editor",
                &mut table,
                "view_mode",
                defaults.view_mode,
            ),
        };
        reader::unknown(warnings, "editor", &table);
        editor
    }
}

/// Daily notes: where today's note lives and what it starts with.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DailyNotes {
    /// Vault-relative folder for new daily notes. Empty means the vault root, as in Obsidian.
    pub folder: String,
    /// Date format for the file name, using Obsidian's moment tokens such as `YYYY-MM-DD`.
    pub date_format: String,
    /// Vault-relative template note inserted into a new daily note. Empty means no template.
    pub template: String,
}

impl Default for DailyNotes {
    fn default() -> Self {
        Self {
            folder: String::new(),
            date_format: "YYYY-MM-DD".to_owned(),
            template: String::new(),
        }
    }
}

impl DailyNotes {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "daily_notes");
        let daily_notes = Self {
            folder: reader::take(
                warnings,
                "daily_notes",
                &mut table,
                "folder",
                defaults.folder,
            ),
            date_format: reader::take(
                warnings,
                "daily_notes",
                &mut table,
                "date_format",
                defaults.date_format,
            ),
            template: reader::take(
                warnings,
                "daily_notes",
                &mut table,
                "template",
                defaults.template,
            ),
        };
        reader::unknown(warnings, "daily_notes", &table);
        daily_notes
    }
}

/// Files and links: where attachments go, where new notes go and how links are written.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Files {
    /// Vault-relative folder for pasted images and attachments. Empty means the vault root.
    pub attachment_folder: String,
    /// Where a note created without a target folder goes.
    pub new_note_location: NewNoteLocation,
    /// Vault-relative folder used when [`Self::new_note_location`] is `folder`.
    pub new_note_folder: String,
    /// How the editor writes links to other notes.
    pub link_format: LinkFormat,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            attachment_folder: String::new(),
            new_note_location: NewNoteLocation::Root,
            new_note_folder: String::new(),
            link_format: LinkFormat::Wikilink,
        }
    }
}

impl Files {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "files");
        let files = Self {
            attachment_folder: reader::take(
                warnings,
                "files",
                &mut table,
                "attachment_folder",
                defaults.attachment_folder,
            ),
            new_note_location: reader::take(
                warnings,
                "files",
                &mut table,
                "new_note_location",
                defaults.new_note_location,
            ),
            new_note_folder: reader::take(
                warnings,
                "files",
                &mut table,
                "new_note_folder",
                defaults.new_note_folder,
            ),
            link_format: reader::take(
                warnings,
                "files",
                &mut table,
                "link_format",
                defaults.link_format,
            ),
        };
        reader::unknown(warnings, "files", &table);
        files
    }
}

/// Study: the daily new-card limit and the FSRS retention targets.
///
/// Retention is the share of reviews the schedule aims to have you remember when a card comes
/// due. A higher target means shorter intervals and more reviews.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Study {
    /// New cards a review session introduces in one day, from 0 to 500.
    pub new_cards_per_day: usize,
    /// Desired retention for the schedule, from 0.70 to 0.99.
    pub desired_retention: f64,
    /// Retention for the final week before an exam, from 0.70 to 0.99. It is never applied below
    /// [`Self::desired_retention`].
    pub exam_retention: f64,
}

impl Default for Study {
    fn default() -> Self {
        Self {
            new_cards_per_day: 20,
            desired_retention: 0.90,
            exam_retention: 0.95,
        }
    }
}

impl Study {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "study");
        let study = Self {
            new_cards_per_day: new_cards_per_day(warnings, &mut table, defaults.new_cards_per_day),
            desired_retention: retention(
                warnings,
                &mut table,
                "desired_retention",
                defaults.desired_retention,
            ),
            exam_retention: retention(
                warnings,
                &mut table,
                "exam_retention",
                defaults.exam_retention,
            ),
        };
        reader::unknown(warnings, "study", &table);
        study
    }
}

/// A new-card count of at most [`MAX_NEW_CARDS_PER_DAY`]. A negative number is not a `usize`, so
/// serde reports it before the range check does.
fn new_cards_per_day(warnings: &mut Warnings, table: &mut Table, default: usize) -> usize {
    let value = reader::take(warnings, "study", table, "new_cards_per_day", default);
    if value <= MAX_NEW_CARDS_PER_DAY {
        value
    } else {
        warnings.invalid(
            "study.new_cards_per_day",
            format!("expected at most {MAX_NEW_CARDS_PER_DAY}, found {value}; using the default"),
        );
        default
    }
}

/// A retention within the range FSRS supports.
fn retention(warnings: &mut Warnings, table: &mut Table, key: &str, default: f64) -> f64 {
    let value = reader::take(warnings, "study", table, key, default);
    if value.is_finite() && (MIN_RETENTION..=MAX_RETENTION).contains(&value) {
        value
    } else {
        warnings.invalid(
            reader::path("study", key),
            format!(
                "expected a retention from {MIN_RETENTION} to {MAX_RETENTION}, found {value}; \
                 using the default"
            ),
        );
        default
    }
}

/// Theme, palette mode and fonts.
///
/// The note text size is [`Editor::font_size`]; the sizes here are for UI text and code.
/// [`Self::theme`] names a palette. The two built-in names, `obsidian-dark` and
/// `obsidian-light`, and an empty name let [`ThemeMode`] choose between the Obsidian palettes.
/// Other built-in names resolve directly. A name that is not built in refers to a custom file
/// the caller loads with
/// [`load_theme`](crate::load_theme), passing [`Self::builtin_theme`] as the fallback. A `base`
/// in the theme file wins over that fallback.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Appearance {
    /// Theme name. See the type documentation.
    pub theme: String,
    /// Dark, light, or the operating system's preference.
    pub mode: ThemeMode,
    /// UI font family. Empty means the platform UI font.
    pub ui_font: String,
    /// Note text font family. Empty means the UI font.
    pub text_font: String,
    /// Code font family. Empty means the platform monospace font.
    pub code_font: String,
    /// UI text size in logical pixels.
    pub ui_font_size: f32,
    /// Code text size in logical pixels.
    pub code_font_size: f32,
    /// How much the interface animates.
    pub motion: MotionPreference,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: DEFAULT_THEME.to_owned(),
            mode: ThemeMode::Dark,
            ui_font: String::new(),
            text_font: String::new(),
            code_font: String::new(),
            ui_font_size: 14.0,
            code_font_size: 14.5,
            motion: MotionPreference::Full,
        }
    }
}

impl Appearance {
    /// Whether the resolved built-in palette is dark.
    pub fn is_dark(&self, system_dark: bool) -> bool {
        self.builtin_theme(system_dark).is_dark()
    }

    /// Obsidian palette for the mode, also used as the fallback for custom themes.
    pub fn mode_theme_id(&self, system_dark: bool) -> &'static str {
        let dark = match self.mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => system_dark,
        };
        if dark {
            DEFAULT_THEME
        } else {
            "obsidian-light"
        }
    }

    /// The custom theme this configuration names, if it is not a built-in palette.
    ///
    /// The caller resolves the name, usually to a file in the vault, and passes the result of
    /// [`Self::builtin_theme`] as its base.
    pub fn custom_theme(&self) -> Option<&str> {
        if self.theme.is_empty() || Theme::builtin(&self.theme).is_some() {
            None
        } else {
            Some(&self.theme)
        }
    }

    /// The explicitly selected built-in palette, or the Obsidian palette for the mode.
    pub fn builtin_theme(&self, system_dark: bool) -> Theme {
        match self.theme.as_str() {
            DEFAULT_THEME | "obsidian-light" => None,
            id => Theme::builtin(id),
        }
        .unwrap_or_else(|| Theme::builtin(self.mode_theme_id(system_dark)).unwrap_or_default())
    }

    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "appearance");
        let appearance = Self {
            theme: reader::take(warnings, "appearance", &mut table, "theme", defaults.theme),
            mode: reader::take(warnings, "appearance", &mut table, "mode", defaults.mode),
            ui_font: reader::take(
                warnings,
                "appearance",
                &mut table,
                "ui_font",
                defaults.ui_font,
            ),
            text_font: reader::take(
                warnings,
                "appearance",
                &mut table,
                "text_font",
                defaults.text_font,
            ),
            code_font: reader::take(
                warnings,
                "appearance",
                &mut table,
                "code_font",
                defaults.code_font,
            ),
            ui_font_size: reader::take_positive(
                warnings,
                "appearance",
                &mut table,
                "ui_font_size",
                defaults.ui_font_size,
            ),
            code_font_size: reader::take_positive(
                warnings,
                "appearance",
                &mut table,
                "code_font_size",
                defaults.code_font_size,
            ),
            motion: reader::take(
                warnings,
                "appearance",
                &mut table,
                "motion",
                defaults.motion,
            ),
        };
        reader::unknown(warnings, "appearance", &table);
        appearance
    }
}

/// Whether the AI panel only answers (Ask) or may call tools over several steps (Agent).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// Answers from the visible context only.
    Ask,
    /// Multi-step tool use with read tools and reviewable proposals.
    #[default]
    Agent,
}

/// The study style the assistant follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiPedagogy {
    /// A helpful assistant.
    #[default]
    Standard,
    /// Progressive hints without giving the answer away.
    SocraticTutor,
    /// Checks the student's own explanation against the notes.
    Feynman,
    /// Exam practice with rubric-based grading.
    ExamCoach,
}

/// Where accepted AI flashcards go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlashcardTarget {
    /// One central note, `AI Flashcards.md`.
    #[default]
    CentralFile,
    /// The note the cards came from.
    CurrentNote,
}

/// Fewest and most agent steps a vault may ask for.
pub const AI_MIN_AGENT_STEPS: u8 = 1;
pub const AI_MAX_AGENT_STEPS: u8 = 16;

/// Optional AI preferences. Credentials are never part of vault settings: API keys and OAuth
/// tokens live in the device-local `ai-auth.toml`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ai {
    pub enabled: bool,
    pub model: String,
    /// `chatgpt`, `openai` (API key) or `ollama`.
    pub provider: String,
    pub mode: AiMode,
    pub pedagogy: AiPedagogy,
    /// Whether agent read tools may inspect the vault.
    pub allow_vault_reads: bool,
    /// Model requests per agent turn, within `1..=16`.
    pub max_agent_steps: u8,
    /// Custom endpoint for the `openai` or `ollama` provider. Empty means the default.
    pub base_url: String,
    pub flashcard_target: FlashcardTarget,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            provider: "chatgpt".into(),
            mode: AiMode::Agent,
            pedagogy: AiPedagogy::Standard,
            allow_vault_reads: true,
            max_agent_steps: 8,
            base_url: String::new(),
            flashcard_target: FlashcardTarget::CentralFile,
        }
    }
}

impl Ai {
    fn read(warnings: &mut Warnings, root: &mut Table) -> Self {
        let defaults = Self::default();
        let mut table = reader::table(warnings, "", root, "ai");
        let ai = Self {
            enabled: reader::take(warnings, "ai", &mut table, "enabled", defaults.enabled),
            model: reader::take(warnings, "ai", &mut table, "model", defaults.model),
            provider: reader::take(warnings, "ai", &mut table, "provider", defaults.provider),
            mode: reader::take(warnings, "ai", &mut table, "mode", defaults.mode),
            pedagogy: reader::take(warnings, "ai", &mut table, "pedagogy", defaults.pedagogy),
            allow_vault_reads: reader::take(
                warnings,
                "ai",
                &mut table,
                "allow_vault_reads",
                defaults.allow_vault_reads,
            ),
            max_agent_steps: max_agent_steps(warnings, &mut table, defaults.max_agent_steps),
            base_url: reader::take(warnings, "ai", &mut table, "base_url", defaults.base_url),
            flashcard_target: reader::take(
                warnings,
                "ai",
                &mut table,
                "flashcard_target",
                defaults.flashcard_target,
            ),
        };
        reader::unknown(warnings, "ai", &table);
        ai
    }
}

/// A step limit within `1..=16`. Out-of-range values are clamped with a warning.
fn max_agent_steps(warnings: &mut Warnings, table: &mut Table, default: u8) -> u8 {
    let value: i64 = reader::take(warnings, "ai", table, "max_agent_steps", i64::from(default));
    let clamped = value.clamp(i64::from(AI_MIN_AGENT_STEPS), i64::from(AI_MAX_AGENT_STEPS));
    if clamped != value {
        warnings.invalid(
            "ai.max_agent_steps",
            format!(
                "expected {AI_MIN_AGENT_STEPS} to {AI_MAX_AGENT_STEPS}, found {value}; using {clamped}"
            ),
        );
    }
    clamped as u8
}

/// Vault settings, read from `.app/settings.toml`.
///
/// [`Self::default`] already contains the default hotkeys. A file only overrides what it names,
/// so a settings file can stay short. Unknown keys and invalid values never fail the load: they
/// are collected in [`Loaded::warnings`] and the default stays in effect.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Settings {
    pub general: General,
    pub editor: Editor,
    pub vim: Vim,
    pub daily_notes: DailyNotes,
    pub files: Files,
    pub study: Study,
    pub ai: Ai,
    pub appearance: Appearance,
    /// Hotkeys as written, with `Mod` still symbolic.
    pub hotkeys: Keybindings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            general: General::default(),
            editor: Editor::default(),
            vim: Vim::default(),
            daily_notes: DailyNotes::default(),
            files: Files::default(),
            study: Study::default(),
            ai: Ai::default(),
            appearance: Appearance::default(),
            // `Keybindings::default()` is empty; the settings ship with Obsidian's shortcuts.
            hotkeys: Keybindings::defaults(),
        }
    }
}

impl Settings {
    /// Reads a settings file.
    ///
    /// `platform` only decides which hotkey conflicts are reported; the bindings themselves stay
    /// symbolic (`Mod`), so the same file works on every platform. A native app passes
    /// [`Platform::current`]; a `wasm32` build passes the browser's platform from its adapter.
    ///
    /// Missing file: the caller handles the I/O error and uses `Settings::default()`, or
    /// [`Loaded::new`] when it also wants an empty warning list. Text that is not TOML is the
    /// only failure.
    pub fn parse(source: &str, platform: Platform) -> Result<Loaded<Self>> {
        let mut root: Table =
            toml::from_str(source).map_err(|error| ConfigError::Parse(error.to_string()))?;
        let mut warnings = Warnings::default();

        let general = General::read(&mut warnings, &mut root);
        let editor = Editor::read(&mut warnings, &mut root);
        let vim = Vim::read(&mut warnings, &mut root);
        let daily_notes = DailyNotes::read(&mut warnings, &mut root);
        let files = Files::read(&mut warnings, &mut root);
        let study = Study::read(&mut warnings, &mut root);
        let ai = Ai::read(&mut warnings, &mut root);
        let appearance = Appearance::read(&mut warnings, &mut root);
        let mut hotkeys = Keybindings::defaults();
        hotkeys.overlay(Keybindings::read(&mut warnings, &mut root));
        reader::unknown(&mut warnings, "", &root);
        for conflict in hotkeys.conflicts(platform) {
            warnings.add(conflict.warning());
        }

        Ok(Loaded {
            value: Self {
                general,
                editor,
                vim,
                daily_notes,
                files,
                study,
                ai,
                appearance,
                hotkeys,
            },
            warnings: warnings.finish(),
        })
    }

    /// Writes the whole settings file, defaults included. Editing one value while keeping the
    /// user's comments is [`edit::set`](crate::edit::set).
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|error| ConfigError::Serialize(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::warn::{Loaded, WarningKind};

    fn settings(source: &str) -> Loaded<Settings> {
        Settings::parse(source, Platform::Other).expect("valid TOML")
    }

    #[test]
    fn motion_reads_every_preference() {
        for (text, expected) in [
            ("full", MotionPreference::Full),
            ("reduced", MotionPreference::Reduced),
            ("off", MotionPreference::Off),
        ] {
            let loaded = settings(&format!("[appearance]\nmotion = \"{text}\"\n"));
            assert_eq!(loaded.value.appearance.motion, expected, "{text}");
            assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
        }
    }

    #[test]
    fn a_missing_motion_key_is_full_and_warns_about_nothing() {
        let loaded = settings("[appearance]\nmode = \"light\"\n");
        assert_eq!(loaded.value.appearance.motion, MotionPreference::Full);
        assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
    }

    #[test]
    fn an_unknown_motion_value_falls_back_to_full_with_a_warning() {
        let loaded = settings("[appearance]\nmotion = \"sometimes\"\n");
        assert_eq!(loaded.value.appearance.motion, MotionPreference::Full);
        let warning = loaded
            .warnings
            .iter()
            .find(|warning| warning.key == "appearance.motion")
            .expect("the invalid value is reported");
        assert_eq!(warning.kind, WarningKind::InvalidValue);
    }
}
