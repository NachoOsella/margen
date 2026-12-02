//! Typefaces: one unified picker per role, then a specimen that renders in the chosen faces.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use core_config::Appearance;
use rune::{El, Span, Tx, col, rich, row, text};

use crate::State;
use crate::i18n::{Msg, fill, t};
use crate::theme::{self, FONT_LIST_MAX_BYTES, Theme};

use super::controls::{self, Slider, surface};
use super::{Menu, pages};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Interface,
    Note,
    Code,
}

impl Target {
    const ALL: [Self; 3] = [Self::Interface, Self::Note, Self::Code];

    pub fn trigger(self) -> &'static str {
        match self {
            Self::Interface => "settings:dropdown:ui-font",
            Self::Note => "settings:dropdown:text-font",
            Self::Code => "settings:dropdown:code-font",
        }
    }

    pub fn label(self) -> &'static str {
        t(match self {
            Self::Interface => Msg::InterfaceFont,
            Self::Note => Msg::NoteFont,
            Self::Code => Msg::CodeFont,
        })
    }

    fn key(self) -> &'static str {
        match self {
            Self::Interface => "ui_font",
            Self::Note => "text_font",
            Self::Code => "code_font",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Interface => 0,
            Self::Note => 1,
            Self::Code => 2,
        }
    }

    fn font(self, appearance: &Appearance) -> &String {
        match self {
            Self::Interface => &appearance.ui_font,
            Self::Note => &appearance.text_font,
            Self::Code => &appearance.code_font,
        }
    }

    fn set(self, appearance: &mut Appearance, value: String) {
        match self {
            Self::Interface => appearance.ui_font = value,
            Self::Note => appearance.text_font = value,
            Self::Code => appearance.code_font = value,
        }
    }

    fn default_label(self) -> &'static str {
        t(match self {
            Self::Interface => Msg::SystemDefault,
            Self::Note => Msg::SameAsInterface,
            Self::Code => Msg::SystemMonospace,
        })
    }

    fn help(self) -> &'static str {
        t(match self {
            Self::Interface => Msg::InterfaceFontHelp,
            Self::Note => Msg::NoteFontHelp,
            Self::Code => Msg::CodeFontHelp,
        })
    }

    fn presets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Interface | Self::Note => &[
                ("Inter", "Inter"),
                ("IBM Plex Sans", "IBM Plex Sans"),
                ("Source Sans 3", "Source Sans 3"),
                ("Noto Sans", "Noto Sans"),
                ("JetBrains Mono", "JetBrains Mono"),
                ("Literata / Georgia", "Literata, Georgia, Noto Serif, serif"),
                ("Newsreader", "Newsreader, Georgia, Noto Serif, serif"),
            ],
            Self::Code => &[
                ("JetBrains Mono", "JetBrains Mono"),
                ("Iosevka", "Iosevka"),
                ("Fira Code", "Fira Code"),
                ("Cascadia Code", "Cascadia Code"),
                ("Source Code Pro", "Source Code Pro"),
            ],
        }
    }
}

/// The choices the menu lists, in order: the platform default, the presets, then every face the
/// system actually has. A preference that names an installed family always appears, and one that
/// names a missing family still resolves through the theme's fallback stack.
pub(super) fn choices(target: Target) -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> =
        vec![(target.default_label().to_owned(), String::new())];
    for (label, font) in target.presets() {
        if choices.iter().any(|(existing, _)| existing == label) {
            continue;
        }
        choices.push(((*label).to_owned(), (*font).to_owned()));
    }
    for name in theme::installed_names(target == Target::Code) {
        if choices.iter().any(|(existing, _)| existing == name) {
            continue;
        }
        choices.push((name.to_owned(), name.to_owned()));
    }
    choices
}

pub(super) fn options(state: &State, target: Target) -> Vec<(String, bool)> {
    let value = target.font(&state.settings.config.appearance);
    choices(target)
        .into_iter()
        .map(|(label, font)| (label, &font == value))
        .collect()
}

pub(super) fn pick(state: &mut State, target: Target, index: usize) {
    let Some((_, value)) = choices(target).into_iter().nth(index) else {
        return;
    };
    commit(state, target, value);
}

