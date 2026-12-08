//! The six settings pages, their open hairline sections and the dropdown menus they own.

use core_config::{
    HotkeyPreset, Language, LinkFormat, MotionPreference, NewNoteLocation, Platform, ViewMode,
};
use rune::{Color, El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::State;
use crate::i18n::{self, Msg, t};
use crate::icons;
use crate::settings::controls::{self, Slider};
use crate::settings::search;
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
const PRESETS: [HotkeyPreset; 2] = [HotkeyPreset::Obsidian, HotkeyPreset::VsCode];
const MOTIONS: [MotionPreference; 3] = [
    MotionPreference::Full,
    MotionPreference::Reduced,
    MotionPreference::Off,
];

/// The content column: a page header that holds the page's own actions, then everything the
/// page scrolls. While the global search holds a query, the results replace the page.
pub fn content(theme: &Theme, state: &State, system_dark: bool) -> El {
    let settings = &state.settings;
    let page = settings.page;
    let query = search::query(state);
    let searching = !query.is_empty();
    let hits = if searching {
        search::matches(state, &query)
    } else {
        Vec::new()
    };
    let studio = if page == Page::Appearance
        && settings.studio.section == palette::Section::Studio
        && !searching
    {
        palette::studio(theme, state, system_dark)
    } else {
        None
    };

    let header = if searching {
        row()
            .w_full()
            .px(theme::SETTINGS_PAD)
            .pt(28.0)
            .pb(14.0)
            .child(search::header(theme, state, hits.len()))
    } else {
        page_header(theme, state, page, studio.as_ref())
    };

    let mut body = col().w_full().min_w(0.0).gap(20.0);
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
    let rows = if searching {
        if hits.is_empty() {
            el()
        } else {
            search::view(theme, &hits)
        }
    } else {
        match page {
            Page::General => general(theme, state),
            Page::Editor => editor(theme, state),
            Page::Files => files(theme, state),
            Page::Appearance => appearance(theme, state, system_dark, studio.map(|s| s.body)),
            Page::Study => crate::settings::study::view(theme, state),
            Page::Ai => crate::settings::ai::view(theme, state),
            Page::Vim => crate::settings::vim::view(theme, state),
            Page::Hotkeys => hotkeys(theme, state),
        }
    };
    let scroll_key = if searching {
        "settings:scroll:search".to_owned()
    } else {
        format!(
            "settings:scroll:{:?}:{}",
            settings.studio.section,
            page.key()
        )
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
                .key(scroll_key)
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(ScrollSpec::default())
                .child(body.child(rows).px(theme::SETTINGS_PAD).pt(16.0).pb(30.0)),
        )
}

/// Title, one-line subtitle and, on the pages that own one, an action group on the right line.
fn page_header(theme: &Theme, state: &State, page: Page, studio: Option<&palette::Studio>) -> El {
    let mut header = row()
        .w_full()
        .px(theme::SETTINGS_PAD)
        .pt(24.0)
        .pb(14.0)
        .gap(16.0)
        .items_center();
    let (title, subtitle) = match studio {
        Some(studio) => (studio.title.clone(), studio.subtitle.clone()),
        None => (page.title().to_owned(), page.subtitle().to_owned()),
    };
    let actions = match (studio, page) {
        (Some(_), _) => Some(palette::studio_actions(theme, state)),
        (None, Page::Appearance) => Some(palette::tabs(theme, state)),
        _ => None,
    };
    header = header.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .pr(36.0)
            .items_start()
            .child(
                text(title)
                    .key("settings:title")
                    .font(theme.ui_at(20.0, 600.0).lh(26.0))
                    .color(theme.text_normal)
                    .w_full()
                    .truncate(),
            )
            .child(
                text(subtitle)
                    .font(theme.ui_at(12.5, 400.0).lh(17.0))
                    .color(theme.text_muted)
                    .w_full()
                    .truncate(),
            ),
    );
    if let Some(actions) = actions {
        header = header.child(actions.mr(24.0));
    }
    header
}

