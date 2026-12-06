//! Theme selection, the palette studio and the live workspace previews they paint.

use core_config::{Rgba, Theme as Palette, ThemeMode};
use rune::{Color, El, TextEdit, Tx, col, el, icon, row, spacer, text};

use crate::State;
use crate::i18n::{Msg, fill, t};
use crate::icons;
use crate::theme::{self, Theme, convert};

use super::SaveRequest;
use super::controls::{self, button, surface, text_field};
use super::picker::Picker;
use super::themes::{CustomTheme, Draft, valid_id};

const THEME_MODES: [ThemeMode; 3] = [ThemeMode::Dark, ThemeMode::Light, ThemeMode::System];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Themes,
    Typography,
    Studio,
}

#[derive(Default)]
pub(super) struct StudioDraft {
    pub section: Section,
    pub picker: Option<Picker>,
    pub hex: TextEdit,
    name: TextEdit,
    naming: Option<Draft>,
    confirming_delete: bool,
    /// The studio lists the note's Markdown roles instead of the interface tokens.
    pub markdown: bool,
}

impl StudioDraft {
    pub fn show_themes(&mut self) {
        self.section = Section::Themes;
        self.naming = None;
        self.confirming_delete = false;
        self.close_picker();
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }
}

/// The studio page's header text and body, built once per frame.
pub(super) struct Studio {
    pub title: String,
    pub subtitle: String,
    pub body: El,
}

pub(super) fn tabs(theme: &Theme, state: &State) -> El {
    let active = state.settings.studio.section;
    let sections = [Section::Themes, Section::Typography];
    let selected = sections.iter().position(|section| {
        *section == active || (*section == Section::Themes && active == Section::Studio)
    });
    controls::segments(
        theme,
        t(Msg::PageAppearance),
        [
            ("settings:themes", t(Msg::Themes)),
            ("settings:typography", t(Msg::Typography)),
        ],
        selected,
        |state, index| {
            let section = if index == 1 {
                Section::Typography
            } else {
                Section::Themes
            };
            state.settings.studio.show_themes();
            state.settings.studio.section = section;
        },
    )
}

fn preset_name(id: &str, default: &'static str) -> &'static str {
    match id {
        "obsidian-dark" => t(Msg::ThemeObsidianDark),
        "obsidian-light" => t(Msg::ThemeObsidianLight),
        _ => default,
    }
}

pub(super) fn gallery(theme: &Theme, state: &State, system_dark: bool) -> El {
    let settings = &state.settings;
    let id = settings.active_theme_id(system_dark);
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    let selected = settings.themes.get(id);
    let obsidian = matches!(id, core_config::DEFAULT_THEME | "obsidian-light");

    let mut built = controls::section(theme, t(Msg::BuiltInThemes));
    if obsidian {
        built = built.action(controls::segments(
            theme,
            t(Msg::ColorScheme),
            [
                ("settings:mode:dark", t(Msg::SchemeDark)),
                ("settings:mode:light", t(Msg::SchemeLight)),
                ("settings:mode:system", t(Msg::SchemeSystem)),
            ],
            THEME_MODES
                .iter()
                .position(|mode| *mode == settings.config.appearance.mode),
            |state, index| state.set_color_mode(THEME_MODES[index]),
        ));
    }
    let mut presets = row().w_full().gap(10.0).items_start();
    for preset in Palette::presets() {
        presets = presets.child(theme_tile(
            theme,
            preset.id,
            preset_name(preset.id, preset.name),
            &Palette::builtin(preset.id).unwrap(),
            id == preset.id,
        ));
    }
    let built = built.block(presets.pt(10.0)).build();

    let mut actions = row().gap(4.0).items_center();
    if selected.is_some() {
        actions = actions
            .child(
                widgets_ghost(theme, "settings:theme:duplicate", t(Msg::DuplicateTheme))
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        begin_name(state, tx, system_dark, true)
                    }),
            )
            .child(
                widgets_ghost(theme, "settings:theme:edit", t(Msg::EditPalette)).on_press_tx(
                    |state: &mut State, tx: &mut Tx| {
                        state.settings.studio.section = Section::Studio;
                        tx.focus("settings:theme:back", true);
                    },
                ),
            );
    }
    actions = actions.child(
        button(theme, "settings:theme:create", t(Msg::CreateTheme), true).on_press_tx(
            move |state: &mut State, tx: &mut Tx| begin_name(state, tx, system_dark, false),
        ),
    );
    let mut custom = controls::section(theme, t(Msg::CustomThemes)).action(actions);
    if settings.studio.naming.is_some() {
        custom = custom.block(name_form(theme, state).pt(10.0));
    }
    if settings.themes.is_empty() {
        custom = custom.block(
            text(t(Msg::ThemeEmpty))
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .pt(10.0)
                .wrap(),
        );
    } else {
        let themes: Vec<_> = settings.themes.iter().collect();
        for chunk in themes.chunks(3) {
            let mut line = row().w_full().gap(10.0).items_start().pt(10.0);
            for (name, custom_theme) in chunk {
                line = line.child(theme_tile(
                    theme,
                    name,
                    name,
                    custom_theme.palette(mode_base),
                    id == name.as_str(),
                ));
            }
            for _ in chunk.len()..3 {
                line = line.child(el().w(0.0).grow(1.0).min_w(0.0));
            }
            custom = custom.block(line);
        }
    }
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(built)
        .child(custom.build())
}

