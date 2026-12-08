//! The settings modal: Obsidian's pages over the vault's `.app/settings.toml`.
//!
//! The vault is the source of truth. `core-config` reads the file on the loader thread and each
//! change is queued for a writer thread, which re-reads the file, writes one key with
//! [`core_config::edit::set`] and saves it through the vault's atomic storage. Reading the file
//! again for every edit keeps comments and any change made outside the app, and no disk work
//! reaches the UI thread. The parsed settings in [`SettingsUi::config`] are what the next frame
//! paints, so a change applies without a restart or a reload.

mod ai;
pub(crate) mod controls;
mod fonts;
mod pages;
mod palette;
mod picker;
mod search;
pub mod study;
pub(crate) mod themes;
pub(crate) mod vim;

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use core_config::{
    KeySequence, SettingValue, Settings, Theme as Palette, ThemeMode, commands as command_ids,
};
use core_vault::{LocalFs, Storage, VaultPath};
use rune::{El, Key, KeyEvent, Mods, TextEdit, Tx, col, el, icon, row, spacer, text};

use crate::i18n::{self, Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::vault::{LoadedSettings, block_on};
use crate::widgets;
use crate::{State, pane_viewport};

/// The pages of the modal, in the order the nav lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Editor,
    Files,
    Appearance,
    Study,
    Ai,
    Vim,
    Hotkeys,
}

impl Page {
    pub const ALL: [Page; 8] = [
        Page::General,
        Page::Editor,
        Page::Files,
        Page::Appearance,
        Page::Hotkeys,
        Page::Study,
        Page::Ai,
        Page::Vim,
    ];

    const OPTIONS: [Page; 5] = [
        Page::General,
        Page::Editor,
        Page::Files,
        Page::Appearance,
        Page::Hotkeys,
    ];

    const FEATURES: [Page; 3] = [Page::Study, Page::Ai, Page::Vim];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => t(Msg::PageGeneral),
            Page::Editor => t(Msg::PageEditor),
            Page::Files => t(Msg::PageFiles),
            Page::Appearance => t(Msg::PageAppearance),
            Page::Study => t(Msg::PageStudy),
            Page::Ai => t(Msg::PageAi),
            Page::Vim => t(Msg::PageVim),
            Page::Hotkeys => t(Msg::PageHotkeys),
        }
    }

    fn subtitle(self) -> &'static str {
        t(match self {
            Self::General => Msg::SettingsGeneralSummary,
            Self::Editor => Msg::SettingsEditorSummary,
            Self::Files => Msg::SettingsFilesSummary,
            Self::Appearance => Msg::SettingsAppearanceSummary,
            Self::Study => Msg::SettingsStudySummary,
            Self::Ai => Msg::SettingsAiSummary,
            Self::Vim => Msg::SettingsVimSummary,
            Self::Hotkeys => Msg::SettingsHotkeysSummary,
        })
    }

    #[allow(dead_code)]
    fn icon(self) -> &'static rune::Icon {
        match self {
            Self::General => &icons::SETTINGS,
            Self::Editor => &icons::NEW_NOTE,
            Self::Files => &icons::FILES,
            Self::Appearance => &icons::PALETTE,
            Self::Study => &icons::BOOK_OPEN,
            Self::Ai => &icons::SPARKLE,
            Self::Vim => &icons::TERMINAL,
            Self::Hotkeys => &icons::KEYBOARD,
        }
    }

    /// The stable segment of the page's keys.
    pub fn key(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Editor => "editor",
            Page::Files => "files",
            Page::Appearance => "appearance",
            Page::Study => "study",
            Page::Ai => "ai",
            Page::Vim => "vim",
            Page::Hotkeys => "hotkeys",
        }
    }

    fn focus_key(self) -> String {
        format!("settings:nav:{}", self.key())
    }
}

/// The dropdown currently open, one per enum setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    NewNoteLocation,
    LinkFormat,
    Language,
    AiModel,
    AiProvider,
    AiMode,
    AiPedagogy,
    AiFlashcardTarget,
    Font(fonts::Target),
}

impl Menu {
    /// The trigger's key, which the menu also extends with `:menu` and `:option:<index>`.
    pub fn trigger(self) -> &'static str {
        match self {
            Menu::NewNoteLocation => "settings:dropdown:new-note-location",
            Menu::LinkFormat => "settings:dropdown:link-format",
            Menu::Language => "settings:dropdown:language",
            Menu::AiModel => "settings:dropdown:ai-model",
            Menu::AiProvider => "settings:dropdown:ai-provider",
            Menu::AiMode => "settings:dropdown:ai-mode",
            Menu::AiPedagogy => "settings:dropdown:ai-pedagogy",
            Menu::AiFlashcardTarget => "settings:dropdown:ai-flashcard-target",
            Menu::Font(target) => target.trigger(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Menu::NewNoteLocation => t(Msg::NewNoteLocation),
            Menu::LinkFormat => t(Msg::LinkFormat),
            Menu::Language => t(Msg::Language),
            Menu::AiModel => crate::ai::strings::Label::Model.text(),
            Menu::AiProvider => crate::ai::strings::Label::Provider.text(),
            Menu::AiMode => crate::ai::strings::Label::DefaultMode.text(),
            Menu::AiPedagogy => crate::ai::strings::Label::PedagogyLabel.text(),
            Menu::AiFlashcardTarget => crate::ai::strings::Label::FlashcardTarget.text(),
            Menu::Font(target) => target.label(),
        }
    }
}

/// One shortcut being rebound on the hotkeys page: the command, and the index of its shortcut
/// the recorded chord replaces (`None` appends a second shortcut).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyCapture {
    pub command: String,
    pub index: Option<usize>,
}

/// A command the app knows by name.
///
/// This is a stopgap until a shared `commands.rs` exists: the hotkeys page and a future command
/// palette then share one list, and the palette owns which of them have an action.
pub struct Command {
    pub id: &'static str,
    pub name: Msg,
}

const COMMANDS: &[Command] = &[
    Command {
        id: command_ids::SETTINGS,
        name: Msg::HotkeySettings,
    },
    Command {
        id: command_ids::QUICK_SWITCHER,
        name: Msg::HotkeySwitcher,
    },
    Command {
        id: command_ids::COMMAND_PALETTE,
        name: Msg::HotkeyPalette,
    },
    Command {
        id: command_ids::NEW_NOTE,
        name: Msg::HotkeyNewNote,
    },
    Command {
        id: command_ids::NEW_FOLDER,
        name: Msg::HotkeyNewFolder,
    },
    Command {
        id: command_ids::RENAME,
        name: Msg::HotkeyRename,
    },
    Command {
        id: command_ids::DELETE,
        name: Msg::HotkeyDelete,
    },
    Command {
        id: command_ids::OPEN_DAILY_NOTE,
        name: Msg::HotkeyDailyNote,
    },
    Command {
        id: command_ids::SEARCH,
        name: Msg::HotkeySearch,
    },
    Command {
        id: command_ids::TOGGLE_READING_VIEW,
        name: Msg::ToggleReadingView,
    },
    Command {
        id: command_ids::CLOSE_TAB,
        name: Msg::CloseCurrentTab,
    },
    Command {
        id: command_ids::NEXT_TAB,
        name: Msg::NextTab,
    },
    Command {
        id: command_ids::BACK,
        name: Msg::NavigateBack,
    },
    Command {
        id: command_ids::FORWARD,
        name: Msg::NavigateForward,
    },
    Command {
        id: command_ids::SPLIT_RIGHT,
        name: Msg::SplitRight,
    },
    Command {
        id: command_ids::FIND,
        name: Msg::FindCommand,
    },
    Command {
        id: command_ids::REPLACE,
        name: Msg::ReplaceCommand,
    },
    Command {
        id: command_ids::TOGGLE_VIM,
        name: Msg::ToggleVim,
    },
];

/// The commands this module knows, until a shared `commands.rs` owns the registry.
pub fn commands() -> &'static [Command] {
    COMMANDS
}

/// The settings screen's own state: whether it is open, which page and menu, the parsed settings,
/// and the writer that saves one key at a time.
pub struct SettingsUi {
    pub open: bool,
    pub page: Page,
    pub config: Settings,
    /// The global filter over every page, typed in the rail.
    pub search: TextEdit,
    /// Where focus lands once the page a search result names is painted.
    pending_focus: Option<String>,
    pub hotkey_filter: TextEdit,
    pub attachment_folder: TextEdit,
    pub new_note_folder: TextEdit,
    /// The API key being typed on the AI page. Cleared once saved; the stored key is never
    /// read back into the field.
    pub ai_api_key: TextEdit,
    pub ai_base_url: TextEdit,
    /// Whether the device-local credential file holds an API key, read once per vault on the
    /// AI page and updated by Save and Remove. `None` until checked.
    pub(crate) ai_key_saved: std::cell::Cell<Option<bool>>,
    /// The result of the last API key save or removal on the AI page.
    pub ai_key_notice: Option<String>,
    /// The result of the last local chat cleanup on the AI page.
    pub ai_sessions_notice: Option<String>,
    /// Settings → Vim's fields: the escape sequence and the mapping being added.
    pub vim: vim::VimForm,
    fonts: [TextEdit; 3],
    /// The family lists as the settings file has them, so a live preview is only written when
    /// the typed value really changed.
    fonts_saved: [String; 3],
    applied_font_slots: Option<(String, String)>,
    studio: palette::StudioDraft,
    themes: themes::Themes,
    pub(crate) open_menu: Option<Menu>,
    /// The command whose next chord the hotkeys page is recording, and which of its shortcuts
    /// the chord replaces.
    pub(crate) hotkey_capture: Option<HotkeyCapture>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    /// False when the file exists but could not be parsed at load; the writer then stays off
    /// until the file is fixed and the vault is opened again.
    writable: bool,
    previous_focus: Option<String>,
    saver: Option<Saver>,
    saves: Arc<Mutex<Vec<SaveResult>>>,
    waker: Arc<Mutex<Option<rune::Waker>>>,
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self::new()
    }
}

