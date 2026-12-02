//! Small shared controls. Keeping one icon-button builder keeps focus, hover and labels
//! consistent across the ribbon, the sidebar and the tab strip.

use rune::{Color, El, Icon, el, icon};

use crate::theme::{self, Theme};

pub fn icon_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(theme::BUTTON_SIZE, theme::BUTTON_SIZE)
        .radius(4.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .child(icon(glyph, theme::ICON_SIZE).color(theme.text_faint))
}

/// A control that shows in the shell before its action exists: visible, announced as disabled,
/// and out of the keyboard Tab order.
pub fn placeholder_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    icon_button(theme, key, label, glyph).disabled(true)
}
