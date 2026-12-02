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
        .focus_border(theme.accent)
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

/// A square ghost icon button, the shell's shared toolbar control.
pub fn icon_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(theme::BUTTON_SIZE, theme::BUTTON_SIZE)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .child(icon(glyph, theme::ICON_SIZE).color(theme.text_faint))
}

/// A 24-point icon action beside a row's control: a hairline box so the glyph reads as a
/// button, not as a separator, brightening under the pointer.
pub fn row_action(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .size(24.0, 24.0)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(theme.control_bg)
        .border(1.0, theme.border)
        .hover_fill(theme.control_hover)
        .hover_border(theme.text_faint)
        .press_fill(theme.control_press)
        .press_scale(0.92)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.accent)
        .child(icon(glyph, 14.0).color(theme.text_muted))
}

/// A control that shows in the shell before its action exists: visible, announced as disabled,
/// and out of the keyboard Tab order.
pub fn placeholder_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    icon_button(theme, key, label, glyph).disabled(true)
}