/// A small ghost text button for a secondary theme action.
fn widgets_ghost(theme: &Theme, key: &str, label: &str) -> El {
    crate::widgets::button_at(theme, key, label, crate::widgets::Tier::Ghost, 28.0)
}

/// One palette: a real miniature of the workspace, then its name.
fn theme_tile(theme: &Theme, id: &str, name: &str, palette: &Palette, selected: bool) -> El {
    let id = id.to_owned();
    col()
        .key(format!("settings:preset:{id}"))
        .role("button")
        .label(name)
        .checked(selected)
        .focusable(true)
        .press_on_return()
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .padding(8.0)
        .gap(8.0)
        .radius(theme::SETTINGS_RADIUS)
        .fill(if selected {
            theme
                .bg_elevated
                .mix(theme.accent, if theme.dark { 0.06 } else { 0.04 })
        } else {
            theme.bg_elevated
        })
        .hover_fill(if selected {
            theme
                .bg_elevated
                .mix(theme.accent, if theme.dark { 0.09 } else { 0.06 })
        } else {
            theme
                .bg_elevated
                .mix(theme.text_normal, if theme.dark { 0.03 } else { 0.04 })
        })
        .border(
            if selected { 1.5 } else { 1.0 },
            if selected { theme.accent } else { theme.border },
        )
        .hover_border(if selected {
            theme.accent
        } else {
            theme.text_faint
        })
        .press_scale(0.995)
        .focus_border(theme.text_faint)
        .on_press(move |state: &mut State| state.select_theme(&id))
        .child({
            // The check sits in the preview's corner, so a long name keeps the whole row.
            let thumb = el().w_full().child(preview(palette, 76.0, false));
            if selected {
                thumb.child(
                    el().pin(None, Some(6.0), Some(6.0), None)
                        .size(18.0, 18.0)
                        .radius(9.0)
                        .center()
                        .fill(theme.accent)
                        .border(1.5, theme.bg_elevated)
                        .child(icon(&icons::CHECK, 11.0).color(theme.on_accent))
                        .a11y_hidden(),
                )
            } else {
                thumb
            }
        })
        .child(
            row().w_full().h(32.0).items_center().child(
                text(name.to_owned())
                    .font(theme.ui_at(12.0, 600.0).lh(16.0))
                    .color(theme.text_normal)
                    .w_full()
                    .min_w(0.0)
                    .truncate()
                    .help(name),
            ),
        )
}

