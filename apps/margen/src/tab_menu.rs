//! The tab strip's chevron menu and the pane's more menu: both close on an outside click or
//! Escape and hand focus back to the control that opened them.

use rune::{Color, El, Tx, col, el, text};

use crate::i18n::{Msg, t};
use crate::theme::{self, Theme};
use crate::{Pane, State, pane_key};

/// Closes the menus of the pane and returns focus to the chevron that opened the tab menu.
pub fn dismiss_tab_menu(state: &mut State, pane: usize, tx: &mut Tx) {
    state.close_tab_menu();
    tx.focus(pane_key(pane, "tab-list-menu"), true);
}

/// Escape with a menu open: closes it and restores focus to its trigger.
pub fn dismiss_open_menu(state: &mut State, tx: &mut Tx) {
    if let Some(pane) = state.tab_menu {
        dismiss_tab_menu(state, pane, tx);
    }
    if let Some(pane) = state.more_menu {
        state.close_more();
        tx.focus(pane_key(pane, "view-more"), true);
    }
}

fn active_tab_key(state: &State, pane: usize) -> String {
    let pane_state = &state.panes[pane];
    format!("pane:{pane}:tab:{}", pane_state.tabs[pane_state.active].id)
}

pub fn tab_menu(theme: &Theme, pane_index: usize, pane: &Pane) -> El {
    let mut menu = col()
        .key(pane_key(pane_index, "tab-menu"))
        .role("menu")
        .label(t(Msg::OpenTabs))
        .pin(None, Some(44.0), Some(8.0), None)
        .w(240.0)
        .padding(4.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            dismiss_tab_menu(state, pane_index, tx);
        });
    for (index, tab) in pane.tabs.iter().enumerate() {
        let active = index == pane.active;
        let title = tab.title();
        menu = menu.child(
            el().key(format!("pane:{pane_index}:tab-menu:{}", tab.id))
                .role("menuitem")
                .label(title.clone())
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(theme::CONTROL_RADIUS)
                .fill(if active {
                    theme.item_active
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.item_hover)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.activate_tab(pane_index, index, tx);
                    state.close_tab_menu();
                    tx.focus(active_tab_key(state, pane_index), true);
                })
                .child(
                    text(title)
                        .font(theme.ui(400.0))
                        .color(if active {
                            theme.text_normal
                        } else {
                            theme.text_muted
                        })
                        .w_full()
                        .truncate(),
                ),
        );
    }
    menu
}

pub fn more_menu(theme: &Theme, pane: usize) -> El {
    el().key(pane_key(pane, "more-menu"))
        .role("menu")
        .label(t(Msg::PaneOptions))
        .pin(None, Some(84.0), Some(8.0), None)
        .w(180.0)
        .padding(4.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            state.close_more();
            tx.focus(pane_key(pane, "view-more"), true);
        })
        .child(
            el().key(pane_key(pane, "split-right"))
                .role("menuitem")
                .label(t(Msg::SplitRight))
                .focusable(true)
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(theme::CONTROL_RADIUS)
                .hover_fill(theme.item_hover)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.split_right(pane, tx);
                })
                .child(
                    text(t(Msg::SplitRight))
                        .font(theme.ui(400.0))
                        .color(theme.text_normal),
                ),
        )
}

/// Headless scene: eight notes in eight tabs, the last one active.
pub fn scene_many_tabs(state: &mut State) {
    if !state.sync {
        return;
    }
    const NOTES: [&str; 8] = [
        "Welcome.md",
        "index/active-projects.md",
        "index/by-area.md",
        "index/config.md",
        "index/orphans.md",
        "index/stalled.md",
        "index/this-week.md",
        "Daily/2026-08-10.md",
    ];
    for (index, note) in NOTES.iter().enumerate() {
        if index > 0 {
            state.add_empty_tab_for_scene();
        }
        let _ = state.open_sync(note);
    }
}
