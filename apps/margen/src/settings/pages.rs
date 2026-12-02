//! The five settings pages and the dropdown menus that belong to them.

use core_config::{Language, LinkFormat, NewNoteLocation, Platform, ThemeMode, ViewMode};
use rune::{Color, El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::State;
use crate::i18n::{self, Msg, t};
use crate::icons;
use crate::settings::controls::{self, Slider};
use crate::settings::{Menu, Page, commands, fonts, palette};
use crate::theme::{self, Theme};
use crate::widgets;

const FONT_SIZE: [&str; 2] = ["editor", "font_size"];
const LINE_HEIGHT: [&str; 2] = ["editor", "line_height"];
const LINE_WIDTH: [&str; 2] = ["editor", "line_width"];
const READABLE_LINE_LENGTH: [&str; 2] = ["editor", "readable_line_length"];
const VIEW_MODE: [&str; 2] = ["editor", "view_mode"];
const NEW_NOTE_LOCATION: [&str; 2] = ["files", "new_note_location"];
const NEW_NOTE_FOLDER: [&str; 2] = ["files", "new_note_folder"];
const ATTACHMENT_FOLDER: [&str; 2] = ["files", "attachment_folder"];
const LINK_FORMAT: [&str; 2] = ["files", "link_format"];

const VIEW_MODES: [ViewMode; 3] = [ViewMode::Source, ViewMode::Live, ViewMode::Reading];
const NEW_NOTE_LOCATIONS: [NewNoteLocation; 3] = [
    NewNoteLocation::Root,
    NewNoteLocation::Current,
    NewNoteLocation::Folder,
];
const LINK_FORMATS: [LinkFormat; 2] = [LinkFormat::Wikilink, LinkFormat::Markdown];
const LANGUAGES: [Language; 3] = [Language::Auto, Language::En, Language::Es];
const LANGUAGE: [&str; 2] = ["general", "language"];
const THEME_MODES: [ThemeMode; 3] = [ThemeMode::Dark, ThemeMode::Light, ThemeMode::System];

/// Keep the title and appearance tabs visible while settings scroll independently.
pub fn content(theme: &Theme, state: &State, system_dark: bool) -> El {
    let settings = &state.settings;
    let page = settings.page;
    let mut header = col()
        .w_full()
        .px(theme::SETTINGS_PAD)
        .pt(20.0)
        .pb(12.0)
        .gap(3.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(page.title())
                .key("settings:title")
                .font(theme.ui_at(24.0, 600.0).lh(30.0))
                .color(theme.text_normal)
                .w_full()
                .pr(32.0),
        )
        .child(
            text(page.subtitle())
                .font(theme.ui_at(13.0, 400.0).lh(18.0))
                .color(theme.text_muted)
                .w_full()
                .pr(24.0)
                .wrap(),
        );
    if page == Page::Appearance {
        header = header.child(row().mt(7.0).child(palette::tabs(theme, state)));
    }
    let mut body = col().key("settings:body").w_full().min_w(0.0).gap(8.0);
    if let Some(error) = &settings.error {
        body = body.child(banner(theme, "settings:error", error, theme.warning));
    }
    if let Some(id) = settings
        .config
        .appearance
        .custom_theme()
        .filter(|id| !settings.themes.contains_key(*id))
    {
        body = body.child(banner(
            theme,
            "settings:theme:unavailable",
            &i18n::fill(Msg::ThemeUnavailable, id),
            theme.warning,
        ));
    }
    for (index, warning) in settings.warnings.iter().enumerate() {
        body = body.child(banner(
            theme,
            &format!("settings:warning:{index}"),
            warning,
            theme.text_faint,
        ));
    }
    let rows = match page {
        Page::General => general(theme, state),
        Page::Editor => editor(theme, state),
        Page::Files => files(theme, state),
        Page::Appearance => appearance(theme, state, system_dark),
        Page::Study => crate::settings::study::view(theme, state),
        Page::Hotkeys => hotkeys(theme, state),
    };
    col()
        .key(format!("settings:page:{}", page.key()))
        .role("tabpanel")
        .label(page.title())
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .h_full()
        .child(header)
        .child(
            col()
                .key(format!(
                    "settings:scroll:{:?}:{}",
                    settings.studio.section,
                    page.key()
                ))
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec::default())
                .child(body.px(theme::SETTINGS_PAD).pt(16.0).pb(22.0).child(rows)),
        )
}