/// A miniature of the workspace in a palette: ribbon, sidebar, tab, note, callout and code.
/// The tall version shows enough of the page to read as the studio's live preview.
fn preview(palette: &Palette, height: f32, full: bool) -> El {
    let bg = convert(palette.bg_primary);
    let secondary = convert(palette.bg_secondary);
    let border = convert(palette.border);
    let ink = convert(palette.text_normal);
    let muted = convert(palette.text_muted);
    let accent = convert(palette.accent);
    let link = convert(palette.link);
    let code = convert(palette.code_bg);
    let active = convert(palette.item_active);
    let tab = convert(palette.tab_active);
    let hover = convert(palette.item_hover);
    let md = |role: &str| convert(palette.markdown_color(role).unwrap_or(palette.text_normal));

    let line = |width: f32, height: f32, color: Color| {
        el().w_frac(width)
            .h(height)
            .radius(height / 2.0)
            .fill(color)
    };
    let mut sidebar = col()
        .w_frac(if full { 0.25 } else { 0.27 })
        .h_full()
        .padding(if full { 8.0 } else { 6.0 })
        .gap(if full { 7.0 } else { 5.0 })
        .fill(secondary)
        .border_sides([0.0, 1.0, 0.0, 0.0], border)
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(el().size(6.0, 6.0).radius(3.0).fill(accent))
                .child(line(0.5, 3.0, ink.alpha(0.55))),
        );
    for index in 0..if full { 5 } else { 3 } {
        sidebar = sidebar.child(if index == 1 {
            el().w_full().h(7.0).radius(2.0).fill(active)
        } else if index == 2 {
            line(0.66, 3.0, ink.alpha(0.38))
        } else {
            line(0.5, 3.0, muted.alpha(0.55))
        });
    }

    let tabs = row()
        .w_full()
        .h(if full { 16.0 } else { 10.0 })
        .gap(4.0)
        .items_center()
        .child(
            el().w(if full { 46.0 } else { 30.0 })
                .h(if full { 12.0 } else { 8.0 })
                .radius(2.0)
                .fill(tab)
                .border(1.0, border),
        )
        .child(line(if full { 0.14 } else { 0.2 }, 4.0, muted.alpha(0.5)))
        .child(spacer())
        .child(line(0.06, 4.0, hover));
    let title = row()
        .w_full()
        .gap(3.0)
        .items_center()
        .child(line(0.46, if full { 8.0 } else { 6.0 }, md("title")))
        .child(
            el().w(1.5)
                .h(if full { 10.0 } else { 8.0 })
                .radius(0.75)
                .fill(accent),
        );
    let code_block = col()
        .w_full()
        .h(if full { 34.0 } else { 16.0 })
        .padding(if full { 7.0 } else { 4.0 })
        .gap(3.0)
        .radius(3.0)
        .fill(code)
        .child(line(0.62, 2.5, ink.alpha(0.5)))
        .child(line(0.4, 2.5, md("code_text")));
    let callout = row()
        .w_full()
        .gap(5.0)
        .items_center()
        .child(
            el().w(2.0)
                .h(if full { 18.0 } else { 10.0 })
                .radius(1.0)
                .fill(md("quote_border")),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(line(0.72, 2.5, ink.alpha(0.45)))
                .child(line(0.55, 2.5, ink.alpha(0.32))),
        );
    let mut note = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(if full { 7.0 } else { 5.0 })
        .child(tabs)
        .child(title);
    if full {
        // One line of prose with a bold run, an italic run, a tag pill and a highlight, so each
        // Markdown role shows in its own color as it is edited.
        let run = |width: f32, color: Color| el().w(width).h(2.5).radius(1.25).fill(color);
        let tag = md("tag_text");
        let prose = row()
            .w_full()
            .gap(3.0)
            .items_center()
            .child(run(22.0, ink.alpha(0.4)))
            .child(run(14.0, md("bold")))
            .child(run(10.0, ink.alpha(0.4)))
            .child(run(14.0, md("italic")))
            .child(
                el().w(16.0)
                    .h(6.0)
                    .radius(3.0)
                    .fill(bg.mix(tag, 0.10))
                    .center()
                    .child(run(10.0, tag)),
            )
            .child(
                el().w(18.0)
                    .h(6.0)
                    .radius(1.0)
                    .fill(md("highlight_bg"))
                    .center()
                    .child(run(12.0, ink.alpha(0.6))),
            );
        let heading = |role: &str, width: f32, height: f32| line(width, height, md(role));
        note = note
            .child(line(0.86, 2.5, ink.alpha(0.4)))
            .child(heading("h2", 0.36, 4.5))
            .child(prose)
            .child(line(0.58, 2.5, ink.alpha(0.4)))
            .child(heading("h3", 0.28, 3.5))
            .child(callout)
            .child(line(0.9, 2.5, ink.alpha(0.4)))
            .child(line(0.52, 2.5, ink.alpha(0.4)))
            .child(code_block)
            .child(line(0.3, 2.5, link));
    } else {
        note = note
            .child(line(0.84, 2.5, ink.alpha(0.4)))
            .child(line(0.52, 2.5, ink.alpha(0.4)))
            .child(line(0.34, 2.5, link))
            .child(spacer())
            .child(code_block);
    }
    let body = row().w_full().grow(1.0).min_h(0.0).child(sidebar).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .padding(if full { 10.0 } else { 7.0 })
            .child(note),
    );
    let mut window = col()
        .w_full()
        .h(height)
        .clip_rounded(6.0)
        .radius(6.0)
        .fill(bg)
        .border(1.0, border)
        .a11y_hidden()
        .child(body);
    if full {
        // The app's status bar, so the miniature reads as this workspace, not a generic panel.
        window = window.child(
            row()
                .w_full()
                .h(15.0)
                .px(7.0)
                .gap(6.0)
                .items_center()
                .fill(secondary)
                .border_sides([1.0, 0.0, 0.0, 0.0], border)
                .child(line(0.12, 2.5, muted.alpha(0.65)))
                .child(spacer())
                .child(line(0.05, 2.5, muted.alpha(0.5)))
                .child(line(0.05, 2.5, muted.alpha(0.5)))
                .child(line(0.08, 2.5, accent.alpha(0.7))),
        );
    }
    window
}

