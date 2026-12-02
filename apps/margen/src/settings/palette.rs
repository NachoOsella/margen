//! Theme selection and in-memory palette drafts.

use core_config::{Rgba, Theme as Palette};
use rune::{El, TextEdit, Tx, col, el, icon, row, spacer, text};

use crate::State;
use crate::i18n::{Msg, fill, t};
use crate::icons;
use crate::theme::{self, Theme, convert};

use super::SaveRequest;
use super::controls::{self, button, card, heading, text_field};
use super::picker::Picker;
use super::themes::{CustomTheme, Draft, valid_id};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Themes,
    Typography,
    Studio,
}

#[derive(Default)]
pub(super) struct Studio {
    pub section: Section,
    pub picker: Option<Picker>,
    pub hex: TextEdit,
    name: TextEdit,
    naming: Option<Draft>,
    confirming_delete: bool,
}

impl Studio {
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
    let presets = Palette::presets()
        .iter()
        .fold(row().w_full().gap(10.0), |row, preset| {
            row.child(preset_card(
                theme,
                preset.id,
                preset_name(preset.id, preset.name),
                &Palette::builtin(preset.id).unwrap(),
                id == preset.id,
            ))
        });
    let mut custom_header = row()
        .w_full()
        .mt(10.0)
        .gap(6.0)
        .items_center()
        .child(heading(theme, t(Msg::CustomThemes)))
        .child(spacer())
        .child(
            button(
                theme,
                "settings:theme:create",
                t(Msg::CreateTheme),
                selected.is_none(),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                begin_name(state, tx, system_dark, false)
            }),
        );
    if selected.is_some() {
        custom_header = custom_header
            .child(
                button(
                    theme,
                    "settings:theme:duplicate",
                    t(Msg::DuplicateTheme),
                    false,
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    begin_name(state, tx, system_dark, true)
                }),
            )
            .child(
                button(theme, "settings:theme:edit", t(Msg::EditPalette), true).on_press_tx(
                    |state: &mut State, tx: &mut Tx| {
                        state.settings.studio.section = Section::Studio;
                        tx.focus("settings:theme:back", true);
                    },
                ),
            );
    }
    let mut view = col()
        .w_full()
        .gap(10.0)
        .child(heading(theme, t(Msg::BuiltInThemes)))
        .child(presets)
        .child(custom_header);
    if settings.studio.naming.is_some() {
        view = view.child(name_form(theme, state));
    }
    if settings.themes.is_empty() {
        view = view.child(
            card(theme).padding(14.0).child(
                text(t(Msg::ThemeEmpty))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .wrap(),
            ),
        );
    } else {
        let themes: Vec<_> = settings.themes.iter().collect();
        for chunk in themes.chunks(3) {
            let mut line = row().w_full().gap(10.0);
            for (name, custom) in chunk {
                line = line.child(preset_card(
                    theme,
                    name,
                    name,
                    custom.palette(mode_base),
                    id == name.as_str(),
                ));
            }
            for _ in chunk.len()..3 {
                line = line.child(el().w(0.0).grow(1.0).min_w(0.0));
            }
            view = view.child(line);
        }
    }
    view
}

