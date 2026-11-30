//! The five settings pages and the dropdown menus that belong to them.

use core_config::{LinkFormat, NewNoteLocation, Platform, ThemeMode, ViewMode};
use rune::{Color, El, ScrollSpec, Tx, col, row, text};

use crate::State;
use crate::settings::controls::{self, Slider};
use crate::settings::{Menu, commands};
use crate::theme::{self, Theme};

const FONT_SIZE: [&str; 2] = ["editor", "font_size"];
const LINE_HEIGHT: [&str; 2] = ["editor", "line_height"];
const LINE_WIDTH: [&str; 2] = ["editor", "line_width"];
const READABLE_LINE_LENGTH: [&str; 2] = ["editor", "readable_line_length"];
const VIEW_MODE: [&str; 2] = ["editor", "view_mode"];
const NEW_NOTE_LOCATION: [&str; 2] = ["files", "new_note_location"];
const NEW_NOTE_FOLDER: [&str; 2] = ["files", "new_note_folder"];
const ATTACHMENT_FOLDER: [&str; 2] = ["files", "attachment_folder"];
const LINK_FORMAT: [&str; 2] = ["files", "link_format"];
const THEME_MODE: [&str; 2] = ["appearance", "mode"];
const UI_FONT_SIZE: [&str; 2] = ["appearance", "ui_font_size"];

const VIEW_MODES: [ViewMode; 3] = [ViewMode::Source, ViewMode::Live, ViewMode::Reading];
const NEW_NOTE_LOCATIONS: [NewNoteLocation; 3] = [
    NewNoteLocation::Root,
    NewNoteLocation::Current,
    NewNoteLocation::Folder,
];
const LINK_FORMATS: [LinkFormat; 2] = [LinkFormat::Wikilink, LinkFormat::Markdown];
const THEME_MODES: [ThemeMode; 3] = [ThemeMode::Dark, ThemeMode::Light, ThemeMode::System];

/// The scrolling page: its title, any load diagnostics, and the rows of the selected section.
pub fn content(theme: &Theme, state: &State) -> El {
    let settings = &state.settings;
    let page = settings.page;
    let mut body = col().key("settings:body").w_full().min_w(0.0).child(
        text(page.title())
            .key("settings:title")
            .font(theme::settings_title())
            .color(theme.text_normal)
            .w_full()
            .pr(32.0)
            .mb(10.0),
    );
    if let Some(error) = &settings.error {
        body = body.child(banner("settings:error", error, theme.warning));
    }
    for (index, warning) in settings.warnings.iter().enumerate() {
        body = body.child(banner(
            &format!("settings:warning:{index}"),
            warning,
            theme.text_faint,
        ));
    }
    let rows = match page {
        crate::settings::Page::General => general(theme, state),
        crate::settings::Page::Editor => editor(theme, state),
        crate::settings::Page::Files => files(theme, state),
        crate::settings::Page::Appearance => appearance(theme, state),
        crate::settings::Page::Hotkeys => hotkeys(theme, state),
    };
    col()
        .key(format!("settings:page:{}", page.key()))
        .role("tabpanel")
        .label(page.title())
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .px(theme::SETTINGS_PAD)
        .pt(18.0)
        .pb(12.0)
        .scroll(ScrollSpec::default())
        .child(body.child(rows))
}

fn banner(key: &str, message: &str, color: Color) -> El {
    row().key(key).w_full().py(4.0).items_start().child(
        text(message.to_owned())
            .font(theme::settings_description())
            .color(color)
            .w_full()
            .wrap(),
    )
}