fn edit_of(value: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.replace_text(value);
    edit
}

impl SettingsUi {
    pub fn new() -> Self {
        let config = Settings::default();
        Self {
            open: false,
            page: Page::General,
            search: TextEdit::default(),
            pending_focus: None,
            hotkey_filter: TextEdit::default(),
            attachment_folder: edit_of(&config.files.attachment_folder),
            new_note_folder: edit_of(&config.files.new_note_folder),
            ai_api_key: TextEdit::default(),
            ai_base_url: edit_of(&config.ai.base_url),
            ai_key_saved: std::cell::Cell::new(None),
            ai_key_notice: None,
            ai_sessions_notice: None,
            vim: vim::VimForm::new(&config.vim),
            fonts: Default::default(),
            fonts_saved: Default::default(),
            applied_font_slots: None,
            studio: palette::StudioDraft::default(),
            themes: themes::Themes::new(),
            config,
            open_menu: None,
            hotkey_capture: None,
            error: None,
            warnings: Vec::new(),
            writable: true,
            previous_focus: None,
            saver: None,
            saves: Arc::new(Mutex::new(Vec::new())),
            waker: Arc::default(),
        }
    }

    /// Takes the settings the loader read. `root` is where edits are written; `None` keeps the
    /// screen read-only, which is what a headless run wants.
    pub fn adopt(&mut self, loaded: LoadedSettings, root: Option<PathBuf>) {
        self.config = loaded.config;
        self.writable = loaded.writable;
        self.warnings = loaded.warnings;
        self.error = loaded.error;
        self.search = TextEdit::default();
        self.attachment_folder = edit_of(&self.config.files.attachment_folder);
        self.new_note_folder = edit_of(&self.config.files.new_note_folder);
        self.ai_api_key = TextEdit::default();
        self.ai_base_url = edit_of(&self.config.ai.base_url);
        self.ai_key_saved.set(None);
        self.ai_key_notice = None;
        self.ai_sessions_notice = None;
        self.vim = vim::VimForm::new(&self.config.vim);
        self.fonts = [
            edit_of(&self.config.appearance.ui_font),
            edit_of(&self.config.appearance.text_font),
            edit_of(&self.config.appearance.code_font),
        ];
        self.fonts_saved = [
            self.config.appearance.ui_font.clone(),
            self.config.appearance.text_font.clone(),
            self.config.appearance.code_font.clone(),
        ];
        self.studio = palette::StudioDraft::default();
        self.themes = loaded.themes;
        self.saves = Arc::new(Mutex::new(Vec::new()));
        self.saver = root
            .and_then(|root| Saver::start(root, Arc::clone(&self.saves), Arc::clone(&self.waker)));
    }

    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    /// Applies a value to the frame without writing it, as a slider drag does between release.
    pub fn preview(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.config);
    }

    /// Queues one key of `.app/settings.toml` for the writer, which keeps the file's comments.
    pub fn persist(&mut self, path: &[&str], value: SettingValue) {
        if !self.writable {
            return;
        }
        let Some(saver) = &self.saver else {
            return;
        };
        let path: Vec<String> = path.iter().map(|segment| (*segment).to_owned()).collect();
        if !saver.send(SaveRequest::Setting(path, value)) {
            self.error = Some(t(Msg::SettingsWriterStopped).to_owned());
        }
    }

    /// Queues the removal of one key, so its default applies again.
    pub fn persist_remove(&mut self, path: &[&str]) {
        if !self.writable {
            return;
        }
        let Some(saver) = &self.saver else {
            return;
        };
        let path: Vec<String> = path.iter().map(|segment| (*segment).to_owned()).collect();
        if !saver.send(SaveRequest::Remove(path)) {
            self.error = Some(t(Msg::SettingsWriterStopped).to_owned());
        }
    }

    /// Takes the save results that arrived since the last frame. Returns whether anything
    /// changed that the shell should paint.
    /// Moves focus to the control a search result named, once its page is in the tree.
    pub(crate) fn set_pending_focus(&mut self, key: String) {
        self.pending_focus = Some(key);
    }

    pub(crate) fn take_pending_focus(&mut self) -> Option<String> {
        self.pending_focus.take()
    }

    pub fn drain(&mut self) -> bool {
        let results = std::mem::take(&mut *self.saves.lock().unwrap());
        let mut changed = false;
        for result in results {
            changed = true;
            match result {
                SaveResult::Setting(Err(error)) => {
                    self.error = Some(i18n::fill(Msg::SettingsSaveFailed, &error));
                }
                SaveResult::Setting(Ok(())) => {}
                SaveResult::Theme { id, saved, result } => {
                    if let Some(theme) = self.themes.get_mut(&id) {
                        theme.pending = false;
                    }
                    match (saved, result) {
                        (Some((draft, source)), Ok(())) => {
                            if let Some(theme) = self.themes.get_mut(&id) {
                                theme.saved(*draft, source);
                            }
                            if self.config.appearance.theme == id {
                                self.persist(&["appearance", "theme"], id.into());
                            }
                        }
                        (None, Ok(())) => self.remove_theme(&id),
                        (_, Err(error)) => {
                            self.error = Some(i18n::fill(Msg::ThemeWriteFailed, &error))
                        }
                    }
                }
            }
        }
        changed
    }

    fn remove_theme(&mut self, id: &str) {
        self.themes.remove(id);
        if self.config.appearance.theme == id {
            self.config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
            self.persist(&["appearance", "theme"], core_config::DEFAULT_THEME.into());
            self.studio.show_themes();
        }
    }

    /// Points Rune's sans and mono slots at the configured fonts and their fallback stacks, so
    /// text without a theme family (status bar, palette, rich-text mono spans) matches the rest.
    pub fn sync_font_slots(&mut self, tx: &mut Tx) {
        let appearance = &self.config.appearance;
        let sans = theme::interned_stack(&appearance.ui_font, theme::FontRole::Text).to_owned();
        let mono = theme::interned_stack(&appearance.code_font, theme::FontRole::Code).to_owned();
        if self
            .applied_font_slots
            .as_ref()
            .map(|(sans, mono)| (sans.as_str(), mono.as_str()))
            != Some((sans.as_str(), mono.as_str()))
        {
            tx.set_font_families(sans.clone(), mono.clone());
            self.applied_font_slots = Some((sans, mono));
        }
    }

    fn active_theme_id(&self, system_dark: bool) -> &str {
        let id = self.config.appearance.theme.as_str();
        if !matches!(id, "" | core_config::DEFAULT_THEME | "obsidian-light")
            && (Palette::builtin(id).is_some() || self.themes.contains_key(id))
        {
            id
        } else {
            self.config.appearance.mode_theme_id(system_dark)
        }
    }
}

enum SaveRequest {
    Setting(Vec<String>, SettingValue),
    Remove(Vec<String>),
    Theme {
        id: String,
        expected: Option<String>,
        draft: themes::Draft,
    },
    DeleteTheme {
        id: String,
        expected: String,
    },
}

enum SaveResult {
    Setting(Result<(), String>),
    Theme {
        id: String,
        /// The saved draft, boxed: a palette is wide, and this message crosses a channel.
        saved: Option<(Box<themes::Draft>, String)>,
        result: Result<(), String>,
    },
}

/// Writes the settings file on a task thread, one key at a time and in order.
struct Saver {
    requests: mpsc::Sender<SaveRequest>,
}

