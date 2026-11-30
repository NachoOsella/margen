//! Small shared controls. Keeping one icon-button builder keeps focus, hover and labels
//! consistent across the ribbon, the sidebar and the tab strip.

use rune::{Color, El, Icon, el, icon};

use crate::theme::Theme;

pub fn icon_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(28.0, 28.0)
        .radius(4.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .child(icon(glyph, 16.0).color(theme.text_faint))
}