fn banner(theme: &Theme, key: &str, message: &str, color: Color) -> El {
    row()
        .key(key)
        .w_full()
        .px(10.0)
        .py(6.0)
        .items_start()
        .radius(5.0)
        .fill(color.alpha(0.07))
        .child(
            text(message.to_owned())
                .font(theme.ui_small(500.0))
                .color(color)
                .w_full()
                .wrap(),
        )
}

fn section(theme: &Theme, title: Msg, body: El) -> El {
    col()
        .w_full()
        .gap(7.0)
        .child(controls::heading(theme, t(title)))
        .child(body)
}

fn separator(theme: &Theme) -> El {
    el().h(1.0).mx(14.0).fill(theme.border).a11y_hidden()
}

fn general(theme: &Theme, state: &State) -> El {
    let view = state.settings.config.editor.view_mode;
    let defaults = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "view-mode",
            t(Msg::DefaultViewRow),
            t(Msg::DefaultViewHelp),
            controls::segments(
                theme,
                t(Msg::DefaultView),
                [
                    ("settings:view-mode:source", t(Msg::ViewSource)),
                    ("settings:view-mode:live", t(Msg::ViewLive)),
                    ("settings:view-mode:reading", t(Msg::ReadingView)),
                ],
                VIEW_MODES.iter().position(|mode| *mode == view),
                |state, index| {
                    let value = VIEW_MODES[index];
                    state.set_setting(&VIEW_MODE, view_mode_value(value).into(), |config| {
                        config.editor.view_mode = value
                    });
                },
            ),
        ))
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "language",
            t(Msg::Language),
            t(Msg::LanguageHelp),
            controls::dropdown_trigger(
                theme,
                Menu::Language.trigger(),
                t(Msg::Language),
                language_label(state.settings.config.general.language),
                state.settings.open_menu == Some(Menu::Language),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::Language);
            }),
        ));
    let vault = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "vault-folder",
            t(Msg::VaultFolder),
            t(Msg::VaultFolderHelp),
            controls::static_value(theme, &state.vault_root().display().to_string()),
        ))
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "settings-file",
            t(Msg::SettingsFile),
            t(Msg::SettingsFileHelp),
            controls::static_value(theme, core_config::VAULT_SETTINGS_PATH),
        ));
    col()
        .w_full()
        .gap(18.0)
        .child(section(theme, Msg::SettingsDefaults, defaults))
        .child(section(theme, Msg::SettingsVault, vault))
}

fn editor(theme: &Theme, state: &State) -> El {
    let editor = &state.settings.config.editor;
    let size = editor.font_size;
    let line_height = editor.line_height;
    let width = editor.line_width;
    let readable = editor.readable_line_length;
    let text = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "font-size",
            t(Msg::FontSize),
            t(Msg::FontSizeHelp),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:font-size",
                    label: t(Msg::FontSize),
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
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "line-height",
            t(Msg::LineHeight),
            t(Msg::LineHeightHelp),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:line-height",
                    label: t(Msg::LineHeight),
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
        ));
    let layout = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "readable-line-length",
            t(Msg::ReadableLineLength),
            t(Msg::ReadableLineLengthHelp),
            controls::toggle(
                theme,
                "settings:toggle:readable-line-length",
                t(Msg::ReadableLineLength),
                readable,
                move |state| {
                    let next = !state.settings.config.editor.readable_line_length;
                    state.set_setting(&READABLE_LINE_LENGTH, next.into(), |config| {
                        config.editor.readable_line_length = next;
                    });
                },
            ),
        ))
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "line-width",
            t(Msg::LineWidth),
            t(Msg::LineWidthHelp),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:line-width",
                    label: t(Msg::LineWidth),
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
        ));
    col()
        .w_full()
        .gap(18.0)
        .child(section(theme, Msg::SettingsNoteText, text))
        .child(section(theme, Msg::SettingsPageLayout, layout))
}