impl Saver {
    fn start(
        root: PathBuf,
        results: Arc<Mutex<Vec<SaveResult>>>,
        waker: Arc<Mutex<Option<rune::Waker>>>,
    ) -> Option<Self> {
        let (requests, incoming) = mpsc::channel::<SaveRequest>();
        let delivered = Arc::clone(&results);
        let served = rune::task::serve("margen-settings", incoming, move |request| {
            let result = match request {
                SaveRequest::Setting(path, value) => {
                    SaveResult::Setting(write_setting(&root, &path, Some(value)))
                }
                SaveRequest::Remove(path) => SaveResult::Setting(write_setting(&root, &path, None)),
                SaveRequest::Theme {
                    id,
                    expected,
                    draft,
                } => {
                    let source = draft.palette.to_toml(Some(&draft.base));
                    let result = themes::save(&root, &id, expected.as_deref(), &source);
                    SaveResult::Theme {
                        id,
                        saved: Some((Box::new(draft), source)),
                        result,
                    }
                }
                SaveRequest::DeleteTheme { id, expected } => {
                    let result = themes::delete(&root, &id, &expected);
                    SaveResult::Theme {
                        id,
                        saved: None,
                        result,
                    }
                }
            };
            delivered.lock().unwrap().push(result);
            let wake = waker.lock().unwrap().clone();
            if let Some(wake) = wake {
                wake();
            }
            ControlFlow::Continue(())
        });
        match served {
            Ok(()) => Some(Self { requests }),
            Err(error) => {
                results
                    .lock()
                    .unwrap()
                    .push(SaveResult::Setting(Err(error.to_string())));
                None
            }
        }
    }

    fn send(&self, request: SaveRequest) -> bool {
        self.requests.send(request).is_ok()
    }
}

/// Re-reads the file, replaces one key (or removes it, with `None`) and saves it atomically. A
/// file that is not TOML is reported instead of replaced, so editing settings never destroys a
/// file with a typo.
fn write_setting(root: &Path, path: &[String], value: Option<SettingValue>) -> Result<(), String> {
    let storage = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let target =
        VaultPath::new(core_config::VAULT_SETTINGS_PATH).expect("the settings path is valid");
    let source = match block_on(storage.read_to_string(&target)) {
        Ok(source) => source,
        Err(core_vault::VaultError::NotFound { .. }) => String::new(),
        Err(error) => return Err(format!("{}: {error}", target.as_str())),
    };
    let segments: Vec<&str> = path.iter().map(String::as_str).collect();
    let next = match value {
        Some(value) => core_config::edit::set(&source, &segments, value),
        None => core_config::edit::remove(&source, &segments),
    }
    .map_err(|error| format!("{}: {error}", target.as_str()))?;
    block_on(storage.write_atomic(&target, next.as_bytes()))
        .map_err(|error| format!("{}: {error}", target.as_str()))
}

impl State {
    pub fn vault_root(&self) -> &Path {
        &self.root
    }

    /// The tokens for the vault's current settings and the system's color scheme.
    pub fn theme(&self, system_dark: bool) -> Theme {
        let settings = &self.settings;
        if let Some(custom) = settings.themes.get(&settings.config.appearance.theme) {
            let mode_base = settings.config.appearance.mode_theme_id(system_dark);
            Theme::from_palette(&settings.config, custom.palette(mode_base))
        } else {
            Theme::from_config(&settings.config, system_dark)
        }
    }

    fn select_theme(&mut self, id: &str) {
        if self
            .settings
            .themes
            .get(id)
            .is_some_and(|theme| theme.source.is_none())
        {
            self.settings.config.appearance.theme = id.to_owned();
        } else {
            self.set_setting(&["appearance", "theme"], id.into(), |config| {
                config.appearance.theme = id.to_owned();
            });
        }
        if matches!(id, core_config::DEFAULT_THEME | "obsidian-light") {
            let mode = if id == "obsidian-light" {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            };
            self.set_color_mode(mode);
        }
        self.settings.studio.close_picker();
    }

    fn set_color_mode(&mut self, mode: ThemeMode) {
        if !matches!(
            self.settings.config.appearance.theme.as_str(),
            "" | core_config::DEFAULT_THEME | "obsidian-light"
        ) {
            self.set_setting(
                &["appearance", "theme"],
                core_config::DEFAULT_THEME.into(),
                |config| {
                    config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
                },
            );
        }
        let value = match mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
            ThemeMode::System => "system",
        };
        self.set_setting(&["appearance", "mode"], value.into(), |config| {
            config.appearance.mode = mode
        });
        self.settings.studio.show_themes();
    }

    /// Applies the user's animation intensity preference and saves it to `.app/settings.toml`.
    #[allow(dead_code, reason = "called by the Appearance settings control")]
    pub fn set_motion_preference(&mut self, pref: core_config::MotionPreference) {
        let value = match pref {
            core_config::MotionPreference::Full => "full",
            core_config::MotionPreference::Reduced => "reduced",
            core_config::MotionPreference::Off => "off",
        };
        self.set_setting(&["appearance", "motion"], value.into(), |config| {
            config.appearance.motion = pref;
        });
    }

    /// Replaces the vault's hotkeys with `preset` and persists them to `.app/settings.toml`.
    #[allow(dead_code, reason = "called by the Hotkeys preset control")]
    pub fn apply_hotkey_preset(&mut self, preset: core_config::HotkeyPreset) {
        let bindings = core_config::Keybindings::for_preset(preset);
        let mut commands: Vec<String> = self
            .settings
            .config
            .hotkeys
            .iter()
            .map(|(command, _)| command.to_owned())
            .collect();
        for (command, _) in bindings.iter() {
            if !commands.iter().any(|seen| seen == command) {
                commands.push(command.to_owned());
            }
        }
        self.settings.config.hotkeys = bindings.clone();
        self.settings.hotkey_capture = None;
        self.hotkeys.set_bindings(bindings.clone());
        for command in &commands {
            let written: Vec<String> = bindings
                .bindings_for(command)
                .iter()
                .map(ToString::to_string)
                .collect();
            self.settings
                .persist(&["hotkeys", command], SettingValue::Strings(written));
        }
    }

    /// Applies one setting and writes its single key. `change` updates the parsed settings the
    /// next frame paints; `path` and `value` are the same change as it appears in the file.
    pub fn set_setting(
        &mut self,
        path: &[&str],
        value: SettingValue,
        change: impl FnOnce(&mut Settings),
    ) {
        change(&mut self.settings.config);
        self.settings.persist(path, value);
    }

    /// Applies one setting to the frame without writing it, for live drags.
    pub fn preview_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        self.settings.preview(change);
    }

    /// Starts recording a chord for `command`, replacing the shortcut at `index` (`None` appends
    /// one). Escape or a second press on Change cancels.
    pub fn begin_hotkey_capture(&mut self, command: &str, index: Option<usize>, tx: &mut Tx) {
        if self
            .settings
            .hotkey_capture
            .as_ref()
            .is_some_and(|capture| capture.command == command && capture.index == index)
        {
            self.cancel_hotkey_capture(tx);
            return;
        }
        self.settings.open_menu = None;
        self.settings.hotkey_capture = Some(HotkeyCapture {
            command: command.to_owned(),
            index,
        });
        tx.focus("settings:hotkeys-page", true);
    }

    pub fn cancel_hotkey_capture(&mut self, tx: &mut Tx) {
        if let Some(capture) = self.settings.hotkey_capture.take() {
            tx.focus(format!("settings:hotkey:{}:key:0", capture.command), true);
        }
    }

    /// Records `chord` as the shortcut the capture is for. Returns false when no capture is
    /// active, so the shell can keep the key out of the rest of the app.
    pub fn record_hotkey(&mut self, chord: core_config::Chord) -> bool {
        let Some(capture) = self.settings.hotkey_capture.clone() else {
            return false;
        };
        let mut bindings = self.settings.config.hotkeys.clone();
        let mut sequences = bindings.bindings_for(&capture.command).to_vec();
        let recorded = KeySequence::new(vec![chord]);
        let Some(recorded) = recorded else {
            return true;
        };
        match capture.index {
            Some(index) if index < sequences.len() => sequences[index] = recorded,
            _ => sequences.push(recorded),
        }
        bindings.bind(capture.command.clone(), sequences);
        self.assign_hotkeys(bindings, &capture.command);
        self.settings.hotkey_capture = None;
        true
    }

    /// Removes every shortcut of `command`, or restores its defaults with `default` set.
    pub fn clear_hotkey(&mut self, command: &str) {
        let mut bindings = self.settings.config.hotkeys.clone();
        bindings.bind(command.to_owned(), Vec::new());
        self.assign_hotkeys(bindings, command);
    }

    pub fn restore_hotkey(&mut self, command: &str) {
        let defaults = core_config::Keybindings::defaults();
        let sequences = defaults.bindings_for(command).to_vec();
        let mut bindings = self.settings.config.hotkeys.clone();
        bindings.bind(command.to_owned(), sequences);
        self.assign_hotkeys(bindings, command);
    }

    pub fn restore_all_hotkeys(&mut self) {
        let defaults = core_config::Keybindings::defaults();
        for (command, sequences) in defaults.iter() {
            self.settings
                .config
                .hotkeys
                .bind(command.to_owned(), sequences.to_vec());
        }
        self.settings.hotkey_capture = None;
        self.hotkeys
            .set_bindings(self.settings.config.hotkeys.clone());
        for (command, sequences) in self.settings.config.hotkeys.clone().iter() {
            let written: Vec<String> = sequences.iter().map(ToString::to_string).collect();
            self.settings
                .persist(&["hotkeys", command], SettingValue::Strings(written));
        }
    }

    /// Puts a new binding map in the frame, writes the one command that changed, and repoints the
    /// shell's dispatcher so the shortcut works before the file round trip lands.
    fn assign_hotkeys(&mut self, bindings: core_config::Keybindings, command: &str) {
        self.settings.config.hotkeys = bindings;
        let written: Vec<String> = self
            .settings
            .config
            .hotkeys
            .bindings_for(command)
            .iter()
            .map(ToString::to_string)
            .collect();
        self.settings
            .persist(&["hotkeys", command], SettingValue::Strings(written));
        self.hotkeys
            .set_bindings(self.settings.config.hotkeys.clone());
    }

    pub fn open_settings(&mut self, tx: &mut Tx) {
        self.more_menu = None;
        if self.settings.open {
            return;
        }
        self.settings.open = true;
        self.settings.open_menu = None;
        self.settings.search = TextEdit::default();
        self.settings.pending_focus = None;
        self.settings.previous_focus = tx
            .focused()
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        let key = self.settings.page.focus_key();
        tx.focus(key, true);
    }

    pub fn close_settings(&mut self, tx: &mut Tx) {
        if !self.settings.open {
            return;
        }
        self.settings.open = false;
        self.settings.open_menu = None;
        self.settings.search = TextEdit::default();
        self.settings.pending_focus = None;
        self.settings.studio.close_picker();
        let target = self
            .settings
            .previous_focus
            .take()
            .unwrap_or_else(|| pane_viewport(self.active_pane));
        tx.focus(target, true);
    }

    pub fn select_page(&mut self, page: Page, tx: &mut Tx) {
        self.settings.page = page;
        if page == Page::Ai {
            self.ai_on_shown();
        }
        self.settings.open_menu = None;
        self.settings.search = TextEdit::default();
        self.settings.pending_focus = None;
        self.settings.studio.close_picker();
        let key = page.focus_key();
        tx.focus(key, true);
    }

    /// Moves the nav selection by `delta` pages, wrapping, as arrow keys do.
    pub fn step_page(&mut self, delta: isize, tx: &mut Tx) {
        let count = Page::ALL.len() as isize;
        let current = Page::ALL
            .iter()
            .position(|page| *page == self.settings.page)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(count) as usize;
        self.select_page(Page::ALL[next], tx);
    }
}