/// A quiet inline notice: a tinted strip, never a card.
fn banner(theme: &Theme, key: &str, message: &str, color: Color) -> El {
    row()
        .key(key)
        .w_full()
        .px(12.0)
        .py(8.0)
        .items_start()
        .radius(7.0)
        .fill(color.alpha(if theme.dark { 0.10 } else { 0.07 }))
        .child(
            text(message.to_owned())
                .font(theme.ui_at(12.0, 500.0).lh(17.0))
                .color(color)
                .w_full()
                .wrap(),
        )
}

fn general(theme: &Theme, state: &State) -> El {
    let view = state.settings.config.editor.view_mode;
    let defaults = controls::section(theme, t(Msg::SettingsDefaults))
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .build();
    let vault = controls::section(theme, t(Msg::SettingsVault))
        .row(
            theme,
            controls::setting_row(
                theme,
                "vault-folder",
                t(Msg::VaultFolder),
                t(Msg::VaultFolderHelp),
                controls::static_value(theme, &state.vault_root().display().to_string()),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "settings-file",
                t(Msg::SettingsFile),
                t(Msg::SettingsFileHelp),
                controls::static_value(theme, core_config::VAULT_SETTINGS_PATH),
            ),
        )
        .build();
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(defaults)
        .child(vault)
}

fn editor(theme: &Theme, state: &State) -> El {
    let editor = &state.settings.config.editor;
    let size = editor.font_size;
    let line_height = editor.line_height;
    let width = editor.line_width;
    let readable = editor.readable_line_length;
    let text = controls::section(theme, t(Msg::SettingsNoteText))
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .row(
            theme,
            controls::setting_row(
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
                    |state, value| {
                        state.preview_setting(|config| config.editor.line_height = value)
                    },
                    |state, value| {
                        state.set_setting(&LINE_HEIGHT, value.into(), |config| {
                            config.editor.line_height = value;
                        });
                    },
                ),
            ),
        )
        .build();
    let layout = controls::section(theme, t(Msg::SettingsPageLayout))
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .build();
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(text)
        .child(layout)
}

fn files(theme: &Theme, state: &State) -> El {
    let files = &state.settings.config.files;
    let location = files.new_note_location;
    let link = files.link_format;
    let location_trigger = Menu::NewNoteLocation.trigger();
    let link_trigger = Menu::LinkFormat.trigger();
    let folders = controls::section(theme, t(Msg::SettingsFolders))
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .row(
            theme,
            controls::setting_row(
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
                            state.set_setting(
                                &NEW_NOTE_FOLDER,
                                value.clone().into(),
                                move |config| {
                                    config.files.new_note_folder = value;
                                },
                            );
                        }
                    },
                )
                .w(260.0),
            ),
        )
        .row(
            theme,
            controls::setting_row(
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
                )
                .w(260.0),
            ),
        )
        .build();
    let links = controls::section(theme, t(Msg::SettingsLinks))
        .row(
            theme,
            controls::setting_row(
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
            ),
        )
        .build();
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(folders)
        .child(links)
}

fn appearance(theme: &Theme, state: &State, system_dark: bool, studio: Option<El>) -> El {
    if let Some(body) = studio {
        return body;
    }
    let page = match state.settings.studio.section {
        palette::Section::Typography => fonts::view(theme, state),
        palette::Section::Studio | palette::Section::Themes => {
            palette::gallery(theme, state, system_dark)
        }
    };
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(page)
        .child(motion(theme, state))
}

/// How much the interface animates, under both Appearance tabs.
fn motion(theme: &Theme, state: &State) -> El {
    let current = state.settings.config.appearance.motion;
    // One row needs no eyebrow repeating its own name: a hairline sets it off the gallery.
    col()
        .w_full()
        .min_w(0.0)
        .child(controls::divider(theme))
        .child(controls::setting_row(
            theme,
            "motion",
            t(Msg::SettingsMotion),
            t(Msg::SettingsMotionSummary),
            controls::segments(
                theme,
                t(Msg::SettingsMotion),
                [
                    ("settings:motion:full", t(Msg::MotionFull)),
                    ("settings:motion:reduced", t(Msg::MotionReduced)),
                    ("settings:motion:off", t(Msg::MotionOff)),
                ],
                MOTIONS.iter().position(|motion| *motion == current),
                |state, index| state.set_motion_preference(MOTIONS[index]),
            ),
        ))
}

