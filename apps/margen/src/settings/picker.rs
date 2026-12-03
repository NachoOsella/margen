//! A keyboard- and pointer-editable HSV picker over the active palette draft.

use core_config::Rgba;
use rune::{
    Color, Cursor, Drag, El, Key, KeyEvent, Mods, Phase, Shape, Tx, canvas_with, col, el, row,
    spacer, text,
};

use crate::State;
use crate::i18n::{Msg, t};
use crate::theme::{Theme, convert};

use super::controls::{button, text_field};
use super::palette::{
    active_token_color, contrast_pill, key_color, key_contrast, markdown_role, set_key_color,
    swatch, token_key, token_meta,
};

const HEX_KEY: &str = "settings:picker:hex";
const SV_KEY: &str = "settings:picker:sv";
const HUE_KEY: &str = "settings:picker:hue";
const PLANE_SIZE: f32 = 232.0;
/// Two rows of four: the Obsidian accents, then the Gruvbox Material hues the Markdown roles
/// use, so a heading or an emphasis can take a clean, readable color in one press.
const QUICK_COLORS: &[&str] = &[
    "#a88bfa", "#7852ee", "#a9b665", "#7daea3", "#ea6962", "#e78a4e", "#d8a657", "#d3869b",
];

pub(super) struct Picker {
    token: &'static str,
    original: Rgba,
    hsv: Hsv,
    at_press: Option<Hsv>,
}

#[derive(Clone, Copy)]
struct Hsv {
    hue: f32,
    saturation: f32,
    value: f32,
    alpha: u8,
}

impl Hsv {
    fn from_color(color: Rgba, last_hue: f32) -> Self {
        let [r, g, b] = [color.red, color.green, color.blue].map(|byte| f32::from(byte) / 255.0);
        let value = r.max(g).max(b);
        let delta = value - r.min(g).min(b);
        let hue = if delta == 0.0 {
            last_hue
        } else if value == r {
            (((g - b) / delta) / 6.0).rem_euclid(1.0)
        } else if value == g {
            ((b - r) / delta + 2.0) / 6.0
        } else {
            ((r - g) / delta + 4.0) / 6.0
        };
        Self {
            hue,
            saturation: if value == 0.0 { 0.0 } else { delta / value },
            value,
            alpha: color.alpha,
        }
    }

    fn color(self) -> Rgba {
        let channel = |offset: f32| {
            let k = (offset + self.hue * 6.0).rem_euclid(6.0);
            (255.0 * self.value * (1.0 - self.saturation * k.min(4.0 - k).clamp(0.0, 1.0))).round()
                as u8
        };
        Rgba::with_alpha(channel(5.0), channel(3.0), channel(1.0), self.alpha)
    }
}

impl Picker {
    pub fn open(state: &mut State, tx: &mut Tx, token: &'static str, color: Rgba) {
        state.settings.studio.hex.replace_text(color.to_hex());
        state.settings.studio.picker = Some(Self {
            token,
            original: color,
            hsv: Hsv::from_color(color, 0.0),
            at_press: None,
        });
        state.settings.open_menu = None;
        tx.focus(SV_KEY, true);
    }
}

