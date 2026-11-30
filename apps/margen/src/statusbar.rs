//! The status bar: a quiet strip of document counts at the bottom right of the workspace.

use rune::{El, row, text};

use crate::theme::Theme;

pub fn view(theme: &Theme) -> El {
    row()
        .key("status-bar")
        .role("status")
        .label("Document statistics")
        .w_full()
        .h(22.0)
        .px(12.0)
        .gap(14.0)
        .justify_end()
        .items_center()
        .child(item(theme, "7 backlinks"))
        .child(item(theme, "6 properties"))
        .child(item(theme, "297 words"))
        .child(item(theme, "1,726 characters"))
}

fn item(theme: &Theme, label: &str) -> El {
    text(label)
        .font(rune::TextStyle::new(11.5, 400.0).lh(16.0))
        .color(theme.text_faint)
        .nowrap()
}