fn hotkeys_actions(theme: &Theme, state: &State) -> El {
    let search_box = el()
        .grow(1.0)
        .min_w(0.0)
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
            .w_full()
            .h(32.0)
            .pl(30.0)
            .pr(10.0),
        )
        .child(
            icon(&icons::SEARCH, 13.0)
                .color(theme.text_faint)
                .pin(Some(10.0), Some(9.5), None, None)
                .a11y_hidden(),
        );
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(search_box)
        .child(
            widgets::button_at(
                theme,
                "settings:hotkeys-restore-all",
                t(Msg::RestoreAllHotkeys),
                widgets::Tier::Secondary,
                32.0,
            )
            .on_press(|state: &mut State| state.restore_all_hotkeys()),
        )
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
        .gap(theme::SETTINGS_SECTION_GAP)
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
        });

    if let Some(capture) = &capture {
        view = view.child(
            row()
                .key("settings:hotkey-recording")
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(8.0)
                .items_center()
                .radius(7.0)
                .fill(theme.accent_soft)
                .child(icon(&icons::KEYBOARD, 14.0).color(theme.accent))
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
        let mut notice = col()
            .key("settings:hotkey-conflicts")
            .w_full()
            .px(10.0)
            .py(8.0)
            .gap(3.0)
            .radius(7.0)
            .fill(theme.warning.alpha(0.08))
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
            notice = notice.child(
                text(conflict.to_string())
                    .key(format!("settings:hotkey-conflict:{index}"))
                    .font(theme.ui_small(400.0))
                    .color(theme.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        view = view.child(notice);
    }

    view = view.child(hotkeys_actions(theme, state));
    view = view.child(preset_section(theme, state));

    let groups = [
        Msg::HotkeyNavigation,
        Msg::HotkeyNotes,
        Msg::HotkeyWorkspace,
        Msg::HotkeyOther,
    ];
    let mut rows: [Vec<El>; 4] = Default::default();
    let mut any = false;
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
        let label = name
            .split_once(": ")
            .map_or(name.as_str(), |(_, label)| label);
        let recording = capture
            .as_ref()
            .is_some_and(|capture| capture.command == id);
        any = true;
        rows[group].push(hotkey_row(
            theme,
            &id,
            label,
            &shown,
            recording,
            bindings != defaults.bindings_for(&id),
        ));
    }
    for (group, rows) in groups.into_iter().zip(rows) {
        if rows.is_empty() {
            continue;
        }
        let mut section = controls::section(theme, t(group));
        for row in rows {
            section = section.row(theme, row);
        }
        view = view.child(section.build());
    }
    if !any {
        view = view.child(
            text(t(Msg::NoHotkeysFound))
                .font(theme.ui(400.0))
                .color(theme.text_muted),
        );
    }
    view
}

/// Replaces every shortcut with a preset. The preset the map matches reads as selected.
fn preset_section(theme: &Theme, state: &State) -> El {
    let current = &state.settings.config.hotkeys;
    let selected = PRESETS
        .iter()
        .position(|preset| *current == core_config::Keybindings::for_preset(*preset));
    controls::section(theme, t(Msg::HotkeyPresetSection))
        .row(
            theme,
            controls::setting_row(
                theme,
                "hotkeys-preset",
                t(Msg::HotkeyPresetLabel),
                t(Msg::HotkeyPresetSummary),
                controls::segments(
                    theme,
                    t(Msg::HotkeyPresetLabel),
                    [
                        ("settings:hotkeys-preset:obsidian", t(Msg::PresetObsidian)),
                        ("settings:hotkeys-preset:vscode", t(Msg::PresetVsCode)),
                    ],
                    selected,
                    |state, index| state.apply_hotkey_preset(PRESETS[index]),
                ),
            ),
        )
        .build()
}

/// One command line: the name, then shortcut caps that record a replacement where they are
/// pressed. The row itself also starts a recording, so the target is never a column of buttons.
fn hotkey_row(
    theme: &Theme,
    id: &str,
    label: &str,
    shown: &[String],
    recording: bool,
    modified: bool,
) -> El {
    let command = id.to_owned();
    let has_binding = !shown.is_empty();
    let mut caps = row().gap(5.0).items_center();
    if recording {
        caps = caps.child(recording_cap(theme));
    } else {
        for (index, binding) in shown.iter().enumerate() {
            let command = command.clone();
            caps = caps.child(
                cap(
                    theme,
                    &format!("settings:hotkey:{id}:key:{index}"),
                    binding,
                    false,
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.begin_hotkey_capture(&command, Some(index), tx)
                }),
            );
        }
        if !has_binding {
            let command = command.clone();
            caps = caps.child(
                cap(
                    theme,
                    &format!("settings:hotkey:{id}:key:0"),
                    t(Msg::NotBound),
                    true,
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.begin_hotkey_capture(&command, None, tx)
                }),
            );
        }
    }
    let mut actions = None;
    if modified && !recording {
        let mut group = row().gap(2.0).items_center();
        let clear = id.to_owned();
        group = group.child(
            quiet_action(
                theme,
                &format!("settings:hotkey-clear:{id}"),
                t(Msg::ClearHotkey),
                &icons::CLOSE,
            )
            .on_press_tx(move |state: &mut State, _: &mut Tx| state.clear_hotkey(&clear)),
        );
        let restore = id.to_owned();
        group = group.child(
            quiet_action(
                theme,
                &format!("settings:hotkey-reset:{id}"),
                t(Msg::RestoreHotkey),
                &icons::SYNC,
            )
            .on_press_tx(move |state: &mut State, _: &mut Tx| state.restore_hotkey(&restore)),
        );
        actions = Some(group);
    }
    let append = !has_binding;
    let mut line = row()
        .key(format!("settings:row:{id}"))
        .min_h(40.0)
        .mx(-8.0)
        .px(8.0)
        .py(7.0)
        .gap(12.0)
        .items_center()
        .radius(7.0)
        .fill(if recording {
            theme.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.997)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.begin_hotkey_capture(&command, if append { None } else { Some(0) }, tx)
        })
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help(label),
        )
        .child(caps);
    if let Some(actions) = actions {
        line = line.child(actions);
    }
    line
}