pub(super) fn view(theme: &Theme, state: &State, system_dark: bool) -> Option<El> {
    let picker = state.settings.studio.picker.as_ref()?;
    let token = picker.token;
    let active = active_token_color(state, system_dark, token);
    let (_, label, _) = token_meta(token);
    let mode_base = state.settings.config.appearance.mode_theme_id(system_dark);
    let valid = parse_hex(state.settings.studio.hex.text.trim()).is_some();
    let header = row()
        .gap(10.0)
        .items_center()
        .w_full()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(t(Msg::ColorPicker))
                        .font(theme.ui_at(12.0, 600.0).lh(16.0))
                        .color(theme.text_muted),
                )
                .child(
                    text(t(label))
                        .font(theme.ui_at(19.0, 600.0).lh(25.0))
                        .color(theme.text_normal)
                        .wrap(),
                ),
        )
        .child(button(theme, "settings:picker:done", t(Msg::Done), true).on_press_tx(close));
    let compare = row()
        .w_full()
        .gap(16.0)
        .items_center()
        .child(compare_chip(theme, Msg::ColorOriginal, picker.original))
        .child(compare_chip(theme, Msg::ColorCurrent, active));
    let mode_palette = state
        .settings
        .themes
        .get(&state.settings.config.appearance.theme)
        .map(|custom| custom.palette(mode_base).clone());
    let rating = mode_palette
        .as_ref()
        .and_then(|palette| key_contrast(palette, token))
        .map(|ratio| contrast_pill(theme, ratio));
    let mut details = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .items_start()
        .child(compare);
    if let Some(rating) = rating {
        details = details.child(rating);
    }
    details = details
        .child(super::controls::divider(theme).my(2.0))
        .child(
            text("HEX")
                .font(theme.ui_at(11.0, 600.0).lh(15.0))
                .color(theme.text_muted),
        )
        .child(
            text_field(
                theme,
                HEX_KEY,
                t(Msg::HexColor),
                &state.settings.studio.hex,
                "#rrggbb",
                true,
                |state| &mut state.settings.studio.hex,
                |_| {},
            )
            .w_full()
            .border(
                1.0,
                if valid {
                    theme.border
                } else {
                    theme.text_error
                },
            )
            .on_input_change(move |state: &mut State, _: &mut Tx| {
                if let Some(color) = parse_hex(state.settings.studio.hex.text.trim()) {
                    set_color(state, mode_base, color, false);
                }
            }),
        )
        .child(
            text(if valid { "" } else { t(Msg::InvalidHexColor) })
                .font(theme.ui_at(11.5, 400.0).lh(15.0))
                .color(theme.text_error)
                .w_full()
                .h(15.0)
                .truncate(),
        )
        .child(spacer())
        .child(
            button(theme, "settings:picker:reset", t(Msg::ResetToken), false)
                .on_press(move |state: &mut State| reset(state, mode_base, token)),
        );

    let mut quick = col().w_full().gap(6.0);
    for chunk in QUICK_COLORS.chunks(4) {
        let mut line = row().w_full().gap(6.0);
        for hex in chunk {
            let color = Rgba::parse(hex).expect("quick swatches are valid hex");
            line = line.child(
                el().key(format!("settings:picker:swatch:{hex}"))
                    .role("button")
                    .label(*hex)
                    .focusable(true)
                    .press_on_return()
                    .checked(color == active)
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .h(24.0)
                    .radius(5.0)
                    .fill(convert(color))
                    .border(
                        if color == active { 2.0 } else { 1.0 },
                        if color == active {
                            theme.text_normal
                        } else {
                            theme.modal_border
                        },
                    )
                    .focus_border(theme.text_faint)
                    .hover_border(theme.text_normal)
                    .on_press(move |state: &mut State| set_color(state, mode_base, color, true)),
            );
        }
        quick = quick.child(line);
    }
    let left = col()
        .w(PLANE_SIZE)
        .gap(10.0)
        .child(sv_plane(theme, picker.hsv, mode_base))
        .child(hue_bar(theme, picker.hsv, mode_base))
        .child(
            text(t(Msg::SuggestedColors))
                .font(theme.ui_at(11.0, 600.0).lh(15.0))
                .color(theme.text_muted)
                .pt(2.0),
        )
        .child(quick);

    Some(
        col()
            .key("settings:picker:layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .center()
            .fill(theme.scrim())
            .child(
                col()
                    .key("settings:picker")
                    .role("dialog")
                    .label(t(Msg::ColorPicker))
                    .modal_tx(true, close)
                    .w_frac(0.94)
                    .max_w(580.0)
                    .padding(20.0)
                    .gap(16.0)
                    .radius(14.0)
                    .fill(theme.bg_elevated)
                    .border(1.0, theme.modal_border)
                    .box_shadow(theme.modal_shadow())
                    .child(header)
                    .child(row().w_full().gap(20.0).child(left).child(details)),
            ),
    )
}

fn parse_hex(value: &str) -> Option<Rgba> {
    let digits = value.strip_prefix('#')?;
    matches!(digits.len(), 6 | 8)
        .then(|| Rgba::parse(value).ok())
        .flatten()
}

fn compare_chip(theme: &Theme, label: Msg, color: Rgba) -> El {
    row()
        .gap(7.0)
        .items_center()
        .child(swatch(theme, color, 26.0))
        .child(
            col()
                .gap(1.0)
                .child(
                    text(t(label))
                        .font(theme.ui_at(11.0, 500.0).lh(15.0))
                        .color(theme.text_muted),
                )
                .child(
                    text(color.to_hex())
                        .font(theme.mono_at(11.0))
                        .color(theme.text_normal),
                ),
        )
}

fn close(state: &mut State, tx: &mut Tx) {
    if let Some(picker) = state.settings.studio.picker.take() {
        tx.focus(token_key(picker.token), true);
    }
}

