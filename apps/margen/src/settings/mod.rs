//! The settings modal: Obsidian's pages over the vault's `.app/settings.toml`.
//!
//! The vault is the source of truth. `core-config` reads the file on the loader thread and each
//! change is queued for a writer thread, which re-reads the file, writes one key with
//! [`core_config::edit::set`] and saves it through the vault's atomic storage. Reading the file
//! again for every edit keeps comments and any change made outside the app, and no disk work
//! reaches the UI thread. The parsed settings in [`SettingsUi::config`] are what the next frame
//! paints, so a change applies without a restart or a reload.

pub(crate) mod controls;
mod pages;

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use core_config::{SettingValue, Settings, commands as command_ids};
use core_vault::{LocalFs, Storage, VaultPath};
use rune::{El, Key, KeyEvent, Mods, TextEdit, Tx, col, el, icon, row, spacer, text};

use crate::i18n::{self, Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::vault::{LoadedSettings, block_on};
use crate::{State, pane_viewport};

/// The pages of the modal, in the order the nav lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Editor,
    Files,
    Appearance,
    Hotkeys,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::General,
        Page::Editor,
        Page::Files,
        Page::Appearance,
        Page::Hotkeys,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::General => t(Msg::PageGeneral),
            Page::Editor => t(Msg::PageEditor),
            Page::Files => t(Msg::PageFiles),
            Page::Appearance => t(Msg::PageAppearance),
            Page::Hotkeys => t(Msg::PageHotkeys),
        }
    }

    /// The stable segment of the page's keys.
    pub fn key(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Editor => "editor",
            Page::Files => "files",
            Page::Appearance => "appearance",
            Page::Hotkeys => "hotkeys",
        }
    }

    fn focus_key(self) -> String {
        format!("settings:nav:{}", self.key())
    }
}

/// The dropdown currently open, one per enum setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    ViewMode,
    NewNoteLocation,
    LinkFormat,
    ThemeMode,
    Language,
}

impl Menu {
    /// The trigger's key, which the menu also extends with `:menu` and `:option:<index>`.
    pub fn trigger(self) -> &'static str {
        match self {
            Menu::ViewMode => "settings:dropdown:view-mode",
            Menu::NewNoteLocation => "settings:dropdown:new-note-location",
            Menu::LinkFormat => "settings:dropdown:link-format",
            Menu::ThemeMode => "settings:dropdown:theme-mode",
            Menu::Language => "settings:dropdown:language",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Menu::ViewMode => t(Msg::DefaultView),
            Menu::NewNoteLocation => t(Msg::NewNoteLocation),
            Menu::LinkFormat => t(Msg::LinkFormat),
            Menu::ThemeMode => t(Msg::ColorScheme),
            Menu::Language => t(Msg::Language),
        }
    }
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
    pub hotkey_filter: TextEdit,
    pub attachment_folder: TextEdit,
    pub new_note_folder: TextEdit,
    pub open_menu: Option<Menu>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    /// False when the file exists but could not be parsed at load; the writer then stays off
    /// until the file is fixed and the vault is opened again.
    writable: bool,
    previous_focus: Option<String>,
    saver: Option<Saver>,
    saves: Arc<Mutex<Vec<Result<(), String>>>>,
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
            hotkey_filter: TextEdit::default(),
            attachment_folder: edit_of(&config.files.attachment_folder),
            new_note_folder: edit_of(&config.files.new_note_folder),
            config,
            open_menu: None,
            error: None,
            warnings: Vec::new(),
            writable: true,
            previous_focus: None,
            saver: None,
            saves: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Takes the settings the loader read. `root` is where edits are written; `None` keeps the
    /// screen read-only, which is what a headless run wants.
    pub fn adopt(&mut self, loaded: LoadedSettings, root: Option<PathBuf>) {
        self.config = loaded.config;
        self.writable = loaded.writable;
        self.warnings = loaded.warnings;
        self.error = loaded.error;
        self.attachment_folder = edit_of(&self.config.files.attachment_folder);
        self.new_note_folder = edit_of(&self.config.files.new_note_folder);
        self.saves.lock().unwrap().clear();
        self.saver = root.and_then(|root| Saver::start(root, Arc::clone(&self.saves)));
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
        if !saver.save(path, value) {
            self.error = Some(t(Msg::SettingsWriterStopped).to_owned());
        }
    }

    /// Takes the save results that arrived since the last frame. Returns whether anything
    /// changed that the shell should paint.
    pub fn drain(&mut self) -> bool {
        let results = std::mem::take(&mut *self.saves.lock().unwrap());
        let mut changed = false;
        for result in results {
            changed = true;
            if let Err(error) = result {
                self.error = Some(i18n::fill(Msg::SettingsSaveFailed, &error.to_string()));
            }
        }
        changed
    }
}