fn files(theme: &Theme, state: &State) -> El {
    let files = &state.settings.config.files;
    let location = files.new_note_location;
    let link = files.link_format;
    let location_trigger = Menu::NewNoteLocation.trigger();
    let link_trigger = Menu::LinkFormat.trigger();
    let folders = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "new-note-location",
            t(Msg::NewNoteLocation),
            t(Msg::NewNoteLocationHelp),
            controls::dropdown_trigger(
                theme,
                location_trigger,
                t(Msg::NewNoteLocation),
                new_note_location_label(location),
                state.settings.open_menu == Some(Menu::NewNoteLocation),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                open_menu(state, tx, Menu::NewNoteLocation);
            }),
        ))
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "new-note-folder",
            t(Msg::NewNoteFolder),
            t(Msg::NewNoteFolderHelp),
            controls::text_field(
                theme,
                "settings:text:new-note-folder",
                t(Msg::NewNoteFolder),
                &state.settings.new_note_folder,
                t(Msg::NewNoteFolderExample),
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
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "attachment-folder",
            t(Msg::AttachmentFolder),
            t(Msg::AttachmentFolderHelp),
            controls::text_field(
                theme,
                "settings:text:attachment-folder",
                t(Msg::AttachmentFolder),
                &state.settings.attachment_folder,
                t(Msg::AttachmentFolderExample),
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
        ));
    let links = controls::card(theme).child(controls::setting_row(
        theme,
        "link-format",
        t(Msg::LinkFormat),
        t(Msg::LinkFormatHelp),
        controls::dropdown_trigger(
            theme,
            link_trigger,
            t(Msg::LinkFormat),
            link_format_label(link),
            state.settings.open_menu == Some(Menu::LinkFormat),
        )
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            open_menu(state, tx, Menu::LinkFormat);
        }),
    ));
    col()
        .w_full()
        .gap(18.0)
        .child(section(theme, Msg::SettingsFolders, folders))
        .child(section(theme, Msg::SettingsLinks, links))
}

fn appearance(theme: &Theme, state: &State, system_dark: bool) -> El {
    match state.settings.studio.section {
        palette::Section::Typography => return fonts::view(theme, state),
        palette::Section::Studio => return palette::editor(theme, state, system_dark),
        palette::Section::Themes => {}
    }
    let appearance = &state.settings.config.appearance;
    let obsidian = matches!(
        state.settings.active_theme_id(system_dark),
        core_config::DEFAULT_THEME | "obsidian-light"
    );
    col()
        .w_full()
        .gap(16.0)
        .child(
            controls::card(theme).child(controls::setting_row(
                theme,
                "theme-mode",
                t(Msg::ColorScheme),
                t(Msg::ColorSchemeHelp),
                // The mode only colors the Obsidian palettes; another palette carries its own,
                // so it shows no selection until Dark, Light or System switches back.
                controls::segments(
                    theme,
                    t(Msg::ColorScheme),
                    [
                        ("settings:mode:dark", t(Msg::SchemeDark)),
                        ("settings:mode:light", t(Msg::SchemeLight)),
                        ("settings:mode:system", t(Msg::SchemeSystem)),
                    ],
                    THEME_MODES
                        .iter()
                        .position(|mode| obsidian && *mode == appearance.mode),
                    |state, index| {
                        state.set_color_mode(THEME_MODES[index]);
                    },
                ),
            )),
        )
        .child(palette::gallery(theme, state, system_dark))
}

