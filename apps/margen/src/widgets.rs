//! Shared controls: one button and icon-button builder keeps focus, hover, press and cursor
//! behavior consistent across the ribbon, the sidebar, the tab strip, dialogs and study.
//!
//! Buttons pick one of four tiers. Every tier announces its role and label, takes focus,
//! presses with Return, shrinks a hair while held and lifts on hover with the theme's tokens:
//!
//! - [`Tier::Primary`]: the solid accent CTA, `on_accent` text at AA contrast, shifted accent
//!   on hover, deeper on press. Never greys out on hover.
//! - [`Tier::Secondary`]: a restrained raised surface with a hairline border and a subtle lift.
//! - [`Tier::Ghost`]: transparent at rest with a crisp hover pill and an active tint.
//! - [`Tier::Danger`]: a soft destructive tint at rest with a clear emphasis on hover.

use rune::{Color, El, Icon, el, icon, row, text};

use crate::motion;
use crate::theme::{self, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// The fill and text colors a tier draws at rest, hovered and pressed.
fn tier_colors(theme: &Theme, tier: Tier) -> (Color, Color, Color, Color, Color) {
    match tier {
        Tier::Primary => (
            theme.accent,
            theme.on_accent,
            theme.accent_hover,
            theme.accent_press,
            theme.on_accent,
        ),
        Tier::Secondary => (
            theme.control_bg,
            theme.text_normal,
            theme.control_hover,
            theme.control_press,
            theme.text_normal,
        ),
        Tier::Ghost => (
            Color::TRANSPARENT,
            theme.text_normal,
            theme.item_hover,
            theme.item_active,
            theme.text_normal,
        ),
        Tier::Danger => (
            theme.danger.alpha(if theme.dark { 0.13 } else { 0.08 }),
            theme.danger,
            theme.danger.alpha(if theme.dark { 0.21 } else { 0.13 }),
            theme.danger.alpha(if theme.dark { 0.30 } else { 0.20 }),
            theme.danger,
        ),
    }
}

/// A labeled button in one of the four tiers, 28 points high by default.
pub fn button(theme: &Theme, key: &str, label: &str, tier: Tier) -> El {
    button_at(theme, key, label, tier, theme::CONTROL_HEIGHT)
}

/// A labeled button with a caller-chosen height, for dialogs and study.
pub fn button_at(theme: &Theme, key: &str, label: &str, tier: Tier, height: f32) -> El {
    let (fill, ink, hover, press, press_ink) = tier_colors(theme, tier);
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .h(height)
        .px(12.0)
        .gap(6.0)
        .items_center()
        // A button stretched to its container keeps its label centered.
        .justify_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(fill)
        .border(
            1.0,
            if matches!(tier, Tier::Secondary | Tier::Danger) {
                theme.border
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(hover)
        .hover_border(if matches!(tier, Tier::Secondary | Tier::Danger) {
            theme.text_faint
        } else {
            Color::TRANSPARENT
        })
        .press_fill(press)
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(ink)
                .press_color(press_ink)
                .nowrap(),
        )
}

/// A labeled ghost button on one line of text, for compact toolbars such as find/replace.
pub fn ghost_button(theme: &Theme, key: impl Into<String>, label: &str) -> El {
    let key = key.into();
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .h(theme::SEARCH_OPTION_SIZE)
        .px(10.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .nowrap(),
        )
}

/// A square ghost icon button, the shell's shared toolbar control. The glyph rests faint and
/// brightens under the pointer, so the hover reads on the icon as well as the pill. Its label
/// doubles as its tooltip; a caller adds keycaps with `help_keys` or moves it with `help_side`.
pub fn icon_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    icon_toggle(theme, key, label, glyph, false)
}

/// [`icon_button`] that shows whether the view or mode it opens is on: an accent glyph on a soft
/// accent tint while active.
pub fn icon_toggle(
    theme: &Theme,
    key: &str,
    label: &str,
    glyph: &'static Icon,
    active: bool,
) -> El {
    let (fill, ink, hover) = if active {
        (theme.accent_soft, theme.accent, theme.accent.alpha(0.22))
    } else {
        (Color::TRANSPARENT, theme.text_faint, theme.item_hover)
    };
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .size(theme::BUTTON_SIZE, theme::BUTTON_SIZE)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(fill)
        .hover_fill(hover)
        .press_fill(if active { hover } else { theme.item_active })
        .press_scale(0.94)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .child(
            icon(glyph, theme::ICON_SIZE)
                .color(ink)
                .group_color(if active {
                    theme.accent
                } else {
                    theme.text_normal
                }),
        )
}

/// The recessed track behind a row of [`segment_tab`]s, such as the sidebar view switchers.
pub fn segment_track(theme: &Theme) -> El {
    row()
        .padding(2.0)
        .gap(2.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS + 2.0)
        .fill(theme.track)
        .focus_group()
}

/// One icon tab in a segmented track: the active one is a raised pill with a full-strength
/// glyph; the rest are flat with a faint glyph that brightens under the pointer. The caller adds
/// the key, the selection target and the press handler.
pub fn segment_tab(theme: &Theme, label: &str, glyph: &'static Icon, active: bool) -> El {
    let mut tab = el()
        .role("tab")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_selected(active)
        .press_on_return()
        .hover_group_pointer()
        .size(theme::BUTTON_SIZE + 4.0, theme::BUTTON_SIZE - 2.0)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(if active {
            theme.raised
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                theme.modal_border
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(if active {
            theme.raised
        } else {
            theme.item_hover
        })
        .press_fill(if active {
            theme.raised
        } else {
            theme.item_active
        })
        .press_scale(0.94)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP);
    if active {
        tab = tab.shadow(1.0, 2.0, theme.shadow.alpha(0.18));
    }
    tab.child(
        icon(glyph, theme::ICON_SIZE - 1.0)
            .color(if active {
                theme.text_normal
            } else {
                theme.text_faint
            })
            .group_color(theme.text_normal),
    )
}

/// A small rounded count beside a heading or a group title.
pub fn count_pill(theme: &Theme, count: usize) -> El {
    el().h(16.0)
        .min_w(18.0)
        .px(5.0)
        .radius(8.0)
        .center()
        .fill(theme.tint)
        .child(
            text(count.to_string())
                .font(theme.ui_small(500.0).lh(14.0))
                .color(theme.text_muted)
                .nowrap(),
        )
}