/// A shortcut cap in Obsidian `<kbd>` style: bound shortcuts stand out on a raised keycap,
/// while unbound slots stay quiet until hovered.
fn cap(theme: &Theme, key: &str, binding: &str, unbound: bool) -> El {
    let bound_fill = if theme.dark {
        theme::hex("#2c2b29")
    } else {
        theme.bg_elevated
    };
    let bound_border = if theme.dark {
        theme::hex("#504945")
    } else {
        theme.modal_border
    };
    row()
        .key(key)
        .role("button")
        .label(format!("{} {binding}", t(Msg::RebindHotkey)))
        .focusable(true)
        .press_on_return()
        .cursor(rune::Cursor::Pointer)
        .h(25.0)
        .px(9.0)
        .items_center()
        .radius(5.0)
        .fill(if unbound {
            Color::TRANSPARENT
        } else {
            bound_fill
        })
        .border(
            1.0,
            if unbound {
                theme.border.alpha(0.55)
            } else {
                bound_border
            },
        )
        .hover_fill(if unbound {
            theme.item_hover
        } else {
            theme.control_hover
        })
        .hover_border(theme.accent)
        .press_scale(0.96)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .focus_border(theme.accent)
        .child(
            text(binding.to_owned())
                .font(if unbound {
                    theme.ui_at(11.0, 400.0)
                } else {
                    theme.mono_at(11.5)
                })
                .color(if unbound {
                    theme.text_faint
                } else {
                    theme.text_normal
                })
                .nowrap(),
        )
}

/// The cap that shows where the next chord lands.
fn recording_cap(theme: &Theme) -> El {
    row()
        .key("settings:hotkey-record-cap")
        .role("status")
        .label(t(Msg::HotkeyRecording))
        .h(24.0)
        .px(8.0)
        .items_center()
        .radius(5.0)
        .fill(theme.accent)
        .child(
            text(t(Msg::HotkeyRecordCap))
                .font(theme.ui_at(11.0, 500.0))
                .color(theme.on_accent)
                .nowrap(),
        )
}