fn hotkeys(theme: &Theme, state: &State) -> El {
    let platform = Platform::current();
    let conflicts = state.settings.config.hotkeys.conflicts(platform);
    let filter = state.settings.hotkey_filter.text.trim().to_lowercase();
    let capture = state.settings.hotkey_capture.clone();
    let defaults = core_config::Keybindings::defaults();

    let mut view = col()
        .key("settings:hotkeys-page")
        .focusable(true)
        .w_full()
        .gap(13.0)
        // While a shortcut is being recorded this page takes the chord and nothing else sees it:
        // Escape cancels, a key with modifiers becomes the new shortcut, and modifier-only
        // presses keep waiting.
        .on_key(|state: &mut State, event: &rune::KeyEvent, tx: &mut Tx| {
            if state.settings.hotkey_capture.is_none() {
                return false;
            }
            if event.key == rune::Key::Escape && event.mods == rune::Mods::default() {
                state.cancel_hotkey_capture(tx);
                return true;
            }
            if let Some(chord) = crate::binding_chord(event) {
                state.record_hotkey(chord);
            }
            true
        })
        .child(
            row()
                .w_full()
                .gap(9.0)
                .items_center()
                .child(icon(&icons::SEARCH, 15.0).color(theme.text_muted))
                .child(
                    controls::text_field(
                        theme,
                        "settings:hotkeys-search",
                        t(Msg::SearchHotkeys),
                        &state.settings.hotkey_filter,
                        t(Msg::SearchHotkeys),
                        true,
                        |state| &mut state.settings.hotkey_filter,
                        |_state| {},
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    widgets::button(
                        theme,
                        "settings:hotkeys-restore-all",
                        t(Msg::RestoreAllHotkeys),
                        widgets::Tier::Ghost,
                    )
                    .on_press(|state: &mut State| state.restore_all_hotkeys()),
                ),
        );

    if let Some(capture) = &capture {
        view = view.child(
            row()
                .key("settings:hotkey-recording")
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(8.0)
                .items_center()
                .radius(7.0)
                .fill(theme.accent_soft)
                .border(
                    1.0,
                    theme.accent.alpha(if theme.dark { 0.45 } else { 0.32 }),
                )
                .child(icon(&icons::KEYBOARD, 15.0).color(theme.accent))
                .child(
                    text(i18n::fill(
                        Msg::HotkeyCapturing,
                        &command_label(state, &capture.command),
                    ))
                    .font(theme.ui(500.0))
                    .color(theme.text_normal)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
                )
                .child(
                    text(t(Msg::HotkeyRecording))
                        .font(theme.ui_small(400.0))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        );
    }

    if !conflicts.is_empty() {
        let mut box_ = col()
            .key("settings:hotkey-conflicts")
            .w_full()
            .my(8.0)
            .px(12.0)
            .py(8.0)
            .gap(4.0)
            .radius(7.0)
            .fill(theme.warning.alpha(0.09))
            .border(1.0, theme.warning.alpha(0.40))
            .child(
                text(i18n::fill(
                    if conflicts.len() == 1 {
                        Msg::ConflictingHotkey
                    } else {
                        Msg::ConflictingHotkeys
                    },
                    &conflicts.len().to_string(),
                ))
                .font(theme.ui(500.0))
                .color(theme.warning)
                .w_full(),
            );
        for (index, conflict) in conflicts.iter().enumerate() {
            box_ = box_.child(
                text(conflict.to_string())
                    .key(format!("settings:hotkey-conflict:{index}"))
                    .font(theme.ui_small(400.0))
                    .color(theme.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        view = view.child(box_);
    }

    let groups = [
        Msg::HotkeyNavigation,
        Msg::HotkeyNotes,
        Msg::HotkeyWorkspace,
        Msg::HotkeyOther,
    ];
    let mut cards: Vec<_> = groups
        .iter()
        .map(|_| controls::card(theme).py(3.0))
        .collect();
    let mut counts = [0; 4];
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
        let group = match id.split_once(':').map(|(prefix, _)| prefix) {
            Some("switcher" | "command-palette" | "global-search" | "graph") => 0,
            Some("file-explorer" | "daily-notes" | "markdown" | "editor") => 1,
            Some("workspace" | "app" | "sync") => 2,
            _ => 3,
        };
        let label = if name == id {
            &name
        } else {
            name.split_once(": ")
                .map_or(name.as_str(), |(_, label)| label)
        };
        let recording = capture
            .as_ref()
            .is_some_and(|capture| capture.command == id);
        // Every row offers Change; clearing and restoring appear once the command no longer
        // matches its default, so a vault with stock shortcuts shows caps and one action.
        let mut chips = hotkey_chips(theme, state, &id, &shown, recording);
        chips = chips.child(
            widgets::button_at(
                theme,
                &format!("settings:hotkey-rebind:{id}"),
                t(Msg::RebindHotkey),
                widgets::Tier::Secondary,
                26.0,
            )
            .on_press_tx({
                let id = id.clone();
                move |state: &mut State, tx: &mut Tx| state.begin_hotkey_capture(&id, None, tx)
            }),
        );
        if bindings != defaults.bindings_for(&id) {
            if !bindings.is_empty() {
                chips = chips.child(
                    widgets::row_action(
                        theme,
                        &format!("settings:hotkey-clear:{id}"),
                        t(Msg::ClearHotkey),
                        &icons::CLOSE,
                    )
                    .on_press_tx({
                        let id = id.clone();
                        move |state: &mut State, _: &mut Tx| state.clear_hotkey(&id)
                    }),
                );
            }
            chips = chips.child(
                widgets::row_action(
                    theme,
                    &format!("settings:hotkey-reset:{id}"),
                    t(Msg::RestoreHotkey),
                    &icons::SYNC,
                )
                .on_press_tx({
                    let id = id.clone();
                    move |state: &mut State, _: &mut Tx| state.restore_hotkey(&id)
                }),
            );
        }
        let mut card = std::mem::replace(&mut cards[group], el());
        if counts[group] > 0 {
            card = card.child(separator(theme));
        }
        cards[group] = card.child(controls::setting_row(theme, &id, label, "", chips));
        counts[group] += 1;
    }
    for ((group, card), count) in groups.into_iter().zip(cards).zip(counts) {
        if count > 0 {
            view = view.child(section(theme, group, card));
        }
    }
    if counts.iter().sum::<usize>() == 0 {
        view = view.child(
            controls::card(theme).padding(14.0).child(
                text(t(Msg::NoHotkeysFound))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted),
            ),
        );
    }
    view
}

/// The name a command shows under, for the recording banner.
fn command_label(state: &State, id: &str) -> String {
    hotkey_commands(state)
        .into_iter()
        .find(|(command, _)| command == id)
        .map(|(_, name)| {
            name.split_once(": ")
                .map_or(name.clone(), |(_, label)| label.to_owned())
        })
        .unwrap_or_else(|| id.to_owned())
}

/// The shortcuts of one command as clickable caps, then the add action. Pressing a cap records a
/// replacement for exactly that shortcut.
fn hotkey_chips(theme: &Theme, state: &State, id: &str, shown: &[String], recording: bool) -> El {
    let capture = state.settings.hotkey_capture.as_ref();
    let mut chips = row().gap(5.0).items_center();
    for (index, binding) in shown.iter().enumerate() {
        let command = id.to_owned();
        let active = recording && capture.is_some_and(|capture| capture.index == Some(index));
        chips = chips.child(
            row()
                .key(format!("settings:hotkey:{id}:key:{index}"))
                .role("button")
                .label(format!("{} {binding}", t(Msg::RebindHotkey)))
                .focusable(true)
                .press_on_return()
                .h(22.0)
                .px(7.0)
                .items_center()
                .radius(5.0)
                .fill(if active {
                    theme.accent_soft
                } else {
                    theme.tint
                })
                .border(
                    1.0,
                    if active {
                        theme.accent.alpha(0.55)
                    } else {
                        theme.border
                    },
                )
                .hover_fill(theme.item_hover)
                .hover_border(theme.text_faint)
                .press_scale(0.97)
                .focus_border(theme.accent)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.begin_hotkey_capture(&command, Some(index), tx)
                })
                .child(
                    text(binding.clone())
                        .font(theme.mono_at(11.0))
                        .color(if active {
                            theme.accent
                        } else {
                            theme.text_normal
                        })
                        .nowrap(),
                ),
        );
    }
    chips
}

/// Every command the hotkeys page lists: the app's known commands first, then ids that only the
/// settings file mentions, sorted by name as Obsidian does.
fn hotkey_commands(state: &State) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = commands()
        .iter()
        .map(|command| (command.id.to_owned(), t(command.name).to_owned()))
        .collect();
    for (id, _) in state.settings.config.hotkeys.iter() {
        if !entries.iter().any(|(known, _)| known == id) {
            let name = state
                .commands
                .iter()
                .find(|command| command.id == id)
                .map_or(id, |command| command.title());
            entries.push((id.to_owned(), name.to_owned()));
        }
    }
    entries.sort_by_key(|(_, name)| name.to_lowercase());
    entries
}