pub(super) fn studio(theme: &Theme, state: &State, system_dark: bool) -> Option<Studio> {
    let settings = &state.settings;
    let id = settings.config.appearance.theme.clone();
    let custom = settings.themes.get(&id)?;
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    let active = custom.palette(mode_base);
    let base = custom.base(mode_base);
    let base_label = Palette::presets()
        .iter()
        .find(|preset| preset.id == base)
        .map_or(base, |preset| preset_name(base, preset.name));
    let body = studio_body(theme, state, active, custom, mode_base, system_dark);
    Some(Studio {
        title: id,
        subtitle: fill(Msg::ThemeBasedOn, base_label),
        body,
    })
}

/// The studio's actions, kept on the page header line.
pub(super) fn studio_actions(theme: &Theme, state: &State) -> El {
    let settings = &state.settings;
    let id = &settings.config.appearance.theme;
    let Some(custom) = settings.themes.get(id) else {
        return el();
    };
    let can_write = settings.writable && settings.saver.is_some();
    let status = if custom.pending {
        Msg::ThemeSaving
    } else if custom.draft.is_some() {
        Msg::ThemeUnsaved
    } else {
        Msg::ThemeSaved
    };
    row()
        .gap(8.0)
        .items_center()
        .child(
            back_button(theme).on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.settings.studio.show_themes();
                tx.focus(
                    format!("settings:preset:{}", state.settings.config.appearance.theme),
                    true,
                );
            }),
        )
        .child(
            text(t(status))
                .font(theme.ui_at(11.5, 500.0).lh(16.0))
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(
            button(theme, "settings:theme:save", t(Msg::SaveTheme), true)
                .disabled(!can_write || custom.pending || custom.draft.is_none())
                .on_press(|state: &mut State| save(state)),
        )
}