/// The whole modal layer: the scrim, the dialog and, while one is open, its anchored menu.
pub fn view(theme: &Theme, state: &State, system_dark: bool) -> El {
    let mut layer = col()
        .key("settings:overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(modal(theme, state, system_dark));
    if let Some(menu) = state.settings.open_menu {
        layer = layer.child(pages::menu(theme, state, menu));
    }
    if let Some(picker) = picker::view(theme, state, system_dark) {
        layer = layer.child(picker);
    }
    crate::motion::popover(layer, state)
}

fn modal(theme: &Theme, state: &State, system_dark: bool) -> El {
    let compact = state.window_width < 1024.0;
    col()
        .key("settings:modal")
        .role("dialog")
        .label(t(Msg::SettingsTitle))
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            state.close_settings(tx)
        })
        .w_frac(theme::SETTINGS_WIDTH_FRACTION)
        .min_w((state.window_width * 0.95).min(855.0))
        .max_w(theme::SETTINGS_MAX_WIDTH)
        .h_frac(theme::SETTINGS_HEIGHT_FRACTION)
        .max_h(theme::SETTINGS_MAX_HEIGHT)
        .radius(theme::SETTINGS_RADIUS)
        .clip_rounded(theme::SETTINGS_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(
            row()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(nav(theme, state, compact))
                .child(pages::content(theme, state, system_dark)),
        )
        .child(close_button(theme))
}

fn nav(theme: &Theme, state: &State, compact: bool) -> El {
    let searching = !state.settings.search.text.trim().is_empty();
    let rail_bg = if theme.dark {
        theme::hex("#181a1b")
    } else {
        theme.bg_secondary
    };
    let group_header = |label: &str, top_pad: f32| {
        el().w_full().px(10.0).pt(top_pad).pb(4.0).child(
            text(label.to_owned())
                .font(theme.ui_at(11.5, 600.0).lh(16.0))
                .color(theme.text_faint),
        )
    };
    let mut tabs = col()
        .key("settings:nav")
        .role("tablist")
        .label(t(Msg::SettingsSections))
        .focus_group()
        .w_full()
        .gap(2.0)
        .child(group_header(t(Msg::SettingsGroupOptions), 2.0));
    for page in Page::OPTIONS {
        tabs = tabs.child(nav_item(theme, state, page, searching));
    }
    tabs = tabs.child(group_header(t(Msg::SettingsGroupFeatures), 16.0));
    for page in Page::FEATURES {
        tabs = tabs.child(nav_item(theme, state, page, searching));
    }
    let mut field = el()
        .w_full()
        .child(
            controls::text_field(
                theme,
                "settings:search",
                t(Msg::SearchSettings),
                &state.settings.search,
                t(Msg::SearchSettings),
                true,
                |state| &mut state.settings.search,
                |_| {},
            )
            .h(30.0)
            .pl(28.0)
            .pr(if state.settings.search.text.is_empty() {
                10.0
            } else {
                30.0
            })
            .w_full(),
        )
        .child(
            icon(&icons::SEARCH, 13.0)
                .color(theme.text_faint)
                .pin(Some(9.0), Some(8.5), None, None)
                .a11y_hidden(),
        );
    if !state.settings.search.text.is_empty() {
        field = field.child(
            widgets::icon_button(
                theme,
                "settings:search-clear",
                t(Msg::ClearSearch),
                &icons::CLOSE,
            )
            .size(24.0, 24.0)
            .pin(None, Some(3.0), Some(3.0), None)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.settings.search.replace_text("");
                tx.focus("settings:search", true);
            }),
        );
    }
    let search = row()
        .key("settings:search-row")
        .w_full()
        .px(12.0)
        .pt(16.0)
        .pb(12.0)
        .items_center()
        .child(field);
    col()
        .key("settings:nav-rail")
        .w(if compact {
            theme::SETTINGS_NAV_COMPACT_WIDTH
        } else {
            theme::SETTINGS_NAV_WIDTH
        })
        .h_full()
        .min_h(0.0)
        .fill(rail_bg)
        .border_sides([0.0, 1.0, 0.0, 0.0], theme.border)
        .child(search)
        .child(tabs.px(10.0))
        .child(spacer())
        .child(nav_footer(theme, state))
        .on_key(|state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if event.mods != Mods::default() {
                return false;
            }
            let delta = match event.key {
                Key::Down => 1,
                Key::Up => -1,
                _ => return false,
            };
            state.step_page(delta, tx);
            true
        })
}