/// Opens a dropdown and puts focus on its selected option, so arrow keys and Return work
/// without reaching for the pointer.
pub(super) fn open_menu(state: &mut State, tx: &mut Tx, menu: Menu) {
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
    let menu_el = controls::dropdown_menu(
        theme,
        menu.trigger(),
        menu.label(),
        &entries,
        move |state, tx, index| pick(menu, state, tx, index),
    );
    // Font families carry long names, so their menu gets room before it truncates.
    match menu {
        Menu::Font(_) => menu_el.min_w(300.0),
        _ => menu_el,
    }
}

/// The options of the open dropdown, in the order the enum lists them.
pub fn options(menu: Menu, state: &State) -> Vec<(String, bool)> {
    let config = &state.settings.config;
    match menu {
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
        Menu::Language => LANGUAGES
            .iter()
            .map(|language| {
                (
                    language_label(*language).to_owned(),
                    *language == config.general.language,
                )
            })
            .collect(),
        Menu::Font(target) => fonts::options(state, target),
    }
}

/// Applies the option the user picked and writes the one key that changed.
pub fn pick(menu: Menu, state: &mut State, tx: &mut Tx, index: usize) {
    tx.focus(menu.trigger(), true);
    match menu {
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
        Menu::Language => {
            let Some(value) = LANGUAGES.get(index).copied() else {
                return;
            };
            state.set_setting(&LANGUAGE, language_value(value).into(), |config| {
                config.general.language = value;
            });
        }
        Menu::Font(target) => fonts::pick(state, target, index),
    }
}

fn language_label(value: Language) -> &'static str {
    match value {
        Language::Auto => t(Msg::LanguageAuto),
        Language::En => t(Msg::LanguageEnglish),
        Language::Es => t(Msg::LanguageSpanish),
    }
}

fn language_value(value: Language) -> &'static str {
    match value {
        Language::Auto => "auto",
        Language::En => "en",
        Language::Es => "es",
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
        NewNoteLocation::Root => t(Msg::LocationRoot),
        NewNoteLocation::Current => t(Msg::LocationCurrent),
        NewNoteLocation::Folder => t(Msg::LocationFolder),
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
        LinkFormat::Wikilink => t(Msg::LinkWikilink),
        LinkFormat::Markdown => t(Msg::LinkMarkdown),
    }
}

fn link_format_value(value: LinkFormat) -> &'static str {
    match value {
        LinkFormat::Wikilink => "wikilink",
        LinkFormat::Markdown => "markdown",
    }
}
