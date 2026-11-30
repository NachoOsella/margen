//! The ribbon: a narrow strip of vault-level actions on the far left.

use rune::{El, col};

use crate::i18n::{Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{icon_button, placeholder_button};

pub fn view(theme: &Theme, sidebar_open: bool) -> El {
    col()
        .key("ribbon")
        .role("toolbar")
        .label(t(Msg::Ribbon))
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
                    t(Msg::CollapseSidebar)
                } else {
                    t(Msg::ExpandSidebar)
                },
                &icons::SIDEBAR,
            )
            .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
            .on_press_tx(|s: &mut crate::State, tx: &mut rune::Tx| {
                s.toggle_sidebar();
                let target = if s.sidebar_open {
                    "sidebar-toggle"
                } else {
                    "sidebar-rail-toggle"
                };
                tx.focus(target, tx.focus_visible());
            }),
        )
        .child(
            placeholder_button(theme, "ribbon-new-note", t(Msg::NewNote), &icons::FILE_PLUS)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-search", t(Msg::Search), &icons::SEARCH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            icon_button(theme, "ribbon-graph", t(Msg::GraphView), &icons::GRAPH)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    let pane = crate::graph::open(state);
                    tx.focus(crate::graph::canvas_key(pane), true);
                }),
        )
        .child(
            placeholder_button(theme, "ribbon-canvas", t(Msg::Canvas), &icons::LAYOUT_GRID)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            placeholder_button(theme, "ribbon-daily", t(Msg::DailyNotes), &icons::CALENDAR)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON),
        )
        .child(
            icon_button(theme, "ribbon-sync", t(Msg::GitHubSync), &icons::SYNC)
                .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
                .on_press_tx(|state: &mut crate::State, tx: &mut rune::Tx| {
                    state.open_sync_panel(tx);
                }),
        )
        .child(
            icon_button(
                theme,
                "ribbon-command",
                t(Msg::CommandPalette),
                &icons::TERMINAL,
            )
            .size(theme::RIBBON_BUTTON, theme::RIBBON_BUTTON)
            .on_press_tx(|state: &mut crate::State, _: &mut rune::Tx| {
                state.open_palette(crate::palette::Mode::Commands);
            }),
        )
}