fn preset_card(theme: &Theme, id: &str, name: &str, palette: &Palette, selected: bool) -> El {
    let bg = convert(palette.bg_primary);
    let secondary = convert(palette.bg_secondary);
    let border = convert(palette.border);
    let accent = convert(palette.accent);
    let ink = convert(palette.text_normal);
    let link = convert(palette.link);
    let preview = row()
        .w_full()
        .h(68.0)
        .clip_rounded(6.0)
        .radius(6.0)
        .fill(bg)
        .border(1.0, border)
        .child(
            col()
                .w_frac(0.27)
                .h_full()
                .padding(7.0)
                .gap(5.0)
                .fill(secondary)
                .border_sides([0.0, 1.0, 0.0, 0.0], border)
                .child(el().w_full().h(9.0).radius(2.0).fill(accent.alpha(0.3)))
                .child(el().w_frac(0.74).h(3.0).radius(2.0).fill(ink.alpha(0.35)))
                .child(el().w_frac(0.56).h(3.0).radius(2.0).fill(ink.alpha(0.22))),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .padding(10.0)
                .gap(6.0)
                .child(el().w_frac(0.55).h(6.0).radius(3.0).fill(ink))
                .child(el().w_frac(0.81).h(3.0).radius(2.0).fill(ink.alpha(0.36)))
                .child(el().w_frac(0.64).h(3.0).radius(2.0).fill(ink.alpha(0.36)))
                .child(el().w_frac(0.30).h(4.0).radius(2.0).fill(link)),
        )
        .a11y_hidden();
    let mut swatches = row().w_full().gap(3.0).a11y_hidden();
    for color in [bg, secondary, ink, accent, link] {
        swatches = swatches.child(
            el().h(6.0)
                .grow(1.0)
                .min_w(0.0)
                .radius(2.0)
                .fill(color)
                .border(1.0, border),
        );
    }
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
        .gap(7.0)
        .radius(theme::SETTINGS_RADIUS)
        .fill(if selected {
            theme
                .bg_primary
                .mix(theme.accent, if theme.dark { 0.06 } else { 0.05 })
        } else {
            theme.bg_elevated
        })
        .hover_fill(if selected {
            theme
                .bg_primary
                .mix(theme.accent, if theme.dark { 0.09 } else { 0.07 })
        } else {
            theme
                .bg_elevated
                .mix(theme.text_normal, if theme.dark { 0.03 } else { 0.04 })
        })
        .border(
            if selected { 2.0 } else { 1.0 },
            if selected { theme.accent } else { theme.border },
        )
        .hover_border(if selected {
            theme.accent
        } else {
            theme.text_faint
        })
        .press_scale(0.99)
        .focus_border(theme.accent)
        .on_press(move |state: &mut State| state.select_theme(&id))
        .child(preview)
        .child(swatches)
        .child(
            row()
                .grow(1.0)
                .w_full()
                .pt(1.0)
                .gap(5.0)
                .items_center()
                .child(
                    text(name.to_owned())
                        .font(theme.ui_at(12.0, 600.0).lh(16.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(if selected {
                    el().size(16.0, 16.0)
                        .radius(8.0)
                        .center()
                        .fill(theme.accent)
                        .child(icon(&icons::CHECK, 11.0).color(theme.on_accent))
                        .a11y_hidden()
                } else {
                    el().size(16.0, 16.0)
                }),
        )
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
        .px(9.0)
        .gap(5.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(rune::Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .focus_border(theme.accent)
        .child(icon(&icons::ARROW_LEFT, 14.0).color(theme.text_muted))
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
    card(theme)
        .padding(12.0)
        .gap(7.0)
        .child(heading(theme, t(Msg::ThemeName)))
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
                .font(theme.ui_small(400.0))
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

pub(super) fn editor(theme: &Theme, state: &State, system_dark: bool) -> El {
    let settings = &state.settings;
    let id = settings.config.appearance.theme.as_str();
    let Some(custom) = settings.themes.get(id) else {
        return gallery(theme, state, system_dark);
    };
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    let active = custom.palette(mode_base);
    let base = custom.base(mode_base);
    let base_label = Palette::presets()
        .iter()
        .find(|p| p.id == base)
        .map_or(base, |preset| preset_name(base, preset.name));
    let can_write = settings.writable && settings.saver.is_some();
    let status = if custom.pending {
        Msg::ThemeSaving
    } else if custom.draft.is_some() {
        Msg::ThemeUnsaved
    } else {
        Msg::ThemeSaved
    };
    let view = col()
        .w_full()
        .gap(12.0)
        .child(
            row()
                .w_full()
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
                .child(spacer())
                .child(
                    text(t(status))
                        .font(theme.ui_small(500.0))
                        .color(theme.text_muted)
                        .nowrap(),
                )
                .child(
                    button(theme, "settings:theme:save", t(Msg::SaveTheme), true)
                        .disabled(!can_write || custom.pending || custom.draft.is_none())
                        .on_press(|state: &mut State| save(state)),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(2.0)
                .child(
                    text(id.to_owned())
                        .font(theme.ui_at(22.0, 600.0).lh(28.0))
                        .color(theme.text_normal)
                        .wrap(),
                )
                .child(
                    text(fill(Msg::ThemeBasedOn, base_label))
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .wrap(),
                ),
        );
    let groups = [
        [Msg::PaletteSurfaces, Msg::PaletteText],
        [Msg::PaletteAccents, Msg::PaletteInteractive],
    ];
    let columns = groups
        .into_iter()
        .fold(row().w_full().gap(10.0).items_start(), |row, groups| {
            row.child(
                groups
                    .into_iter()
                    .fold(col().w(0.0).grow(1.0).min_w(0.0).gap(10.0), |col, group| {
                        col.child(token_group(theme, active, group, system_dark))
                    }),
            )
        });
    view.child(columns).child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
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
            .child(spacer())
            .child(delete_controls(theme, state, custom, can_write)),
    )
}

fn token_group(theme: &Theme, active: &Palette, group: Msg, system_dark: bool) -> El {
    let mut block = card(theme)
        .pb(4.0)
        .child(heading(theme, t(group)).px(12.0).pt(10.0).pb(4.0));
    for token in Palette::tokens() {
        let (next, label, contrast) = token_meta(token);
        if next != group {
            continue;
        }
        let color = active.token(token).unwrap();
        let hex = color.to_hex();
        let rating = contrast.then(|| contrast_pill(theme, color, active.bg_primary));
        block = block.child(
            row()
                .key(token_key(token))
                .role("button")
                .label(format!("{} {hex}", t(label)))
                .focusable(true)
                .press_on_return()
                .w_full()
                .min_h(34.0)
                .px(10.0)
                .gap(7.0)
                .items_center()
                .hover_fill(theme.item_hover)
                .focus_border(theme.accent)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    Picker::open(
                        state,
                        tx,
                        token,
                        active_token_color(state, system_dark, token),
                    )
                })
                .child(swatch(theme, color, 22.0))
                .child(
                    text(t(label))
                        .font(theme.ui(500.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(rating.unwrap_or_else(el))
                .child(
                    text(hex)
                        .font(theme.mono_at(11.0))
                        .color(theme.text_muted)
                        .nowrap()
                        .align(rune::Align::End),
                )
                .child(icon(&icons::CHEVRON_RIGHT, 12.0).color(theme.text_faint)),
        );
    }
    block
}

fn delete_controls(theme: &Theme, state: &State, custom: &CustomTheme, can_write: bool) -> El {
    if state.settings.studio.confirming_delete {
        row()
            .gap(6.0)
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

pub(super) fn active_token_color(state: &State, system_dark: bool, token: &str) -> Rgba {
    let settings = &state.settings;
    let mode_base = settings.config.appearance.mode_theme_id(system_dark);
    settings
        .themes
        .get(&settings.config.appearance.theme)
        .and_then(|custom| custom.palette(mode_base).token(token))
        .unwrap_or(Rgba::rgb(0, 0, 0))
}

pub(super) fn token_key(token: &str) -> String {
    format!("settings:token:{token}")
}

pub(super) fn token_meta(token: &str) -> (Msg, Msg, bool) {
    use Msg::*;
    match token {
        "bg_primary" => (PaletteSurfaces, PalettePrimary, false),
        "bg_secondary" => (PaletteSurfaces, PaletteSecondary, false),
        "code_bg" => (PaletteSurfaces, PaletteCode, false),
        "tab_active" => (PaletteSurfaces, PaletteTab, false),
        "text_normal" => (PaletteText, PaletteNormal, true),
        "text_muted" => (PaletteText, PaletteMuted, true),
        "text_faint" => (PaletteText, PaletteFaint, true),
        "accent" => (PaletteAccents, PaletteAccent, true),
        "link" => (PaletteAccents, PaletteLink, true),
        "border" => (PaletteInteractive, PaletteBorder, false),
        "item_hover" => (PaletteInteractive, PaletteHover, false),
        "item_active" => (PaletteInteractive, PaletteActive, false),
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

pub(super) fn contrast_pill(theme: &Theme, foreground: Rgba, background: Rgba) -> El {
    let ratio = foreground.contrast_ratio(background);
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