fn reset(state: &mut State, mode_base: &'static str, token: &str) {
    let Some(custom) = state
        .settings
        .themes
        .get(&state.settings.config.appearance.theme)
    else {
        return;
    };
    let Some(base) = core_config::Theme::builtin(custom.base(mode_base)) else {
        return;
    };
    if markdown_role(token).is_some() {
        // A role resets to the base's own choice, which may be to follow the interface again.
        let role = markdown_role(token).unwrap_or_default();
        let own = base.markdown.get(role).flatten();
        let Some(custom) = state
            .settings
            .themes
            .get_mut(&state.settings.config.appearance.theme)
        else {
            return;
        };
        let palette = &mut custom.edit(mode_base).palette;
        set_key_color(palette, token, own);
        let shown = key_color(palette, token);
        if let Some(picker) = &mut state.settings.studio.picker {
            picker.hsv = Hsv::from_color(shown, picker.hsv.hue);
        }
        state.settings.studio.hex.replace_text(shown.to_hex());
        return;
    }
    if let Some(color) = base.token(token) {
        set_color(state, mode_base, color, true);
    }
}

fn set_color(state: &mut State, mode_base: &'static str, color: Rgba, update_hex: bool) {
    let Some(picker) = &mut state.settings.studio.picker else {
        return;
    };
    picker.hsv = Hsv::from_color(color, picker.hsv.hue);
    apply_color(state, mode_base, color, update_hex);
}

fn apply_color(state: &mut State, mode_base: &'static str, color: Rgba, update_hex: bool) {
    let settings = &mut state.settings;
    let Some(picker) = &settings.studio.picker else {
        return;
    };
    let Some(custom) = settings.themes.get_mut(&settings.config.appearance.theme) else {
        return;
    };
    let palette = custom.palette(mode_base);
    // A role that follows its fallback is pinned once it is edited, even to the same color.
    let follows = markdown_role(picker.token)
        .and_then(|role| palette.markdown.get(role))
        .is_some_and(|own| own.is_none());
    if follows || key_color(palette, picker.token) != color {
        set_key_color(
            &mut custom.edit(mode_base).palette,
            picker.token,
            Some(color),
        );
    }
    if update_hex {
        settings.studio.hex.replace_text(color.to_hex());
    }
}

fn update_hsv(state: &mut State, mode_base: &'static str, change: impl FnOnce(&mut Hsv)) {
    let Some(picker) = &mut state.settings.studio.picker else {
        return;
    };
    change(&mut picker.hsv);
    let color = picker.hsv.color();
    apply_color(state, mode_base, color, true);
}

fn drag_color(state: &mut State, drag: &Drag, mode_base: &'static str, hue: bool) {
    let Some(picker) = &mut state.settings.studio.picker else {
        return;
    };
    if drag.phase == Phase::Down {
        picker.at_press = Some(picker.hsv);
    }
    let original = if drag.phase == Phase::Up {
        picker.at_press.take()
    } else {
        None
    };
    let x = (drag.x / drag.w.max(1.0)).clamp(0.0, 1.0);
    let y = (drag.y / drag.h.max(1.0)).clamp(0.0, 1.0);
    update_hsv(state, mode_base, |current| {
        if let Some(original) = original.filter(|_| drag.cancelled()) {
            *current = original;
        } else if hue {
            current.hue = x;
        } else {
            current.saturation = x;
            current.value = 1.0 - y;
        }
    });
}