fn studio_body(
    theme: &Theme,
    state: &State,
    active: &Palette,
    custom: &CustomTheme,
    mode_base: &'static str,
    system_dark: bool,
) -> El {
    let wide = state.window_width >= 1200.0;
    let can_write = state.settings.writable && state.settings.saver.is_some();
    let preview_height = if wide { 300.0 } else { 190.0 };
    let preview_col = if wide {
        col().w(300.0).min_w(300.0)
    } else {
        col().w_full().min_w(0.0)
    };
    let preview_col = preview_col
        .gap(10.0)
        .child(
            text(t(Msg::LivePreview))
                .font(theme.ui_at(12.0, 600.0).lh(16.0))
                .color(theme.text_muted),
        )
        .child(
            surface(theme)
                .key("settings:theme:preview")
                .padding(10.0)
                .child(preview(active, preview_height, true)),
        )
        .child(
            // Long labels (Spanish, a wide UI font) wrap the destructive action onto its own
            // line instead of running into the token column beside the preview.
            row()
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .items_center()
                .justify_between()
                .pt(2.0)
                .child(
                    button(
                        theme,
                        "settings:theme:reset-all",
                        t(Msg::ResetPalette),
                        false,
                    )
                    .on_press(move |state: &mut State| {
                        if let Some(custom) = state
                            .settings
                            .themes
                            .get_mut(&state.settings.config.appearance.theme)
                        {
                            let draft = custom.edit(mode_base);
                            draft.palette = Palette::builtin(&draft.base).unwrap_or_default();
                        }
                    }),
                )
                .child(delete_controls(theme, state, custom, can_write)),
        );
    // Interface tokens and Markdown roles are separate lists, so a heading hue is never
    // mistaken for the brand accent and neither list runs off a small window.
    let markdown = state.settings.studio.markdown;
    let groups: &[Msg] = if markdown {
        &[
            Msg::PaletteHeadings,
            Msg::PaletteEmphasis,
            Msg::PaletteStructure,
        ]
    } else {
        &[
            Msg::PaletteSurfaces,
            Msg::PaletteText,
            Msg::PaletteAccents,
            Msg::PaletteInteractive,
        ]
    };
    let scope = controls::segments(
        theme,
        t(Msg::PaletteColorScope),
        [
            ("settings:theme:scope-interface", t(Msg::PaletteInterface)),
            ("settings:theme:scope-markdown", t(Msg::PaletteMarkdown)),
        ],
        Some(usize::from(markdown)),
        |state, index| {
            state.settings.studio.markdown = index == 1;
            state.settings.studio.close_picker();
        },
    );
    let groups = groups.iter().fold(
        col().grow(1.0).shrink().min_w(0.0).gap(20.0).child(scope),
        |column, group| column.child(token_group(theme, active, *group, system_dark)),
    );
    if wide {
        row()
            .w_full()
            .gap(28.0)
            .items_start()
            .child(preview_col)
            .child(groups)
    } else {
        col().w_full().gap(22.0).child(preview_col).child(groups)
    }
}

