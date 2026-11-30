//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, col};

use crate::icons;
use crate::theme::Theme;
use crate::widgets::icon_button;

pub fn view(theme: &Theme, sidebar_open: bool) -> El {
    let ribbon = col()
        .key("ribbon")
        .role("toolbar")
        .label("Ribbon")
        .w(44.0)
        .h_full()
        .fill(theme.bg_secondary)
        .py(4.0)
        .gap(6.0)
        .items_center();
    ribbon
        .child(
            icon_button(
                theme,
                "sidebar-rail-toggle",
                if sidebar_open {
                    "Collapse sidebar"
                } else {
                    "Expand sidebar"
                },
                &icons::SIDEBAR,
            )
            .size(32.0, 32.0)
            .on_press(|s: &mut crate::State| s.sidebar_open = !s.sidebar_open),
        )
        .child(
            icon_button(theme, "ribbon-new-note", "New note", &icons::FILE_PLUS).size(32.0, 32.0),
        )
        .child(icon_button(theme, "ribbon-search", "Search", &icons::SEARCH).size(32.0, 32.0))
        .child(icon_button(theme, "ribbon-graph", "Graph view", &icons::GRAPH).size(32.0, 32.0))
        .child(icon_button(theme, "ribbon-canvas", "Canvas", &icons::LAYOUT_GRID).size(32.0, 32.0))
        .child(icon_button(theme, "ribbon-daily", "Daily notes", &icons::CALENDAR).size(32.0, 32.0))
        .child(
            icon_button(theme, "ribbon-command", "Command palette", &icons::TERMINAL)
                .size(32.0, 32.0),
        )
}
