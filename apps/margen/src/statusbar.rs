//! The status bar: a small secondary box anchored to the bottom-right of the workspace.

use rune::{El, row, text};

use crate::theme::{self, Theme};

pub fn view(theme: &Theme) -> El {
    row()
        .key("status-bar")
        .role("status")
        .label("Document statistics")
        .pin(None, None, Some(0.0), Some(0.0))
        .h(theme::STATUS_HEIGHT)
        .pl(10.0)
        .pr(12.0)
        .gap(10.0)
        .items_center()
        .fill(theme.bg_secondary)
        .border_sides([1.0, 0.0, 0.0, 1.0], theme.border)
        .corners([theme::STATUS_RADIUS, 0.0, 0.0, 0.0])
        .child(item(theme, "7 backlinks"))
        .child(item(theme, "6 properties"))
        .child(item(theme, "297 words"))
        .child(item(theme, "1,726 characters"))
}

fn item(theme: &Theme, label: &str) -> El {
    text(label)
        .font(theme::status())
        .color(theme.text_faint)
        .nowrap()
}