fn token_group(theme: &Theme, active: &Palette, group: Msg, system_dark: bool) -> El {
    let mut section = controls::section(theme, t(group));
    for token in Palette::tokens().iter().chain(MARKDOWN_KEYS) {
        let token: &'static str = token;
        let (next, label, _) = token_meta(token);
        if next != group {
            continue;
        }
        let color = key_color(active, token);
        let hex = color.to_hex();
        let rating = key_contrast(active, token).map(|ratio| contrast_pill(theme, ratio));
        // A role without a color of its own says so: it changes with the interface token.
        let follows = markdown_role(token)
            .and_then(|role| active.markdown.get(role))
            .is_some_and(|own| own.is_none());
        let name = if follows {
            format!("{} {hex}, {}", t(label), t(Msg::FollowsInterface))
        } else {
            format!("{} {hex}", t(label))
        };
        section = section.row(
            theme,
            row()
                .key(token_key(token))
                .role("button")
                .label(name)
                .focusable(true)
                .press_on_return()
                .min_h(36.0)
                .mx(-8.0)
                .px(8.0)
                .py(7.0)
                .gap(9.0)
                .items_center()
                .radius(6.0)
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .press_scale(0.997)
                .focus_border(theme.text_faint)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    Picker::open(
                        state,
                        tx,
                        token,
                        active_token_color(state, system_dark, token),
                    )
                })
                .child(swatch(theme, color, 18.0))
                .child(
                    text(t(label))
                        .font(theme.ui(500.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(rating.unwrap_or_else(el))
                .child({
                    let hex = text(hex)
                        .font(theme.mono_at(11.0))
                        .color(if follows {
                            theme.text_faint
                        } else {
                            theme.text_muted
                        })
                        .nowrap()
                        .align(rune::Align::End);
                    if follows {
                        hex.help(t(Msg::FollowsInterface))
                    } else {
                        hex
                    }
                })
                .child(icon(&icons::CHEVRON_RIGHT, 11.0).color(theme.text_faint)),
        );
    }
    section.build()
}

/// The way back from the studio to the gallery: a chevron makes the ghost read as navigation.
fn back_button(theme: &Theme) -> El {
    row()
        .key("settings:theme:back")
        .role("button")
        .label(t(Msg::Themes))
        .focusable(true)
        .press_on_return()
        .h(28.0)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .focus_border(theme.text_faint)
        .child(icon(&icons::ARROW_LEFT, 13.0).color(theme.text_muted))
        .child(
            text(t(Msg::Themes))
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .nowrap(),
        )
}

fn begin_name(state: &mut State, tx: &mut Tx, system_dark: bool, duplicate: bool) {
    let settings = &mut state.settings;
    let id = settings.active_theme_id(system_dark);
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    let custom = settings.themes.get(id);
    let base = custom.map_or(id, |custom| custom.base(mode_base));
    let palette = if duplicate {
        custom.map(|custom| custom.palette(mode_base).clone())
    } else {
        None
    }
    .unwrap_or_else(|| Palette::builtin(base).unwrap_or_default());
    settings.studio.naming = Some(Draft {
        palette,
        base: base.to_owned(),
    });
    settings.studio.name.replace_text("");
    tx.focus("settings:theme:name", true);
}

fn name_form(theme: &Theme, state: &State) -> El {
    let name = state.settings.studio.name.text.trim();
    let valid = valid_id(name) && !state.settings.themes.contains_key(name);
    let guidance = if !name.is_empty() && state.settings.themes.contains_key(name) {
        Msg::ThemeNameTaken
    } else {
        Msg::ThemeNameFormat
    };
    col()
        .w_full()
        .gap(7.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    text_field(
                        theme,
                        "settings:theme:name",
                        t(Msg::ThemeName),
                        &state.settings.studio.name,
                        "field-notes",
                        true,
                        |state| &mut state.settings.studio.name,
                        |_| {},
                    )
                    .grow(1.0)
                    .min_w(0.0)
                    .on_submit(|state: &mut State, tx: &mut Tx| finish_name(state, tx)),
                )
                .child(
                    button(theme, "settings:theme:name-confirm", t(Msg::Continue), true)
                        .disabled(!valid)
                        .on_press_tx(finish_name),
                )
                .child(
                    button(theme, "settings:theme:name-cancel", t(Msg::Cancel), false)
                        .on_press(|state: &mut State| state.settings.studio.naming = None),
                ),
        )
        .child(
            text(t(guidance))
                .font(theme.ui_at(11.5, 400.0).lh(15.0))
                .color(if name.is_empty() || valid {
                    theme.text_muted
                } else {
                    theme.warning
                })
                .wrap(),
        )
}

fn finish_name(state: &mut State, tx: &mut Tx) {
    let name = state.settings.studio.name.text.trim().to_owned();
    if !valid_id(&name) || state.settings.themes.contains_key(&name) {
        return;
    }
    let Some(draft) = state.settings.studio.naming.take() else {
        return;
    };
    state
        .settings
        .themes
        .insert(name.clone(), CustomTheme::new(draft));
    state.select_theme(&name);
    state.settings.studio.section = Section::Studio;
    tx.focus("settings:theme:back", true);
}

pub(super) fn active_token_color(state: &State, system_dark: bool, token: &str) -> Rgba {
    let settings = &state.settings;
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    settings
        .themes
        .get(&settings.config.appearance.theme)
        .map_or(Rgba::rgb(0, 0, 0), |custom| {
            key_color(custom.palette(mode_base), token)
        })
}