fn general(theme: &Theme, state: &State) -> El {
    let view = state.settings.config.editor.view_mode;
    let trigger = Menu::ViewMode.trigger();
    col()
        .w_full()
        .child(controls::setting_row(
            theme,
            "view-mode",
            "Default view for new tabs",
            "The view a note opens in.",
            controls::dropdown_trigger(
                theme,
                trigger,
                "Default view",
                view_mode_label(view),
                state.settings.open_menu == Some(Menu::ViewMode),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::ViewMode);
            }),
        ))
        .child(controls::setting_row(
            theme,
            "vault-folder",
            "Vault folder",
            "The notes this settings file belongs to.",
            controls::static_value(theme, &state.vault_root().display().to_string()),
        ))
        .child(controls::setting_row(
            theme,
            "settings-file",
            "Settings file",
            "Vault settings travel with the notes.",
            controls::static_value(theme, core_config::VAULT_SETTINGS_PATH),
        ))
}

fn editor(theme: &Theme, state: &State) -> El {
    let editor = &state.settings.config.editor;
    let size = editor.font_size;
    let line_height = editor.line_height;
    let width = editor.line_width;
    let readable = editor.readable_line_length;
    col()
        .w_full()
        .child(controls::setting_row(
            theme,
            "font-size",
            "Font size",
            "Font size in pixels for note text.",
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:font-size",
                    label: "Font size",
                    value: size,
                    min: 10.0,
                    max: 32.0,
                    step: 1.0,
                    display: format!("{size:.0} px"),
                    enabled: true,
                },
                |state, value| state.preview_setting(|config| config.editor.font_size = value),
                |state, value| {
                    state.set_setting(&FONT_SIZE, value.into(), |config| {
                        config.editor.font_size = value;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "line-height",
            "Line height",
            "Line spacing as a multiple of the font size.",
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:line-height",
                    label: "Line height",
                    value: line_height,
                    min: 1.0,
                    max: 2.5,
                    step: 0.05,
                    display: format!("{line_height:.2}"),
                    enabled: true,
                },
                |state, value| state.preview_setting(|config| config.editor.line_height = value),
                |state, value| {
                    state.set_setting(&LINE_HEIGHT, value.into(), |config| {
                        config.editor.line_height = value;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "readable-line-length",
            "Readable line length",
            "Limit note lines to a readable width and center them.",
            controls::toggle(
                theme,
                "settings:toggle:readable-line-length",
                "Readable line length",
                readable,
                move |state| {
                    let next = !state.settings.config.editor.readable_line_length;
                    state.set_setting(&READABLE_LINE_LENGTH, next.into(), |config| {
                        config.editor.readable_line_length = next;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "line-width",
            "Line width",
            "Widest a note line may get when readable line length is on.",
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:line-width",
                    label: "Line width",
                    value: width,
                    min: 400.0,
                    max: 1200.0,
                    step: 20.0,
                    display: format!("{width:.0} px"),
                    enabled: readable,
                },
                |state, value| state.preview_setting(|config| config.editor.line_width = value),
                |state, value| {
                    state.set_setting(&LINE_WIDTH, value.into(), |config| {
                        config.editor.line_width = value;
                    });
                },
            ),
        ))
}

fn files(theme: &Theme, state: &State) -> El {
    let files = &state.settings.config.files;
    let location = files.new_note_location;
    let link = files.link_format;
    let location_trigger = Menu::NewNoteLocation.trigger();
    let link_trigger = Menu::LinkFormat.trigger();
    col()
        .w_full()
        .child(controls::setting_row(
            theme,
            "new-note-location",
            "Default location for new notes",
            "Where a note created without a folder goes.",
            controls::dropdown_trigger(
                theme,
                location_trigger,
                "Default location for new notes",
                new_note_location_label(location),
                state.settings.open_menu == Some(Menu::NewNoteLocation),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::NewNoteLocation);
            }),
        ))
        .child(controls::setting_row(
            theme,
            "new-note-folder",
            "Folder for new notes",
            "Used when the location above is a folder you name.",
            controls::text_field(
                theme,
                "settings:text:new-note-folder",
                "Folder for new notes",
                &state.settings.new_note_folder,
                "Example: Inbox",
                location == NewNoteLocation::Folder,
                |state| &mut state.settings.new_note_folder,
                |state| {
                    let value = state.settings.new_note_folder.text.trim().to_owned();
                    state.settings.new_note_folder.replace_text(value.clone());
                    if value != state.settings.config.files.new_note_folder {
                        state.set_setting(&NEW_NOTE_FOLDER, value.clone().into(), move |config| {
                            config.files.new_note_folder = value;
                        });
                    }
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "attachment-folder",
            "Default location for new attachments",
            "Where pasted images and files are saved. Empty means the vault folder.",
            controls::text_field(
                theme,
                "settings:text:attachment-folder",
                "Default location for new attachments",
                &state.settings.attachment_folder,
                "Example: Assets",
                true,
                |state| &mut state.settings.attachment_folder,
                |state| {
                    let value = state.settings.attachment_folder.text.trim().to_owned();
                    state.settings.attachment_folder.replace_text(value.clone());
                    if value != state.settings.config.files.attachment_folder {
                        state.set_setting(
                            &ATTACHMENT_FOLDER,
                            value.clone().into(),
                            move |config| {
                                config.files.attachment_folder = value;
                            },
                        );
                    }
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "link-format",
            "New link format",
            "How the editor writes a link to another note.",
            controls::dropdown_trigger(
                theme,
                link_trigger,
                "New link format",
                link_format_label(link),
                state.settings.open_menu == Some(Menu::LinkFormat),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::LinkFormat);
            }),
        ))
}

fn appearance(theme: &Theme, state: &State) -> El {
    let config = &state.settings.config;
    let mode = config.appearance.mode;
    let ui_size = config.appearance.ui_font_size;
    let trigger = Menu::ThemeMode.trigger();
    // Custom theme files are not loaded yet, so the shell always paints a built-in palette.
    let theme_name = if theme.dark {
        "Obsidian dark"
    } else {
        "Obsidian light"
    };
    col()
        .w_full()
        .child(controls::setting_row(
            theme,
            "theme-mode",
            "Base color scheme",
            "Dark, light, or the color scheme the system uses.",
            controls::dropdown_trigger(
                theme,
                trigger,
                "Base color scheme",
                theme_mode_label(mode),
                state.settings.open_menu == Some(Menu::ThemeMode),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::ThemeMode);
            }),
        ))
        .child(controls::setting_row(
            theme,
            "ui-font-size",
            "Interface font size",
            "Text size for the shell in pixels.",
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:ui-font-size",
                    label: "Interface font size",
                    value: ui_size,
                    min: 11.0,
                    max: 20.0,
                    step: 1.0,
                    display: format!("{ui_size:.0} px"),
                    enabled: true,
                },
                |state, value| {
                    state.preview_setting(|config| config.appearance.ui_font_size = value);
                },
                |state, value| {
                    state.set_setting(&UI_FONT_SIZE, value.into(), |config| {
                        config.appearance.ui_font_size = value;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "theme",
            "Theme",
            "The palette the shell paints with in the selected mode.",
            controls::static_value(theme, theme_name),
        ))
}

fn hotkeys(theme: &Theme, state: &State) -> El {
    let platform = Platform::current();
    let conflicts = state.settings.config.hotkeys.conflicts(platform);
    let filter = state.settings.hotkey_filter.text.trim().to_lowercase();

    let mut view = col().w_full().child(
        controls::text_field(
            theme,
            "settings:hotkeys-search",
            "Search hotkeys",
            &state.settings.hotkey_filter,
            "Search hotkeys",
            true,
            |state| &mut state.settings.hotkey_filter,
            |_state| {},
        )
        .w_full()
        .min_w(0.0)
        .mb(8.0),
    );

    if !conflicts.is_empty() {
        let mut box_ = col()
            .key("settings:hotkey-conflicts")
            .w_full()
            .my(8.0)
            .px(12.0)
            .py(8.0)
            .gap(4.0)
            .radius(6.0)
            .fill(theme.code_bg)
            .border(1.0, theme.warning.alpha(0.45))
            .child(
                text(format!(
                    "{} conflicting {}",
                    conflicts.len(),
                    if conflicts.len() == 1 {
                        "hotkey"
                    } else {
                        "hotkeys"
                    }
                ))
                .font(theme::settings_name())
                .color(theme.warning)
                .w_full(),
            );
        for (index, conflict) in conflicts.iter().enumerate() {
            box_ = box_.child(
                text(conflict.to_string())
                    .key(format!("settings:hotkey-conflict:{index}"))
                    .font(theme::settings_description())
                    .color(theme.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        view = view.child(box_);
    }

    for (id, name) in hotkey_commands(state) {
        let bindings = state.settings.config.hotkeys.bindings_for(&id);
        let shown: Vec<String> = bindings
            .iter()
            .map(|sequence| sequence.resolved(platform).to_string())
            .collect();
        let matches = filter.is_empty()
            || name.to_lowercase().contains(&filter)
            || id.to_lowercase().contains(&filter)
            || shown
                .iter()
                .any(|binding| binding.to_lowercase().contains(&filter));
        if !matches {
            continue;
        }
        let mut chips = row().gap(6.0).items_center();
        for (index, binding) in shown.iter().enumerate() {
            chips = chips.child(kbd_chip(
                theme,
                format!("settings:hotkey:{id}:key:{index}"),
                binding.clone(),
            ));
        }
        if shown.is_empty() {
            chips = chips.child(
                text("Not bound")
                    .font(theme::settings_description())
                    .color(theme.text_faint)
                    .nowrap(),
            );
        }
        view = view.child(controls::setting_row(theme, &id, &name, "", chips));
    }
    view
}

/// Every command the hotkeys page lists: the app's known commands first, then ids that only the
/// settings file mentions, sorted by name as Obsidian does.
fn hotkey_commands(state: &State) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = commands()
        .iter()
        .map(|command| (command.id.to_owned(), command.name.to_owned()))
        .collect();
    for (id, _) in state.settings.config.hotkeys.iter() {
        if !entries.iter().any(|(known, _)| known == id) {
            entries.push((id.to_owned(), id.to_owned()));
        }
    }
    entries.sort_by_key(|(_, name)| name.to_lowercase());
    entries
}

fn kbd_chip(theme: &Theme, key: String, binding: String) -> El {
    row()
        .key(key)
        .h(22.0)
        .px(6.0)
        .items_center()
        .radius(3.0)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .child(
            text(binding)
                .font(theme::settings_kbd())
                .color(theme.text_muted)
                .nowrap(),
        )
}

/// Opens a dropdown and puts focus on its selected option, so arrow keys and Return work
/// without reaching for the pointer.
fn open_menu(state: &mut State, tx: &mut Tx, menu: Menu) {
    if state.settings.open_menu == Some(menu) {
        state.settings.open_menu = None;
        tx.focus(menu.trigger(), true);
        return;
    }
    state.settings.open_menu = Some(menu);
    let selected = options(menu, state)
        .iter()
        .position(|(_, selected)| *selected)
        .unwrap_or(0);
    tx.focus(format!("{}:option:{selected}", menu.trigger()), true);
}

/// The menu of the dropdown that is open, anchored under its trigger.
pub fn menu(theme: &Theme, state: &State, menu: Menu) -> El {
    let entries = options(menu, state);
    controls::dropdown_menu(
        theme,
        menu.trigger(),
        menu.label(),
        &entries,
        move |state, tx, index| pick(menu, state, tx, index),
    )
}

/// The options of the open dropdown, in the order the enum lists them.
pub fn options(menu: Menu, state: &State) -> Vec<(String, bool)> {
    let config = &state.settings.config;
    match menu {
        Menu::ViewMode => VIEW_MODES
            .iter()
            .map(|mode| {
                (
                    view_mode_label(*mode).to_owned(),
                    *mode == config.editor.view_mode,
                )
            })
            .collect(),
        Menu::NewNoteLocation => NEW_NOTE_LOCATIONS
            .iter()
            .map(|location| {
                (
                    new_note_location_label(*location).to_owned(),
                    *location == config.files.new_note_location,
                )
            })
            .collect(),
        Menu::LinkFormat => LINK_FORMATS
            .iter()
            .map(|format| {
                (
                    link_format_label(*format).to_owned(),
                    *format == config.files.link_format,
                )
            })
            .collect(),
        Menu::ThemeMode => THEME_MODES
            .iter()
            .map(|mode| {
                (
                    theme_mode_label(*mode).to_owned(),
                    *mode == config.appearance.mode,
                )
            })
            .collect(),
    }
}

/// Applies the option the user picked and writes the one key that changed.
pub fn pick(menu: Menu, state: &mut State, tx: &mut Tx, index: usize) {
    tx.focus(menu.trigger(), true);
    match menu {
        Menu::ViewMode => {
            let Some(value) = VIEW_MODES.get(index).copied() else {
                return;
            };
            state.set_setting(&VIEW_MODE, view_mode_value(value).into(), |config| {
                config.editor.view_mode = value;
            });
        }
        Menu::NewNoteLocation => {
            let Some(value) = NEW_NOTE_LOCATIONS.get(index).copied() else {
                return;
            };
            state.set_setting(
                &NEW_NOTE_LOCATION,
                new_note_location_value(value).into(),
                |config| config.files.new_note_location = value,
            );
        }
        Menu::LinkFormat => {
            let Some(value) = LINK_FORMATS.get(index).copied() else {
                return;
            };
            state.set_setting(&LINK_FORMAT, link_format_value(value).into(), |config| {
                config.files.link_format = value;
            });
        }
        Menu::ThemeMode => {
            let Some(value) = THEME_MODES.get(index).copied() else {
                return;
            };
            state.set_setting(&THEME_MODE, theme_mode_value(value).into(), |config| {
                config.appearance.mode = value;
            });
        }
    }
}

fn view_mode_label(value: ViewMode) -> &'static str {
    match value {
        ViewMode::Source => "Source mode",
        ViewMode::Live => "Live preview",
        ViewMode::Reading => "Reading view",
    }
}

fn view_mode_value(value: ViewMode) -> &'static str {
    match value {
        ViewMode::Source => "source",
        ViewMode::Live => "live",
        ViewMode::Reading => "reading",
    }
}

fn new_note_location_label(value: NewNoteLocation) -> &'static str {
    match value {
        NewNoteLocation::Root => "Vault folder",
        NewNoteLocation::Current => "Same folder as current file",
        NewNoteLocation::Folder => "In the folder specified below",
    }
}

fn new_note_location_value(value: NewNoteLocation) -> &'static str {
    match value {
        NewNoteLocation::Root => "root",
        NewNoteLocation::Current => "current",
        NewNoteLocation::Folder => "folder",
    }
}

fn link_format_label(value: LinkFormat) -> &'static str {
    match value {
        LinkFormat::Wikilink => "Wikilink",
        LinkFormat::Markdown => "Markdown link",
    }
}

fn link_format_value(value: LinkFormat) -> &'static str {
    match value {
        LinkFormat::Wikilink => "wikilink",
        LinkFormat::Markdown => "markdown",
    }
}

fn theme_mode_label(value: ThemeMode) -> &'static str {
    match value {
        ThemeMode::Dark => "Dark",
        ThemeMode::Light => "Light",
        ThemeMode::System => "System",
    }
}

fn theme_mode_value(value: ThemeMode) -> &'static str {
    match value {
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
        ThemeMode::System => "system",
    }
}