fn nav_item(theme: &Theme, state: &State, page: Page, searching: bool) -> El {
    // Obsidian's active settings tab: solid interactive-accent pill with dark high-contrast ink.
    let selected = !searching && state.settings.page == page;
    row()
        .key(page.focus_key())
        .role("tab")
        .label(page.title())
        .focusable(true)
        .focus_selected(selected)
        .controls(format!("settings:page:{}", page.key()))
        .w_full()
        .h(theme::SETTINGS_NAV_ITEM_HEIGHT)
        .px(10.0)
        .items_center()
        .radius(6.0)
        .fill(if selected {
            theme.accent
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(if selected {
            theme.accent_hover
        } else {
            theme.item_hover
        })
        .press_fill(if selected {
            theme.accent_press
        } else {
            theme.item_active
        })
        .press_scale(0.99)
        .focus_border(theme.text_faint)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.select_page(page, tx))
        .child(
            text(page.title())
                .font(theme.ui(if selected { 600.0 } else { 400.0 }))
                .color(if selected {
                    theme.on_accent
                } else {
                    theme.text_normal
                })
                .min_w(0.0)
                .truncate()
                .help(page.title()),
        )
}

fn nav_footer(theme: &Theme, state: &State) -> El {
    let name = state
        .vault_root()
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or_else(|| t(Msg::SettingsVault));
    col()
        .w_full()
        .gap(2.0)
        .px(18.0)
        .py(14.0)
        .child(
            text(name.to_owned())
                .font(theme.ui_at(11.5, 500.0).lh(15.0))
                .color(theme.text_muted)
                .truncate()
                .help(name),
        )
        .child(
            text(format!("Margen v{}", env!("CARGO_PKG_VERSION")))
                .font(theme.ui_at(11.0, 400.0).lh(15.0))
                .color(theme.text_faint)
                .truncate(),
        )
}

fn close_button(theme: &Theme) -> El {
    el().key("settings:close")
        .role("button")
        .label(t(Msg::CloseSettings))
        .focusable(true)
        .press_on_return()
        .pin(None, Some(10.0), Some(10.0), None)
        .size(28.0, 28.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(rune::Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.92)
        .focus_border(theme.accent)
        .cursor(rune::Cursor::Pointer)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_settings(tx))
        .child(icon(&icons::CLOSE, 16.0).color(theme.text_muted))
}

pub enum SettingsScene {
    Files,
    Appearance,
    Light,
    Gruvbox,
    Studio,
    Picker,
    Typography,
    Workspace,
}

pub fn scene(state: &mut State, scene: SettingsScene) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(crate::PITCH_NOTE);
    state.settings.open = !matches!(scene, SettingsScene::Workspace);
    state.settings.page = if matches!(scene, SettingsScene::Files) {
        Page::Files
    } else {
        Page::Appearance
    };
    match scene {
        SettingsScene::Files | SettingsScene::Appearance => {}
        SettingsScene::Light => {
            state.settings.config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
            state.settings.config.appearance.mode = ThemeMode::Light;
        }
        SettingsScene::Gruvbox
        | SettingsScene::Studio
        | SettingsScene::Picker
        | SettingsScene::Workspace => {
            let base = "gruvbox-material-dark-hard";
            state.settings.config.appearance.theme = base.to_owned();
            if matches!(scene, SettingsScene::Studio | SettingsScene::Picker) {
                let mut palette = Palette::builtin(base).unwrap();
                palette.accent = core_config::Rgba::rgb(0xd7, 0x83, 0x71);
                let accent = palette.accent;
                state.settings.themes.insert(
                    "field-notes".to_owned(),
                    themes::CustomTheme::new(themes::Draft {
                        palette,
                        base: base.to_owned(),
                    }),
                );
                state.settings.config.appearance.theme = "field-notes".to_owned();
                state.settings.studio.section = palette::Section::Studio;
                if matches!(scene, SettingsScene::Picker) {
                    picker::Picker::open(state, &mut Tx::default(), "accent", accent);
                }
            }
        }
        SettingsScene::Typography => {
            state.settings.studio.section = palette::Section::Typography;
            state.settings.config.appearance.text_font = "DejaVu Serif, Georgia, serif".to_owned();
            state.settings.config.appearance.code_font = "JetBrains Mono".to_owned();
            state.settings.fonts[1] = edit_of(&state.settings.config.appearance.text_font);
            state.settings.fonts[2] = edit_of(&state.settings.config.appearance.code_font);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use core_config::{KeySequence, ThemeMode};
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;

    fn sample_root() -> PathBuf {
        crate::fixture::root()
    }

    fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
        let mut rt = Runtime::new(state, crate::view, size, Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn shell() -> Runtime<State> {
        let mut state = State::open(vec![sample_root()], true);
        let _ = state.open_sync(crate::PITCH_NOTE);
        runtime(state, (1500.0, 844.0))
    }

    fn press(rt: &mut Runtime<State>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }

    fn command(rt: &mut Runtime<State>, character: char) {
        rt.key(KeyEvent {
            key: Key::Command(character),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    /// Rune springs color and layout changes, so a check of either waits for the change to settle.
    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..90 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn fill(rt: &Runtime<State>, key: &str) -> rune::Color {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is laid out"))
            .fill
    }

    /// The families of a theme font list, in resolution order.
    fn stack_members(family: rune::Family) -> Vec<String> {
        let rune::Family::Named(list) = family else {
            return vec![format!("{family:?}")];
        };
        list.split(',')
            .map(|name| name.trim().trim_matches('"').replace('\\', ""))
            .collect()
    }

    fn stack_head(family: rune::Family) -> String {
        stack_members(family).first().cloned().unwrap_or_default()
    }

    fn temp_vault(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is after 1970")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "margen-settings-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join(".app")).expect("the temporary vault folder");
        std::fs::write(root.join("Welcome.md"), "# Welcome\n").expect("a note");
        root
    }

    #[test]
    fn the_gear_opens_the_modal_and_escape_restores_focus() {
        let mut rt = shell();
        assert!(
            rt.state.settings.saver.is_none(),
            "headless runs never write"
        );
        click(&mut rt, "settings");
        assert!(rt.state.settings.open);
        assert!(rt.find("settings:modal").is_some());
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:nav:general"),
            "the selected section takes focus"
        );
        assert!(
            rt.find("settings:search").is_some(),
            "the rail holds the global settings search"
        );
        assert!(
            texts(&rt).iter().any(|text| text == "Options")
                && texts(&rt).iter().any(|text| text == "Core features"),
            "the rail groups tabs under Obsidian-style headings"
        );

        press(&mut rt, Key::Escape);
        assert!(!rt.state.settings.open);
        assert!(rt.find("settings:modal").is_none());
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings"),
            "focus returns to the gear"
        );

        click(&mut rt, "settings");
        assert!(rt.state.settings.open);
        click(&mut rt, "settings:close");
        assert!(!rt.state.settings.open);
        assert_eq!(rt.presented_focus_key(), Some("settings"));
    }

    #[test]
    fn mod_comma_opens_the_settings() {
        let mut rt = shell();
        command(&mut rt, ',');
        assert!(rt.state.settings.open);
        assert!(rt.find("settings:modal").is_some());
    }

    #[test]
    fn the_modal_is_centered_at_obsidians_size_with_a_quiet_nav_rail() {
        let mut rt = shell();
        click(&mut rt, "settings");
        let (modal, _) = rt.presented("settings:modal").expect("the modal");
        assert!((modal[2] - 1000.0).abs() < 1.0, "capped width: {modal:?}");
        assert!((modal[3] - 717.0).abs() < 1.5, "85% height: {modal:?}");
        assert!((modal[0] - 250.0).abs() < 1.0, "centered: {modal:?}");
        assert!(
            (modal[1] - (844.0 - modal[3]) / 2.0).abs() < 1.0,
            "centered: {modal:?}"
        );
        let (nav, _) = rt.presented("settings:nav-rail").expect("the nav rail");
        assert_eq!(nav[2], theme::SETTINGS_NAV_WIDTH);
        assert_eq!(nav[1], modal[1]);
        assert_eq!(nav[3], modal[3]);
        let (close, _) = rt.presented("settings:close").expect("the close button");
        assert!(
            close[0] > modal[0] + modal[2] - 40.0 && close[1] < modal[1] + 24.0,
            "the close button sits top right: {close:?}"
        );
    }

    #[test]
    fn nav_arrow_keys_switch_pages_and_focus() {
        let mut rt = shell();
        click(&mut rt, "settings");
        assert_eq!(rt.state.settings.page, Page::General);
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.settings.page, Page::Editor);
        assert_eq!(rt.presented_focus_key(), Some("settings:nav:editor"));
        assert!(rt.find("settings:page:editor").is_some());
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.settings.page, Page::Files);
        assert!(rt.find("settings:page:files").is_some());
        press(&mut rt, Key::Up);
        assert_eq!(rt.state.settings.page, Page::Editor);
    }

    #[test]
    fn editor_settings_apply_to_the_note_immediately() {
        let mut rt = shell();
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:editor");
        let (readable, _) = rt.presented("pane:0:note-content").expect("the note");
        let line_width = core_config::Editor::default().line_width;
        assert!(
            (readable[2] - line_width).abs() < 1.0,
            "readable line length caps the note: {readable:?}"
        );

        // Dragging the line width previews a new value and commits on release.
        let (x, y) = rt.find("settings:slider:line-width").expect("the slider");
        rt.pointer_down(x + 20.0, y);
        rt.pointer_move(x + 80.0, y);
        rt.pointer_up(x + 80.0, y);
        rt.frame(0.0);
        let dragged = rt.state.settings.config.editor.line_width;
        assert!(
            (400.0..=1200.0).contains(&dragged) && dragged != line_width,
            "the drag sets a step on the track: {dragged}"
        );

        rt.update(|_, tx| tx.focus("settings:slider:font-size", true));
        rt.frame(0.0);
        press(&mut rt, Key::Right);
        let raised = core_config::Editor::default().font_size + 1.0;
        assert_eq!(rt.state.settings.config.editor.font_size, raised);
        let paragraph = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains("For three years"))
            })
            .expect("the pitch body");
        assert_eq!(
            paragraph.text_style.expect("body style").size,
            raised,
            "the note repaints at the new size"
        );

        // The switch flips with the keyboard too.
        rt.update(|_, tx| tx.focus("settings:toggle:readable-line-length", true));
        rt.frame(0.0);
        press(&mut rt, Key::Text(" ".to_owned()));
        assert!(!rt.state.settings.config.editor.readable_line_length);
        settle(&mut rt);
        let (wide, _) = rt.presented("pane:0:note-content").expect("the note");
        assert!(wide[2] > 900.0, "the note fills the pane: {wide:?}");
        let line_width = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("settings:slider:line-width"))
            .expect("the line width slider");
        assert!(
            !line_width.focusable,
            "line width waits for readable line length"
        );
    }

    #[test]
    fn the_mode_segments_switch_palette_with_the_keyboard() {
        let mut rt = shell();
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:appearance");
        // The mode only applies to the Obsidian palettes, so it appears once one is selected.
        click(&mut rt, "settings:preset:obsidian-dark");
        assert_eq!(rt.state.settings.config.appearance.mode, ThemeMode::Dark);
        assert!(rt.find("settings:mode:dark").is_some());
        rt.update(|_, tx| tx.focus("settings:mode:dark", true));
        rt.frame(0.0);
        press(&mut rt, Key::Right);
        assert_eq!(rt.state.settings.config.appearance.mode, ThemeMode::Light);
        assert_eq!(rt.presented_focus_key(), Some("settings:mode:light"));
        settle(&mut rt);

        let theme = rt.state.theme(true);
        assert!(!theme.dark);
        assert_eq!(
            fill(&rt, "settings:modal"),
            rune::color::hex("#ffffff").unwrap(),
            "Obsidian's light surface"
        );
        assert_eq!(
            fill(&rt, "settings:nav-rail"),
            rune::color::hex("#f6f6f6").unwrap(),
            "Obsidian's light sidebar"
        );

        click(&mut rt, "settings:nav:general");
        click(&mut rt, "settings:dropdown:language");
        assert!(rt.find("settings:dropdown:language:menu").is_some());
        press(&mut rt, Key::Escape);
        assert!(rt.find("settings:dropdown:language:menu").is_none());
        assert!(
            rt.state.settings.open,
            "Escape closes the dropdown before the modal"
        );
        assert_eq!(rt.presented_focus_key(), Some("settings:dropdown:language"));
    }

    fn appearance(tag: &str) -> (PathBuf, Runtime<State>) {
        let root = temp_vault(tag);
        let mut rt = runtime(
            State::open_with(vec![root.clone()], true, true),
            (1500.0, 844.0),
        );
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:appearance");
        (root, rt)
    }

    fn wait_for(rt: &mut Runtime<State>, condition: impl Fn(&State) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            rt.frame(1.0 / 60.0);
            if condition(&rt.state) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the worker did not finish: {:?}", rt.state.settings.error);
    }

    fn settings_on_disk(root: &Path) -> Option<Settings> {
        let source = std::fs::read_to_string(root.join(core_config::VAULT_SETTINGS_PATH)).ok()?;
        Settings::parse(&source, core_config::Platform::current())
            .ok()
            .map(|loaded| loaded.value)
    }

    #[test]
    fn gruvbox_card_applies_live_and_reopens_from_vault_settings() {
        let (root, mut rt) = appearance("gruvbox");
        click(&mut rt, "settings:mode:light");
        click(&mut rt, "settings:preset:gruvbox-material-dark-hard");
        let live = rt.state.theme(false);
        assert!(live.dark);
        assert_eq!(live.bg_primary.hex(), "#1d2021ff");
        assert_eq!(live.link.hex(), "#7daea3ff");
        wait_for(&mut rt, |_| {
            settings_on_disk(&root)
                .is_some_and(|s| s.appearance.theme == "gruvbox-material-dark-hard")
        });
        let reopened = State::open(vec![root.clone()], true);
        assert_eq!(reopened.theme(false).accent, live.accent);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn custom_palette_previews_pointer_and_hex_edits_then_saves_and_trashes() {
        let (root, mut rt) = appearance("palette");
        click(&mut rt, "settings:preset:gruvbox-material-dark-hard");
        click(&mut rt, "settings:theme:create");
        click(&mut rt, "settings:theme:name");
        press(&mut rt, Key::Text("field-notes".to_owned()));
        press(&mut rt, Key::Enter);
        let file = root.join(".app/themes/field-notes.toml");
        assert_eq!(rt.state.settings.config.appearance.theme, "field-notes");
        assert!(!file.exists());
        click(&mut rt, "settings:token:accent");
        let original = rt.state.theme(true).accent;
        let (x, y) = rt.find("settings:picker:sv").expect("the SV plane");
        rt.pointer_down(x, y);
        rt.pointer_move(x + 28.0, y - 30.0);
        rt.pointer_up(x + 28.0, y - 30.0);
        rt.frame(0.0);
        let dragged = rt.state.theme(true).accent;
        assert_ne!(dragged, original);
        click(&mut rt, "settings:picker:hue");
        assert_ne!(rt.state.theme(true).accent, dragged);
        click(&mut rt, "settings:picker:hex");
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("#oops".to_owned()));
        assert!(texts(&rt).iter().any(|text| text.contains("#rrggbb or")));
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("#7daea3".to_owned()));
        assert_eq!(rt.state.theme(true).accent.hex(), "#7daea3ff");
        click(&mut rt, "settings:picker:reset");
        assert_eq!(rt.state.theme(true).accent, original);
        click(&mut rt, "settings:picker:swatch:#a9b665");
        assert_eq!(rt.state.theme(true).accent.hex(), "#a9b665ff");
        press(&mut rt, Key::Escape);
        assert!(rt.state.settings.open);
        assert_eq!(rt.presented_focus_key(), Some("settings:token:accent"));
        click(&mut rt, "settings:theme:save");
        wait_for(&mut rt, |_| {
            settings_on_disk(&root).is_some_and(|s| s.appearance.theme == "field-notes")
        });
        let source = std::fs::read_to_string(&file).unwrap();
        assert!(
            source.contains("base = \"gruvbox-material-dark-hard\""),
            "{source}"
        );
        let reopened = State::open(vec![root.clone()], true);
        assert_eq!(reopened.theme(false).accent.hex(), "#a9b665ff");

        click(&mut rt, "settings:theme:back");
        click(&mut rt, "settings:theme:duplicate");
        click(&mut rt, "settings:theme:name");
        press(&mut rt, Key::Text("field-notes-copy".to_owned()));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.theme(true).accent.hex(), "#a9b665ff");
        assert!(!root.join(".app/themes/field-notes-copy.toml").exists());
        click(&mut rt, "settings:theme:back");
        click(&mut rt, "settings:preset:field-notes");
        click(&mut rt, "settings:theme:edit");
        click(&mut rt, "settings:theme:reset-all");
        assert_eq!(rt.state.theme(true).accent, original);
        click(&mut rt, "settings:theme:delete");
        click(&mut rt, "settings:theme:confirm-delete");
        wait_for(&mut rt, |_| {
            !file.exists()
                && settings_on_disk(&root)
                    .is_some_and(|s| s.appearance.theme == core_config::DEFAULT_THEME)
        });
        assert!(root.join(".trash").is_dir());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_markdown_role_edits_in_its_own_tab_and_saves_only_what_changed() {
        let (root, mut rt) = appearance("markdown-roles");
        click(&mut rt, "settings:preset:gruvbox-material-dark-hard");
        click(&mut rt, "settings:theme:create");
        click(&mut rt, "settings:theme:name");
        press(&mut rt, Key::Text("role-notes".to_owned()));
        press(&mut rt, Key::Enter);
        let file = root.join(".app/themes/role-notes.toml");
        // The role list is its own tab, so a heading hue is never mistaken for the accent.
        assert!(!rt.state.settings.studio.markdown);
        click(&mut rt, "settings:theme:scope-markdown");
        assert!(rt.state.settings.studio.markdown);
        click(&mut rt, "settings:token:markdown.h1");
        click(&mut rt, "settings:picker:hex");
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("#ff8800".to_owned()));
        assert_eq!(rt.state.theme(true).md.headings[0].hex(), "#ff8800ff");
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("settings:token:markdown.h1"));
        click(&mut rt, "settings:theme:scope-interface");
        assert!(!rt.state.settings.studio.markdown);
        click(&mut rt, "settings:theme:save");
        // The writer records `appearance.theme` after the theme file lands, so a reopen before
        // that write still resolves the base preset.
        wait_for(&mut rt, |_| {
            file.exists()
                && settings_on_disk(&root)
                    .is_some_and(|settings| settings.appearance.theme == "role-notes")
        });
        let source = std::fs::read_to_string(&file).unwrap();
        assert!(
            source.contains("base = \"gruvbox-material-dark-hard\""),
            "{source}"
        );
        assert!(source.contains("h1 = \"#ff8800\""), "{source}");
        assert!(
            !source.contains("h2 ="),
            "only the edited role is written: {source}"
        );
        // The saved role is the one the reading view draws after a reopen; the rest still
        // follow the preset.
        let reopened = State::open(vec![root.clone()], true);
        let theme = reopened.theme(false);
        assert_eq!(theme.md.headings[0].hex(), "#ff8800ff");
        assert_eq!(
            theme.md.headings[1].hex(),
            rt.state.theme(true).md.headings[1].hex()
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn theme_writes_preserve_conflicting_edits() {
        let root = temp_vault("palette-conflict");
        let original = Palette::obsidian_dark().to_toml(Some(core_config::DEFAULT_THEME));
        themes::save(&root, "field-notes", None, &original).unwrap();
        let path = root.join(".app/themes/field-notes.toml");
        let external = format!("# Edited outside Margen\n{original}");
        std::fs::write(&path, &external).unwrap();
        assert!(themes::save(&root, "field-notes", None, &original).is_err());
        assert!(themes::save(&root, "field-notes", Some(&original), &original).is_err());
        assert!(themes::delete(&root, "field-notes", &original).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), external);
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn theme_discovery_and_writes_refuse_a_symlinked_theme_directory() {
        let root = temp_vault("palette-symlink");
        let other = temp_vault("palette-outside");
        let directory = other.join(".app");
        let source = Palette::obsidian_dark().to_toml(Some(core_config::DEFAULT_THEME));
        std::fs::write(directory.join("outside.toml"), &source).unwrap();
        std::os::unix::fs::symlink(&directory, root.join(".app/themes")).unwrap();
        assert!(
            themes::discover(&LocalFs::open(&root).unwrap())
                .0
                .is_empty()
        );
        assert!(themes::save(&root, "outside", Some(&source), &source).is_err());
        assert!(themes::save(&root, "new", None, &source).is_err());
        assert!(themes::delete(&root, "outside", &source).is_err());
        assert_eq!(
            std::fs::read_to_string(directory.join("outside.toml")).unwrap(),
            source
        );
        assert!(!directory.join("new.toml").exists());
        std::fs::remove_dir_all(root).ok();
        std::fs::remove_dir_all(other).ok();
    }

    #[test]
    fn typography_selects_presets_and_custom_lists_in_the_live_styles() {
        let (root, mut rt) = appearance("fonts");
        click(&mut rt, "settings:typography");
        for key in ["ui-font", "text-font", "code-font"] {
            click(&mut rt, &format!("settings:dropdown:{key}"));
            press(&mut rt, Key::Down);
            press(&mut rt, Key::Enter);
        }
        assert_eq!(stack_head(rt.state.theme(true).ui(400.0).family), "Inter");
        assert_eq!(stack_head(rt.state.theme(true).heading(1).family), "Inter");
        assert!(
            stack_members(rt.state.theme(true).ui(400.0).family).contains(&"Noto Sans".to_owned())
        );
        assert!(
            stack_members(rt.state.theme(true).code().family)
                .starts_with(&["JetBrains Mono".to_owned()]),
            "a code font resolves to its own stack, not the generic mono slot"
        );
        assert!(
            rt.state
                .settings
                .applied_font_slots
                .as_ref()
                .is_some_and(|(sans, mono)| sans.starts_with("\"Inter\"")
                    && mono.starts_with("\"JetBrains Mono\""))
        );
        click(&mut rt, "settings:font:text_font");
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("Georgia, serif".to_owned()));
        press(&mut rt, Key::Enter);
        let note = stack_members(rt.state.theme(true).note(400.0).family);
        assert_eq!(note.first().map(String::as_str), Some("Georgia"));
        assert_eq!(note.get(1).map(String::as_str), Some("serif"));
        rt.update(|_, tx| tx.focus("settings:slider:code-font-size", true));
        rt.frame(0.0);
        press(&mut rt, Key::Right);
        let code = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("settings:font-specimen:code"))
            .unwrap()
            .text_style
            .unwrap();
        let raised = rt.state.settings.config.appearance.code_font_size;
        assert!(raised > core_config::Appearance::default().code_font_size);
        assert_eq!(code.size, raised);
        wait_for(&mut rt, |_| {
            settings_on_disk(&root).is_some_and(|s| s.appearance.code_font_size == raised)
        });
        let loaded = settings_on_disk(&root).unwrap();
        assert_eq!(loaded.appearance.ui_font, "Inter");
        assert_eq!(loaded.appearance.text_font, "Georgia, serif");
        assert_eq!(loaded.appearance.code_font, "JetBrains Mono");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn hotkeys_list_bindings_show_conflicts_and_filter() {
        let mut rt = shell();
        rt.update(|state, tx| {
            state.settings.config.hotkeys.bind(
                "switcher:open",
                vec![KeySequence::parse("Mod+P").expect("a valid hotkey")],
            );
            state.settings.page = Page::Hotkeys;
            state.open_settings(tx);
        });
        rt.frame(0.0);
        assert!(rt.find("settings:hotkey-conflicts").is_some());
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("conflicting hotkey")),
            "the conflict count is shown"
        );
        assert!(rt.find("settings:hotkey:switcher:open:key:0").is_some());
        assert!(rt.find("settings:row:workspace:split-vertical").is_some());

        click(&mut rt, "settings:hotkeys-search");
        for character in "split".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        assert_eq!(rt.state.settings.hotkey_filter.text, "split");
        assert!(rt.find("settings:row:workspace:split-vertical").is_some());
        assert!(
            rt.find("settings:row:app:open-settings").is_none(),
            "the filter hides the other commands"
        );
    }

    #[test]
    fn a_shortcut_can_be_rebound_cleared_and_restored_from_the_hotkeys_page() {
        let root = temp_vault("rebind");
        let mut rt = runtime(
            State::open_with(vec![root.clone()], true, true),
            (1500.0, 844.0),
        );
        rt.update(|state, tx| {
            state.settings.page = Page::Hotkeys;
            state.open_settings(tx);
        });
        rt.frame(0.0);
        assert!(
            rt.find("settings:hotkey:switcher:open:key:0").is_some(),
            "the shortcut cap is the change control"
        );
        assert!(
            rt.find("settings:hotkey-rebind:switcher:open").is_none(),
            "the row carries no separate change button"
        );
        assert!(
            rt.find("settings:hotkey-clear:switcher:open").is_none(),
            "a stock shortcut keeps its row quiet"
        );

        // Clicking a cap records the next chord for that shortcut.
        click(&mut rt, "settings:hotkey:switcher:open:key:0");
        assert!(rt.find("settings:hotkey-recording").is_some());
        press(&mut rt, Key::Text("j".to_owned()));
        let bindings = rt
            .state
            .settings
            .config
            .hotkeys
            .bindings_for("switcher:open")
            .to_vec();
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].to_string(), "J");
        assert!(
            rt.find("settings:hotkey-recording").is_none(),
            "the recording banner clears once a chord lands"
        );
        assert!(
            rt.find("settings:hotkey-clear:switcher:open").is_some()
                && rt.find("settings:hotkey-reset:switcher:open").is_some(),
            "a changed command offers to clear and restore it"
        );
        assert_eq!(
            rt.state.hotkeys.bindings().bindings_for("switcher:open")[0].to_string(),
            "J",
            "the dispatcher follows the new binding before the file round trip"
        );
        wait_for(&mut rt, |_| {
            settings_on_disk(&root).is_some_and(|s| {
                s.hotkeys
                    .bindings_for("switcher:open")
                    .iter()
                    .any(|sequence| sequence.to_string() == "J")
            })
        });

        // Clicking the row also records, and Escape cancels without touching the binding.
        click(&mut rt, "settings:row:switcher:open");
        assert!(rt.find("settings:hotkey-recording").is_some());
        press(&mut rt, Key::Escape);
        assert!(rt.find("settings:hotkey-recording").is_none());
        assert_eq!(
            rt.state
                .settings
                .config
                .hotkeys
                .bindings_for("switcher:open")[0]
                .to_string(),
            "J"
        );

        // Clearing unbinds, and restoring puts the default back.
        click(&mut rt, "settings:hotkey-clear:switcher:open");
        assert!(
            rt.state
                .settings
                .config
                .hotkeys
                .bindings_for("switcher:open")
                .is_empty()
        );
        assert!(rt.find("settings:hotkey:switcher:open:key:0").is_some());
        click(&mut rt, "settings:hotkey-reset:switcher:open");
        assert_eq!(
            rt.state
                .settings
                .config
                .hotkeys
                .bindings_for("switcher:open")[0]
                .to_string(),
            "Mod+O"
        );
        assert!(
            rt.find("settings:hotkey-clear:switcher:open").is_none(),
            "restoring the default makes the row quiet again"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn font_lists_resolve_the_configured_family_before_the_stack() {
        let mut config = Settings::default();
        config.appearance.code_font = "JetBrains Mono".to_owned();
        let code = theme::font_stack(&config.appearance.code_font, theme::FontRole::Code);
        assert!(code.starts_with("\"JetBrains Mono\""));
        assert!(
            code.contains("\"JetBrainsMono Nerd Font\""),
            "the Nerd Font build is tried when the plain name is not installed"
        );
        assert!(
            code.contains("ui-monospace"),
            "the stack ends in the platform mono"
        );

        // A generic or quoted family is kept as written, without guessing a Nerd Font.
        let serif = theme::font_stack("Georgia, serif", theme::FontRole::Text);
        assert_eq!(serif.split(',').next().map(str::trim), Some("\"Georgia\""));
        assert!(serif.contains("serif"));

        // An empty preference is the bundled Inter stack, never Rune's wide generic sans.
        let default = theme::font_stack("", theme::FontRole::Text);
        assert!(default.starts_with("\"Inter\""));
    }

    #[test]
    fn files_text_fields_commit_on_return_and_follow_the_location() {
        let root = temp_vault("files");
        let mut rt = runtime(
            State::open_with(vec![root.clone()], true, true),
            (1500.0, 844.0),
        );
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:files");

        let folder = |rt: &Runtime<State>| {
            rt.elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some("settings:text:new-note-folder"))
                .expect("the folder field")
                .focusable
        };
        assert!(
            !folder(&rt),
            "the folder field waits for the folder location"
        );
        click(&mut rt, "settings:dropdown:new-note-location");
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.settings.config.files.new_note_location,
            core_config::NewNoteLocation::Folder
        );
        assert!(folder(&rt), "the folder field is usable now");

        click(&mut rt, "settings:text:attachment-folder");
        for character in "Assets".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.settings.config.files.attachment_folder, "Assets",
            "Return commits the field"
        );

        let path = root.join(".app/settings.toml");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut written = String::new();
        while Instant::now() < deadline {
            rt.frame(1.0 / 60.0);
            written = std::fs::read_to_string(&path).unwrap_or_default();
            if written.contains("attachment_folder = \"Assets\"") {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            written.contains("attachment_folder = \"Assets\""),
            "{written}"
        );
        assert!(
            written.contains("new_note_location = \"folder\""),
            "{written}"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn one_change_writes_one_key_and_keeps_the_files_comments() {
        let root = temp_vault("save");
        let source = "# Margen keeps this comment.\n\n[editor]\n# Text size.\nfont_size = 16.0 # trailing\nline_width = 640.0\n\n[appearance]\nmode = \"dark\"\n";
        std::fs::write(root.join(".app/settings.toml"), source).expect("the settings file");

        let state = State::open_with(vec![root.clone()], true, true);
        assert_eq!(state.settings.config.editor.font_size, 16.0);
        assert_eq!(state.settings.config.editor.line_width, 640.0);
        assert!(
            state.settings.saver.is_some(),
            "a writable vault starts the writer"
        );
        let mut rt = runtime(state, (1500.0, 844.0));
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:editor");
        rt.update(|_, tx| tx.focus("settings:slider:font-size", true));
        rt.frame(0.0);
        press(&mut rt, Key::Right);

        let path = root.join(".app/settings.toml");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut written = String::new();
        while Instant::now() < deadline {
            rt.frame(1.0 / 60.0);
            written = std::fs::read_to_string(&path).expect("the settings file reads back");
            if written.contains("font_size = 17.0") {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(written.contains("font_size = 17.0"), "{written}");
        assert!(
            written.contains("# Margen keeps this comment."),
            "{written}"
        );
        assert!(written.contains("# Text size."), "{written}");
        assert!(written.contains("# trailing"), "{written}");
        assert!(written.contains("line_width = 640.0"), "{written}");
        assert!(written.contains("mode = \"dark\""), "{written}");
        assert_eq!(rt.state.settings.error, None);

        // The writer reads the file again before each edit, so a change made outside the app
        // between two settings survives.
        std::fs::write(&path, format!("{written}# added outside the app\n"))
            .expect("an external edit");
        press(&mut rt, Key::Right);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            rt.frame(1.0 / 60.0);
            written = std::fs::read_to_string(&path).expect("the settings file reads back");
            if written.contains("font_size = 18.0") {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(written.contains("font_size = 18.0"), "{written}");
        assert!(
            written.contains("# added outside the app"),
            "the external edit survives: {written}"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_unreadable_settings_file_is_reported_and_left_alone() {
        let root = temp_vault("broken");
        let source = "this is not = [ valid toml\n";
        std::fs::write(root.join(".app/settings.toml"), source).expect("the settings file");

        let state = State::open_with(vec![root.clone()], true, true);
        assert!(
            state
                .settings
                .error
                .as_deref()
                .is_some_and(|error| error.contains("not valid TOML")),
            "the load error is reported"
        );
        let mut rt = runtime(state, (1500.0, 844.0));
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:editor");
        click(&mut rt, "settings:toggle:readable-line-length");
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            std::fs::read_to_string(root.join(".app/settings.toml")).expect("reads back"),
            source,
            "the settings screen never replaces a file it could not parse"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn global_search_filters_every_page_and_jumps_to_the_row() {
        let mut rt = shell();
        click(&mut rt, "settings");
        click(&mut rt, "settings:search");
        for character in "font".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        assert_eq!(rt.state.settings.search.text, "font");
        assert!(
            rt.find("settings:search:slider:font-size").is_some(),
            "a note row from the Editor is listed"
        );
        assert!(
            rt.find("settings:search:font:ui_font").is_some(),
            "a typeface row from Appearance is listed"
        );
        assert!(
            rt.find("settings:row:view-mode").is_none(),
            "the results replace the open page"
        );
        assert!(
            texts(&rt).iter().any(|text| text == "Search settings"),
            "the header names the search"
        );

        click(&mut rt, "settings:search:font:ui_font");
        assert_eq!(rt.state.settings.page, Page::Appearance);
        assert_eq!(
            rt.state.settings.studio.section,
            palette::Section::Typography
        );
        assert!(rt.state.settings.search.text.is_empty());
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:font:ui_font"),
            "the jump lands on the control itself"
        );
        assert!(rt.find("settings:row:ui_font").is_some());

        // Spanish searches fold accents and reach translated labels.
        rt.state.settings.config.general.language = core_config::Language::Es;
        rt.frame(0.0);
        rt.update(|_, tx| tx.focus("settings:search", true));
        rt.frame(0.0);
        for character in "tipografia".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        assert!(
            rt.find("settings:search:font:text_font").is_some(),
            "tipografia finds the Spanish Tipografias rows"
        );
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("zzz".to_owned()));
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("Ningún ajuste coincide")),
            "a query with no rows says so"
        );
    }

    #[test]
    fn one_font_field_per_role_edits_lists_and_previews_typing() {
        let root = temp_vault("font-fields");
        let mut rt = runtime(State::open(vec![root.clone()], true), (1500.0, 844.0));
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:appearance");
        click(&mut rt, "settings:typography");
        for (role, field) in [
            ("ui", "ui_font"),
            ("text", "text_font"),
            ("code", "code_font"),
        ] {
            assert!(
                rt.find(&format!("settings:font:{field}")).is_some(),
                "the {role} role has one family field"
            );
            assert!(
                rt.find(&format!("settings:dropdown:{role}-font")).is_some(),
                "the {role} field carries its family list"
            );
        }

        // The list writes the field and the live styles together.
        click(&mut rt, "settings:dropdown:code-font");
        assert!(rt.find("settings:dropdown:code-font:menu").is_some());
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.settings.config.appearance.code_font,
            "JetBrains Mono"
        );
        assert_eq!(
            stack_head(rt.state.theme(true).code().family),
            "JetBrains Mono"
        );

        // A Nerd Font alias types into the same field and resolves on Return.
        click(&mut rt, "settings:font:code_font");
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("JetBrainsMono NF".to_owned()));
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.settings.config.appearance.code_font,
            "JetBrainsMono NF"
        );
        assert!(
            stack_members(rt.state.theme(true).code().family)
                .iter()
                .any(|family| family.contains("JetBrainsMono")),
            "the alias reaches the installed Nerd Font family"
        );

        // Typing previews before Return, so the specimen follows the keystrokes.
        click(&mut rt, "settings:font:text_font");
        command(&mut rt, 'a');
        press(&mut rt, Key::Text("Georgia".to_owned()));
        assert_eq!(
            stack_head(rt.state.theme(true).note(400.0).family),
            "Georgia",
            "the live preview follows the typed family"
        );
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.settings.config.appearance.text_font, "Georgia",
            "Return commits the typed family"
        );
        assert!(
            rt.find("settings:font-specimen").is_some(),
            "the specimen renders below the fields"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_settings_scenes_open_the_modal() {
        let mut state = State::open(vec![sample_root()], true);
        crate::scene_settings(&mut state);
        assert!(state.settings.open);
        assert_eq!(state.settings.page, Page::General);
        let rt = runtime(state, (1500.0, 844.0));
        assert!(rt.find("settings:modal").is_some());

        let mut light = State::open(vec![sample_root()], true);
        crate::scene_settings_light(&mut light);
        assert!(!light.theme(true).dark);
    }

    #[test]
    fn motion_preference_and_hotkey_presets_update_live_and_save() {
        let root = temp_vault("motion-and-presets");
        let mut rt = runtime(
            State::open_with(vec![root.clone()], true, true),
            (1500.0, 844.0),
        );
        rt.update(|state, _| {
            state.set_motion_preference(core_config::MotionPreference::Reduced);
            state.apply_hotkey_preset(core_config::HotkeyPreset::VsCode);
        });
        assert_eq!(
            rt.state.settings.config.appearance.motion,
            core_config::MotionPreference::Reduced
        );
        assert_eq!(
            rt.state
                .hotkeys
                .bindings()
                .bindings_for(command_ids::QUICK_SWITCHER)[0]
                .to_string(),
            "Mod+P"
        );
        wait_for(&mut rt, |_| {
            settings_on_disk(&root).is_some_and(|s| {
                s.appearance.motion == core_config::MotionPreference::Reduced
                    && s.hotkeys
                        .bindings_for(command_ids::QUICK_SWITCHER)
                        .iter()
                        .any(|seq| seq.to_string() == "Mod+P")
            })
        });
        std::fs::remove_dir_all(root).ok();
    }
}