/// The Markdown roles as studio keys. An interface token is its own key.
pub(super) const MARKDOWN_KEYS: &[&str] = &[
    "markdown.title",
    "markdown.h1",
    "markdown.h2",
    "markdown.h3",
    "markdown.h4",
    "markdown.h5",
    "markdown.h6",
    "markdown.bold",
    "markdown.italic",
    "markdown.underline",
    "markdown.strike",
    "markdown.code_text",
    "markdown.highlight_bg",
    "markdown.tag_text",
    "markdown.link_underline",
    "markdown.quote_border",
    "markdown.list_marker",
];

/// The Markdown role a studio key names, if it names one.
pub(super) fn markdown_role(key: &str) -> Option<&str> {
    key.strip_prefix("markdown.")
}

/// The color a studio key draws with: a token, or a role resolved against its fallback.
pub(super) fn key_color(palette: &Palette, key: &str) -> Rgba {
    match markdown_role(key) {
        Some(role) => palette.markdown_color(role),
        None => palette.token(key),
    }
    .unwrap_or(Rgba::rgb(0, 0, 0))
}

/// Sets a studio key. A role set to `None` follows its fallback again.
pub(super) fn set_key_color(palette: &mut Palette, key: &str, color: Option<Rgba>) {
    match markdown_role(key) {
        Some(role) => {
            if let Some(slot) = palette.markdown.get_mut(role) {
                *slot = color;
            }
        }
        None => {
            if let (Some(slot), Some(color)) = (palette.token_mut(key), color) {
                *slot = color;
            }
        }
    }
}

/// What a key's color is read against, in Rune's linear light: text on the note, inline code
/// on its surface, a tag on its pill, body text on a highlight. Surfaces and rules have none.
pub(super) fn key_contrast(palette: &Palette, key: &str) -> Option<f32> {
    let (_, _, against) = token_meta(key);
    let color = convert(key_color(palette, key));
    let bg = convert(palette.bg_primary);
    Some(match against {
        Against::None => return None,
        Against::Note => theme::contrast_ratio(color, bg),
        Against::Code => theme::contrast_ratio(color, convert(palette.code_bg)),
        Against::Pill => theme::contrast_ratio(color, bg.mix(color, 0.10)),
        Against::BodyText => theme::contrast_ratio(convert(palette.text_normal), color)
            .max(theme::contrast_ratio(bg, color)),
    })
}

/// The surface a key's contrast pill measures against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Against {
    None,
    Note,
    Code,
    Pill,
    BodyText,
}

pub(super) fn token_key(token: &str) -> String {
    format!("settings:token:{token}")
}

pub(super) fn token_meta(token: &str) -> (Msg, Msg, Against) {
    use Against::{BodyText, Code, Note, Pill};
    use Msg::*;
    let none = Against::None;
    match token {
        "bg_primary" => (PaletteSurfaces, PalettePrimary, none),
        "bg_secondary" => (PaletteSurfaces, PaletteSecondary, none),
        "code_bg" => (PaletteSurfaces, PaletteCode, none),
        "tab_active" => (PaletteSurfaces, PaletteTab, none),
        "text_normal" => (PaletteText, PaletteNormal, Note),
        "text_muted" => (PaletteText, PaletteMuted, Note),
        "text_faint" => (PaletteText, PaletteFaint, Note),
        "accent" => (PaletteAccents, PaletteAccent, Note),
        "link" => (PaletteAccents, PaletteLink, Note),
        "border" => (PaletteInteractive, PaletteBorder, none),
        "item_hover" => (PaletteInteractive, PaletteHover, none),
        "item_active" => (PaletteInteractive, PaletteActive, none),
        "markdown.title" => (PaletteHeadings, MdTitle, Note),
        "markdown.h1" => (PaletteHeadings, MdH1, Note),
        "markdown.h2" => (PaletteHeadings, MdH2, Note),
        "markdown.h3" => (PaletteHeadings, MdH3, Note),
        "markdown.h4" => (PaletteHeadings, MdH4, Note),
        "markdown.h5" => (PaletteHeadings, MdH5, Note),
        "markdown.h6" => (PaletteHeadings, MdH6, Note),
        "markdown.bold" => (PaletteEmphasis, MdBold, Note),
        "markdown.italic" => (PaletteEmphasis, MdItalic, Note),
        "markdown.underline" => (PaletteEmphasis, MdUnderline, Note),
        "markdown.strike" => (PaletteEmphasis, MdStrike, Note),
        "markdown.code_text" => (PaletteEmphasis, MdCode, Code),
        "markdown.highlight_bg" => (PaletteEmphasis, MdHighlight, BodyText),
        "markdown.tag_text" => (PaletteEmphasis, MdTag, Pill),
        "markdown.link_underline" => (PaletteStructure, MdLinkUnderline, none),
        "markdown.quote_border" => (PaletteStructure, MdQuote, none),
        "markdown.list_marker" => (PaletteStructure, MdListMarker, Note),
        _ => unreachable!("unregistered palette token {token}"),
    }
}

