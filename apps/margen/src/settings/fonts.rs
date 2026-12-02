//! Font selectors and a specimen using the same styles as the workspace.

use core_config::Appearance;
use rune::{El, Span, Tx, col, rich, row, text};

use crate::State;
use crate::i18n::{Msg, t};
use crate::theme::{self, FONT_LIST_MAX_BYTES, Theme};

use super::controls::{self, Slider, card, heading};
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

    /// What the trigger reads: the preset's name, or the family list itself, so the trigger and
    /// the field beside it never disagree about the configured value.
    fn display(self, value: &str) -> &str {
        if value.is_empty() {
            self.default_label()
        } else {
            self.presets()
                .iter()
                .find(|(_, font)| *font == value)
                .map_or(value, |(label, _)| *label)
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
    set(state, target, value);
}

fn set(state: &mut State, target: Target, value: String) {
    let edit = &mut state.settings.fonts[target.index()];
    if edit.text != value {
        edit.replace_text(value.clone());
    }
    if *target.font(&state.settings.config.appearance) != value {
        state.set_setting(
            &["appearance", target.key()],
            value.clone().into(),
            |config| target.set(&mut config.appearance, value),
        );
    }
}

pub(super) fn view(theme: &Theme, state: &State) -> El {
    let config = &state.settings.config.appearance;
    let mut fonts = card(theme).py(4.0);
    for target in Target::ALL {
        let current = target.font(config);
        let menu = Menu::Font(target);
        let edit = &state.settings.fonts[target.index()];
        let valid = edit.text.trim().len() <= FONT_LIST_MAX_BYTES;
        let controls = row()
            .gap(8.0)
            .items_center()
            .child(
                controls::dropdown_trigger(
                    theme,
                    target.trigger(),
                    target.label(),
                    target.display(current),
                    state.settings.open_menu == Some(menu),
                )
                .w(176.0)
                .min_w(130.0)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    pages::open_menu(state, tx, menu)
                }),
            )
            .child(
                controls::text_field(
                    theme,
                    &format!("settings:font:{}", target.key()),
                    &crate::i18n::fill(Msg::CustomFontFor, target.label()),
                    edit,
                    t(Msg::CustomFontPlaceholder),
                    true,
                    move |state| &mut state.settings.fonts[target.index()],
                    move |state| {
                        let value = state.settings.fonts[target.index()].text.trim().to_owned();
                        if value.len() <= FONT_LIST_MAX_BYTES {
                            set(state, target, value);
                        }
                    },
                )
                .w(246.0)
                .min_w(112.0)
                .border(
                    1.0,
                    if valid {
                        theme.border
                    } else {
                        theme.text_error
                    },
                ),
            );
        fonts = fonts.child(controls::setting_row(
            theme,
            target.key(),
            target.label(),
            if valid { "" } else { t(Msg::FontListTooLong) },
            controls,
        ));
    }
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
        fonts = fonts.child(controls::setting_row(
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
        ));
    }
    col().w_full().gap(10.0).child(fonts).child(specimen(theme))
}

fn specimen(theme: &Theme) -> El {
    let words = t(Msg::SpecimenProse);
    let link = t(Msg::SpecimenLink);
    let code = "weekly.md";
    let sample = format!("{words} {link} · {code}");
    let code_start = sample.len() - code.len();
    let link_start = words.len() + 1;
    card(theme)
        .key("settings:font-specimen")
        .padding(14.0)
        .gap(6.0)
        .child(heading(theme, t(Msg::TypeSpecimen)))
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
                .px(10.0)
                .py(6.0)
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
}