fn sv_plane(theme: &Theme, hsv: Hsv, mode_base: &'static str) -> El {
    let hue = |saturation| {
        convert(
            Hsv {
                hue: hsv.hue,
                saturation,
                value: 1.0,
                alpha: 255,
            }
            .color(),
        )
    };
    let positions = (0..=12).map(|i| i as f32 / 12.0);
    let horizontal: Vec<_> = positions.clone().map(|x| (x, hue(x))).collect();
    let vertical: Vec<_> = positions
        .map(|y| {
            (
                y,
                Color::BLACK.alpha(1.0 - rune::color::srgb_decode(1.0 - y)),
            )
        })
        .collect();
    el().key(SV_KEY)
        .role("group")
        .label(t(Msg::SaturationValue))
        .focusable(true)
        .a11y_value(format!(
            "{}% / {}%",
            (hsv.saturation * 100.0).round(),
            (hsv.value * 100.0).round()
        ))
        .w_full()
        .h(PLANE_SIZE)
        .cursor(Cursor::Crosshair)
        .radius(8.0)
        .clip_rounded(8.0)
        .border(1.0, theme.modal_border)
        .focus_border(theme.text_faint)
        .linear_gradient(std::f32::consts::FRAC_PI_2, horizontal)
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .linear_gradient(std::f32::consts::PI, vertical),
        )
        .child(
            canvas_with(move |[w, h], _| {
                let x = inset_marker(hsv.saturation, w);
                let y = inset_marker(1.0 - hsv.value, h);
                marker(x, y, hsv)
            })
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .a11y_hidden(),
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _: &mut Tx| {
            drag_color(state, drag, mode_base, false)
        })
        .on_key(move |state: &mut State, event: &KeyEvent, _: &mut Tx| {
            if event.mods != Mods::default()
                && event.mods
                    != (Mods {
                        shift: true,
                        ..Mods::default()
                    })
            {
                return false;
            }
            let step = if event.mods.shift { 0.10 } else { 0.01 };
            let (s, v) = match event.key {
                Key::Left => (-step, 0.0),
                Key::Right => (step, 0.0),
                Key::Down => (0.0, -step),
                Key::Up => (0.0, step),
                _ => return false,
            };
            update_hsv(state, mode_base, |hsv| {
                hsv.saturation = (hsv.saturation + s).clamp(0.0, 1.0);
                hsv.value = (hsv.value + v).clamp(0.0, 1.0);
            });
            true
        })
}

fn hue_bar(theme: &Theme, hsv: Hsv, mode_base: &'static str) -> El {
    let stops: Vec<_> = (0..=12)
        .map(|i| {
            let h = i as f32 / 12.0;
            (
                h,
                convert(
                    Hsv {
                        hue: h,
                        saturation: 1.0,
                        value: 1.0,
                        alpha: 255,
                    }
                    .color(),
                ),
            )
        })
        .collect();
    let set = move |state: &mut State, value: f32| {
        update_hsv(state, mode_base, |hsv| hsv.hue = value.clamp(0.0, 1.0))
    };
    el().key(HUE_KEY)
        .role("slider")
        .label(t(Msg::Hue))
        .focusable(true)
        .range_value(f64::from(hsv.hue * 360.0), 0.0, 360.0)
        .range_step(1.0)
        .w_full()
        .h(22.0)
        .cursor(Cursor::Crosshair)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(1.0, theme.modal_border)
        .focus_border(theme.text_faint)
        .linear_gradient(std::f32::consts::FRAC_PI_2, stops)
        .child(
            canvas_with(move |[w, h], _| {
                marker(
                    inset_marker(hsv.hue, w),
                    h / 2.0,
                    Hsv {
                        saturation: 1.0,
                        value: 1.0,
                        ..hsv
                    },
                )
            })
            .w_full()
            .h_full()
            .a11y_hidden(),
        )
        .on_drag(move |state: &mut State, drag: &mut Drag, _: &mut Tx| {
            drag_color(state, drag, mode_base, true)
        })
        .on_step(move |state: &mut State, delta: i32, _: &mut Tx| {
            set(state, hsv.hue + delta as f32 / 360.0)
        })
        .on_step_limit(move |state: &mut State, max: bool, _: &mut Tx| {
            set(state, if max { 1.0 } else { 0.0 })
        })
        .on_set_value(move |state: &mut State, target: f64, _: &mut Tx| {
            set(state, target as f32 / 360.0)
        })
}

fn inset_marker(fraction: f32, extent: f32) -> f32 {
    (fraction * extent).clamp(8.0, (extent - 8.0).max(8.0))
}

fn marker(x: f32, y: f32, hsv: Hsv) -> Shape {
    Shape::new()
        .rounded_rect(
            [x - 8.0, y - 8.0, 16.0, 16.0],
            8.0,
            Color::BLACK.alpha(0.65),
        )
        .rounded_rect([x - 6.5, y - 6.5, 13.0, 13.0], 6.5, Color::WHITE)
        .rounded_rect(
            [x - 4.5, y - 4.5, 9.0, 9.0],
            4.5,
            convert(Hsv { alpha: 255, ..hsv }.color()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips_palette_hex_including_alpha() {
        for value in QUICK_COLORS
            .iter()
            .copied()
            .chain(["#22334455", "#000000", "#ffffff"])
        {
            let color = Rgba::parse(value).unwrap();
            assert_eq!(Hsv::from_color(color, 0.0).color(), color);
        }
    }
}