/// Writes one family list: the field, the live styles and the settings file agree at once.
fn commit(state: &mut State, target: Target, value: String) {
    let value = value.trim().to_owned();
    if value.len() > FONT_LIST_MAX_BYTES {
        return;
    }
    let index = target.index();
    if state.settings.fonts[index].text != value {
        state.settings.fonts[index].replace_text(value.clone());
    }
    if state.settings.fonts_saved[index] == value {
        return;
    }
    state.settings.fonts_saved[index] = value.clone();
    state.set_setting(
        &["appearance", target.key()],
        value.clone().into(),
        |config| target.set(&mut config.appearance, value),
    );
}

/// What the family list resolves to when an alias names an installed face, such as
/// `JetBrainsMono NF` for `JetBrainsMono Nerd Font`.
fn resolved_as(value: &str) -> Option<String> {
    let first = value.split(',').next()?.trim();
    if first.is_empty() {
        return None;
    }
    // Enumerating installed families talks to fontconfig; one lookup per distinct family list
    // keeps the row's hint free during the springs of an unrelated control.
    const MAX_FAMILIES: usize = 64;
    type Resolved = HashMap<String, Option<String>>;
    static CACHE: OnceLock<Mutex<Resolved>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Mutex::default).lock().unwrap();
    if let Some(resolved) = cache.get(first) {
        return resolved.clone();
    }
    let resolved = theme::installed_matches(first)
        .first()
        .copied()
        .filter(|face| !same_family(face, first))
        .map(str::to_owned);
    if cache.len() < MAX_FAMILIES {
        cache.insert(first.to_owned(), resolved.clone());
    }
    resolved
}

