//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, col};

use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{icon_button, placeholder_button};

pub fn view(theme: &Theme, sidebar_open: bool) -> El {
    col()
        .key("ribbon")
        .role("toolbar")
        .label("Ribbon")
        .w(theme::RIBBON_WIDTH)
        .h_full()
        .fill(theme.bg_secondary)
        .py(4.0)
        .gap(theme::RIBBON_GAP)
        .items_center()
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
            .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
            .on_press_tx(|s: &mut crate::State, tx: &mut rune::Tx| {
                s.sidebar_open = !s.sidebar_open;
                let target = if s.sidebar_open {
                    "sidebar-toggle"
                } else {
                    "sidebar-rail-toggle"
                };
                tx.focus(target, tx.focus_visible());
            }),
        )
        .child(
            placeholder_button(theme, "ribbon-new-note", "New note", &icons::FILE_PLUS)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-search", "Search", &icons::SEARCH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-graph", "Graph view", &icons::GRAPH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-canvas", "Canvas", &icons::LAYOUT_GRID)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-daily", "Daily notes", &icons::CALENDAR)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            icon_button(theme, "ribbon-command", "Command palette", &icons::TERMINAL)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, _: &mut rune::Tx| {
                    state.open_palette(crate::palette::Mode::Commands);
                }),
        )
}