/// A solid color dot. Round, so a swatch that matches the surface behind it reads as a color
/// rather than as an empty checkbox.
pub(super) fn swatch(theme: &Theme, color: Rgba, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.0)
        .fill(convert(color))
        .border(1.0, theme.text_muted.alpha(0.42))
        .a11y_hidden()
}

pub(super) fn contrast_pill(theme: &Theme, ratio: f32) -> El {
    let passes = ratio >= 4.5;
    let color = if passes {
        theme.text_muted
    } else {
        theme.warning
    };
    let label = format!(
        "{ratio:.2}:1 {}",
        if passes { "AA" } else { t(Msg::BelowAa) }
    );
    row()
        .px(6.0)
        .py(2.0)
        .radius(4.0)
        .fill(if passes {
            theme.tint
        } else {
            theme.warning.alpha(0.09)
        })
        .child(
            text(label)
                .font(theme.ui_small(600.0))
                .color(color)
                .nowrap(),
        )
}

fn delete_controls(theme: &Theme, state: &State, custom: &CustomTheme, can_write: bool) -> El {
    if state.settings.studio.confirming_delete {
        row()
            .gap(6.0)
            .flex_wrap()
            .child(
                button(theme, "settings:theme:cancel-delete", t(Msg::Cancel), false)
                    .on_press(|state: &mut State| state.settings.studio.confirming_delete = false),
            )
            .child(
                controls::danger_button(
                    theme,
                    "settings:theme:confirm-delete",
                    t(Msg::ConfirmDeleteTheme),
                )
                .on_press(|state: &mut State| delete(state)),
            )
    } else {
        controls::danger_button(theme, "settings:theme:delete", t(Msg::DeleteTheme))
            .disabled(custom.pending || (custom.source.is_some() && !can_write))
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.settings.studio.confirming_delete = true;
                tx.focus("settings:theme:cancel-delete", true);
            })
    }
}

fn save(state: &mut State) {
    let settings = &mut state.settings;
    if !settings.writable {
        return;
    }
    let id = &settings.config.appearance.theme;
    let (Some(saver), Some(custom)) = (&settings.saver, settings.themes.get_mut(id)) else {
        return;
    };
    let Some(draft) = custom.draft.clone() else {
        return;
    };
    if !custom.pending {
        custom.pending = saver.send(SaveRequest::Theme {
            id: id.clone(),
            expected: custom.source.clone(),
            draft,
        });
        if !custom.pending {
            settings.error = Some(t(Msg::SettingsWriterStopped).to_owned());
        }
    }
}

fn delete(state: &mut State) {
    let settings = &mut state.settings;
    let id = settings.config.appearance.theme.clone();
    let Some(custom) = settings.themes.get_mut(&id) else {
        return;
    };
    settings.studio.confirming_delete = false;
    if custom.pending {
        return;
    }
    if let Some(expected) = &custom.source {
        if let Some(saver) = &settings.saver {
            custom.pending = saver.send(SaveRequest::DeleteTheme {
                id,
                expected: expected.clone(),
            });
            if !custom.pending {
                settings.error = Some(t(Msg::SettingsWriterStopped).to_owned());
            }
        }
    } else {
        settings.remove_theme(&id);
    }
}