/// A 22-point icon action that only appears on changed rows.
fn quiet_action(theme: &Theme, key: &str, label: &str, glyph: &'static rune::Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .size(22.0, 22.0)
        .center()
        .radius(5.0)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.92)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .child(icon(glyph, 12.0).color(theme.text_faint))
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

/// Every command the hotkeys page lists: the app's known commands first, then ids that only the
/// settings file mentions, sorted by name as Obsidian does.
pub(super) fn hotkey_commands(state: &State) -> Vec<(String, String)> {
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
        Menu::AiModel => crate::settings::ai::model_options(state),
        Menu::AiProvider => crate::settings::ai::provider_options(state),
        Menu::AiMode => crate::settings::ai::mode_options(state),
        Menu::AiPedagogy => crate::settings::ai::pedagogy_options(state),
        Menu::AiFlashcardTarget => crate::settings::ai::flashcard_target_options(state),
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
        Menu::AiModel => crate::settings::ai::pick_model(state, index),
        Menu::AiProvider => crate::settings::ai::pick_provider(state, index),
        Menu::AiMode => crate::settings::ai::pick_mode(state, index),
        Menu::AiPedagogy => crate::settings::ai::pick_pedagogy(state, index),
        Menu::AiFlashcardTarget => crate::settings::ai::pick_flashcard_target(state, index),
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

#[cfg(test)]
mod preset_motion_tests {
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    use super::*;
    use crate::settings::search;

    fn click(rt: &mut Runtime<State>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing settings control {key}"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.0);
    }

    fn press(rt: &mut Runtime<State>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }

    #[test]
    fn motion_controls_hotkey_presets_and_search_work_end_to_end() {
        let state = State::open_with(vec![crate::fixture::root()], true, false);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);

        click(&mut rt, "settings");
        click(&mut rt, "settings:nav:appearance");
        assert!(rt.find("settings:motion:full").is_some());
        assert!(rt.find("settings:motion:reduced").is_some());
        assert!(rt.find("settings:motion:off").is_some());

        click(&mut rt, "settings:motion:reduced");
        assert_eq!(
            rt.state.settings.config.appearance.motion,
            core_config::MotionPreference::Reduced
        );
        click(&mut rt, "settings:motion:off");
        assert_eq!(
            rt.state.settings.config.appearance.motion,
            core_config::MotionPreference::Off
        );

        click(&mut rt, "settings:nav:hotkeys");
        click(&mut rt, "settings:hotkeys-preset:vscode");
        assert_eq!(
            rt.state
                .settings
                .config
                .hotkeys
                .bindings_for(core_config::commands::COMMAND_PALETTE),
            core_config::Keybindings::for_preset(core_config::HotkeyPreset::VsCode)
                .bindings_for(core_config::commands::COMMAND_PALETTE)
        );
        click(&mut rt, "settings:hotkeys-preset:obsidian");
        assert_eq!(
            rt.state
                .settings
                .config
                .hotkeys
                .bindings_for(core_config::commands::COMMAND_PALETTE),
            core_config::Keybindings::defaults()
                .bindings_for(core_config::commands::COMMAND_PALETTE)
        );

        assert!(
            search::matches(&rt.state, "movimiento")
                .iter()
                .any(|hit| hit.page == crate::settings::Page::Appearance)
        );
        assert!(
            search::matches(&rt.state, "preajuste")
                .iter()
                .any(|hit| hit.page == crate::settings::Page::Hotkeys)
        );

        click(&mut rt, "settings:search");
        for character in "motion".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        assert!(rt.find("settings:search:motion:off").is_some());

        click(&mut rt, "settings:search");
        for _ in 0..6 {
            press(&mut rt, Key::Backspace);
        }
        for character in "preset".chars() {
            press(&mut rt, Key::Text(character.to_string()));
        }
        assert!(rt.find("settings:search:hotkeys-preset:obsidian").is_some());
    }
}