/// Spacing and case do not distinguish `JetBrains Mono Nerd Font` from `JetBrainsMono Nerd Font`;
/// a hint is only worth showing when the typed name really differs from the installed face.
fn same_family(left: &str, right: &str) -> bool {
    let plain = |name: &str| {
        name.chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    plain(left) == plain(right)
}

pub(super) fn view(theme: &Theme, state: &State) -> El {
    let mut fonts = controls::section(theme, t(Msg::TypographyFonts));
    for target in Target::ALL {
        let value = state.settings.fonts[target.index()].text.trim().to_owned();
        let description = if value.len() > FONT_LIST_MAX_BYTES {
            t(Msg::FontListTooLong).to_owned()
        } else {
            resolved_as(&value)
                .map(|face| fill(Msg::FontResolvedAs, &face))
                .unwrap_or_else(|| target.help().to_owned())
        };
        fonts = fonts.row(
            theme,
            controls::setting_row(
                theme,
                target.key(),
                target.label(),
                &description,
                font_control(theme, state, target),
            ),
        );
    }
    let mut sizes = controls::section(theme, t(Msg::TypographySizes));
    let config = &state.settings.config.appearance;
    for (key, msg, size, max) in [
        (
            "ui_font_size",
            Msg::InterfaceFontSize,
            config.ui_font_size,
            20.0,
        ),
        (
            "code_font_size",
            Msg::CodeFontSize,
            config.code_font_size,
            28.0,
        ),
    ] {
        let field = if msg == Msg::InterfaceFontSize {
            "ui-font-size"
        } else {
            "code-font-size"
        };
        let update = move |config: &mut core_config::Settings, size| {
            if msg == Msg::InterfaceFontSize {
                config.appearance.ui_font_size = size;
            } else {
                config.appearance.code_font_size = size;
            }
        };
        sizes = sizes.row(
            theme,
            controls::setting_row(
                theme,
                field,
                t(msg),
                "",
                controls::slider(
                    theme,
                    Slider {
                        key: &format!("settings:slider:{field}"),
                        label: t(msg),
                        value: size,
                        min: 10.0,
                        max,
                        step: 1.0,
                        display: format!("{size:.0} px"),
                        enabled: true,
                    },
                    move |state, size| state.preview_setting(|config| update(config, size)),
                    move |state, size| {
                        state.set_setting(&["appearance", key], size.into(), |config| {
                            update(config, size)
                        })
                    },
                ),
            ),
        );
    }
    let families = format!(
        "{}  ·  {}  ·  {}",
        family_head(&theme.ui_family),
        family_head(&theme.note_family),
        family_head(&theme.code_family)
    );
    col()
        .w_full()
        .gap(theme::SETTINGS_SECTION_GAP)
        .child(fonts.build())
        .child(specimen(theme, &families))
        .child(sizes.build())
}

/// The family a picker would show: the configured list's first name, or the role's default.
fn family_head(family: &rune::Family) -> String {
    match family {
        rune::Family::Named(list) => list
            .split(',')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_owned(),
        other => format!("{other:?}"),
    }
}

/// One family field with its list: a single control, not a dropdown beside a text box.
fn font_control(theme: &Theme, state: &State, target: Target) -> El {
    let index = target.index();
    let key = format!("settings:font:{}", target.key());
    let expanded = state.settings.open_menu == Some(Menu::Font(target));
    let valid = state.settings.fonts[index].text.trim().len() <= FONT_LIST_MAX_BYTES;
    let field = controls::live_text_field(
        theme,
        &key,
        target.label(),
        &state.settings.fonts[index],
        target.default_label(),
        true,
        move |state| &mut state.settings.fonts[index],
        move |state, _: &mut Tx| {
            let value = state.settings.fonts[index].text.trim().to_owned();
            if value.len() <= FONT_LIST_MAX_BYTES {
                state.preview_setting(|config| target.set(&mut config.appearance, value));
            }
        },
        move |state| {
            let value = state.settings.fonts[index].text.clone();
            commit(state, target, value);
        },
    )
    .w(if state.window_width >= 1180.0 {
        320.0
    } else {
        292.0
    })
    .min_w(150.0)
    .border(
        1.0,
        if valid {
            theme.border
        } else {
            theme.text_error
        },
    );
    row().gap(6.0).items_center().child(field).child(
        controls::dropdown_chevron(theme, target.trigger(), target.label(), expanded).on_press_tx(
            move |state: &mut State, tx: &mut Tx| pages::open_menu(state, tx, Menu::Font(target)),
        ),
    )
}

fn specimen(theme: &Theme, families: &str) -> El {
    let words = t(Msg::SpecimenProse);
    let link = t(Msg::SpecimenLink);
    let code = "weekly.md";
    let sample = format!("{words} {link} · {code}");
    let code_start = sample.len() - code.len();
    let link_start = words.len() + 1;
    col()
        .w_full()
        .gap(10.0)
        .child(
            text(t(Msg::TypeSpecimen))
                .font(theme.ui_at(12.0, 600.0).lh(16.0))
                .color(theme.text_muted),
        )
        .child(
            surface(theme)
                .key("settings:font-specimen")
                .padding(18.0)
                .gap(11.0)
                .child(
                    text(t(Msg::SpecimenTitle))
                        .key("settings:font-specimen:title")
                        .font(theme.heading(2))
                        .color(theme.text_normal)
                        .wrap(),
                )
                .child(
                    rich(
                        sample.clone(),
                        vec![
                            Span::new(link_start, link_start + link.len())
                                .color(theme.link)
                                .underline(theme.link),
                            Span::new(code_start, sample.len())
                                .mono()
                                .size(theme.code_size)
                                .bg(theme.code_bg, 2.0),
                        ],
                    )
                    .key("settings:font-specimen:body")
                    .font(theme.note(400.0))
                    .color(theme.text_normal)
                    .wrap()
                    .w_full(),
                )
                .child(
                    col()
                        .w_full()
                        .px(11.0)
                        .py(8.0)
                        .radius(6.0)
                        .fill(theme.code_bg)
                        .border(1.0, theme.border)
                        .child(
                            text("const interval = 7;")
                                .key("settings:font-specimen:code")
                                .font(theme.code())
                                .color(theme.text_normal),
                        ),
                )
                .child(controls::divider(theme).mt(2.0))
                .child(
                    text(families.to_owned())
                        .key("settings:font-specimen:families")
                        .font(theme.ui_at(11.0, 400.0).lh(15.0))
                        .color(theme.text_muted)
                        .w_full()
                        .truncate(),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_alias_reports_the_installed_face() {
        let resolved = resolved_as("JetBrainsMono NF");
        if let Some(face) = resolved {
            assert!(face.contains("Nerd Font"), "{face}");
        }
        assert!(resolved_as("Inter").is_none());
        assert!(resolved_as("").is_none());
    }
}