/// One change for the writer: the dotted path of the key and its new value.
type SaveRequest = (Vec<String>, SettingValue);

/// Writes the settings file on a task thread, one key at a time and in order.
struct Saver {
    requests: mpsc::Sender<SaveRequest>,
}

impl Saver {
    fn start(root: PathBuf, results: Arc<Mutex<Vec<Result<(), String>>>>) -> Option<Self> {
        let (requests, incoming) = mpsc::channel::<SaveRequest>();
        let delivered = Arc::clone(&results);
        let served = rune::task::serve("margen-settings", incoming, move |(path, value)| {
            let result = write_setting(&root, &path, value);
            delivered.lock().unwrap().push(result);
            ControlFlow::Continue(())
        });
        match served {
            Ok(()) => Some(Self { requests }),
            Err(error) => {
                results.lock().unwrap().push(Err(error.to_string()));
                None
            }
        }
    }

    fn save(&self, path: Vec<String>, value: SettingValue) -> bool {
        self.requests.send((path, value)).is_ok()
    }
}

/// Re-reads the file, replaces one key and saves it atomically. A file that is not TOML is
/// reported instead of replaced, so editing settings never destroys a file with a typo.
fn write_setting(root: &Path, path: &[String], value: SettingValue) -> Result<(), String> {
    let storage = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let target =
        VaultPath::new(core_config::VAULT_SETTINGS_PATH).expect("the settings path is valid");
    let source = match block_on(storage.read_to_string(&target)) {
        Ok(source) => source,
        Err(core_vault::VaultError::NotFound { .. }) => String::new(),
        Err(error) => return Err(format!("{}: {error}", target.as_str())),
    };
    let segments: Vec<&str> = path.iter().map(String::as_str).collect();
    let next = core_config::edit::set(&source, &segments, value)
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
        Theme::from_config(&self.settings.config, system_dark)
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

    pub fn open_settings(&mut self, tx: &mut Tx) {
        self.more_menu = None;
        if self.settings.open {
            return;
        }
        self.settings.open = true;
        self.settings.open_menu = None;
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
        let target = self
            .settings
            .previous_focus
            .take()
            .unwrap_or_else(|| pane_viewport(self.active_pane));
        tx.focus(target, true);
    }

    pub fn select_page(&mut self, page: Page, tx: &mut Tx) {
        self.settings.page = page;
        self.settings.open_menu = None;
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
pub fn view(theme: &Theme, state: &State) -> El {
    let mut layer = col()
        .key("settings:overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(modal(theme, state));
    if let Some(menu) = state.settings.open_menu {
        layer = layer.child(pages::menu(theme, state, menu));
    }
    crate::motion::popover(layer)
}

fn modal(theme: &Theme, state: &State) -> El {
    col()
        .key("settings:modal")
        .role("dialog")
        .label(t(Msg::SettingsTitle))
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            state.close_settings(tx)
        })
        .w_frac(theme::SETTINGS_WIDTH_FRACTION)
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
                .child(nav(theme, state))
                .child(pages::content(theme, state)),
        )
        .child(close_button(theme))
}

fn nav(theme: &Theme, state: &State) -> El {
    let mut tabs = col()
        .key("settings:nav")
        .role("tablist")
        .label(t(Msg::SettingsSections))
        .focus_group()
        .w_full()
        .gap(1.0);
    for page in Page::ALL {
        tabs = tabs.child(nav_item(theme, state, page));
    }
    col()
        .key("settings:nav-rail")
        .w(theme::SETTINGS_NAV_WIDTH)
        .h_full()
        .min_h(0.0)
        .fill(theme.bg_secondary)
        .child(
            text(t(Msg::Options))
                .font(theme::settings_caption().tracking(0.4))
                .color(theme.text_faint)
                .pl(theme::SETTINGS_NAV_PAD)
                .pt(20.0)
                .pb(8.0),
        )
        .child(tabs.px(8.0))
        .child(spacer())
        .child(
            text(format!("Margen v{}", env!("CARGO_PKG_VERSION")))
                .font(theme::settings_caption())
                .color(theme.text_faint)
                .pl(theme::SETTINGS_NAV_PAD)
                .pb(14.0),
        )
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

fn nav_item(theme: &Theme, state: &State, page: Page) -> El {
    let selected = state.settings.page == page;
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
        .radius(4.0)
        .fill(if selected {
            theme.item_active
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.select_page(page, tx))
        .child(
            text(page.title())
                .font(theme.ui(400.0))
                .color(if selected {
                    theme.text_normal
                } else {
                    theme.text_muted
                })
                .truncate(),
        )
}

fn close_button(theme: &Theme) -> El {
    el().key("settings:close")
        .role("button")
        .label(t(Msg::CloseSettings))
        .focusable(true)
        .pin(None, Some(12.0), Some(12.0), None)
        .size(24.0, 24.0)
        .center()
        .radius(4.0)
        .hover_fill(theme.item_hover)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_settings(tx))
        .child(icon(&icons::CLOSE, 16.0).color(theme.text_muted))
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
        assert!(texts(&rt).iter().any(|text| text == "Options"));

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
    fn the_modal_is_centered_at_obsidians_size_with_a_200_point_nav() {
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
        assert_eq!(nav[2], 200.0);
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
        assert!(
            (readable[2] - 700.0).abs() < 1.0,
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
            (400.0..=1200.0).contains(&dragged) && dragged != 700.0,
            "the drag sets a step on the track: {dragged}"
        );

        rt.update(|_, tx| tx.focus("settings:slider:font-size", true));
        rt.frame(0.0);
        press(&mut rt, Key::Right);
        assert_eq!(rt.state.settings.config.editor.font_size, 17.0);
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
            17.0,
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
    fn the_dropdown_picks_with_the_keyboard_and_switches_the_light_palette() {
        let mut rt = shell();
        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:appearance");
        assert_eq!(rt.state.settings.config.appearance.mode, ThemeMode::Dark);
        click(&mut rt, "settings:dropdown:theme-mode");
        assert!(rt.find("settings:dropdown:theme-mode:menu").is_some());
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:dropdown:theme-mode:option:0"),
            "the selected option takes focus"
        );
        press(&mut rt, Key::Down);
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:dropdown:theme-mode:option:1")
        );
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.settings.config.appearance.mode, ThemeMode::Light);
        assert!(rt.find("settings:dropdown:theme-mode:menu").is_none());
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:dropdown:theme-mode")
        );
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

        // Escape closes a menu before the modal.
        click(&mut rt, "settings:dropdown:theme-mode");
        assert!(rt.find("settings:dropdown:theme-mode:menu").is_some());
        press(&mut rt, Key::Escape);
        assert!(rt.find("settings:dropdown:theme-mode:menu").is_none());
        assert!(rt.state.settings.open, "the modal stays open");
        assert_eq!(
            rt.presented_focus_key(),
            Some("settings:dropdown:theme-mode")
        );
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
}
