//! The tab strip's chevron menu and the pane's more menu: both close on an outside click or
//! Escape and hand focus back to the control that opened them.

use rune::{Color, El, Tx, col, el, text};

use crate::i18n::{self, Lang, Msg, t};
use crate::study::{Mode, Scope};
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

/// Text the shared catalog does not hold yet, in the language of `lang`.
fn text_in(lang: Lang, en: &'static str, es: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::Es => es,
    }
}

fn label(en: &'static str, es: &'static str) -> &'static str {
    text_in(i18n::active(), en, es)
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

/// The pane's chevron menu: everything the active tab can do, in the order a reader asks for it.
pub fn more_menu(theme: &Theme, state: &State, pane: usize) -> El {
    let tab = state.panes[pane].active_tab();
    let note_path = tab.note.as_ref().map(|note| note.path.as_str());
    let mut menu = col()
        .key(pane_key(pane, "more-menu"))
        .role("menu")
        .label(t(Msg::PaneOptions))
        .pin(None, Some(84.0), Some(8.0), None)
        .w(theme::MENU_WIDTH)
        .padding(4.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            state.close_more();
            tx.focus(pane_key(pane, "view-more"), true);
        });
    if note_path.is_some() {
        let reading = match tab.editor.mode {
            crate::editor_view::Mode::Live => t(Msg::ReadingView),
            crate::editor_view::Mode::Reading => t(Msg::LivePreview),
        };
        menu = menu.child(item(theme, pane, "more-mode", reading, move |state, tx| {
            state.close_more();
            state.toggle_editor_mode(pane, tx);
        }));
    }
    if let Some(path) = note_path {
        let review_path = path.to_owned();
        menu = menu.child(item(
            theme,
            pane,
            "more-study-note",
            label("Review flashcards", "Repasar tarjetas"),
            move |state, _| {
                state.close_more();
                state.start_study(Scope::Note(review_path.clone()));
            },
        ));
        let quick_path = path.to_owned();
        menu = menu.child(item(
            theme,
            pane,
            "more-study-quick",
            label("Quick review", "Repaso rápido"),
            move |state, _| {
                state.close_more();
                state.start_session(Scope::Note(quick_path.clone()), Mode::Quick);
            },
        ));
    }
    menu = menu.child(item(
        theme,
        pane,
        "split-right",
        t(Msg::SplitRight),
        move |state, tx| {
            state.split_right(pane, tx);
        },
    ));
    if note_path.is_some() {
        menu = menu
            .child(item(
                theme,
                pane,
                "more-rename",
                t(Msg::RenameFile),
                move |state, tx| {
                    state.close_more();
                    state.begin_rename(tx);
                },
            ))
            .child(item(
                theme,
                pane,
                "more-delete",
                t(Msg::DeleteFile),
                move |state, tx| {
                    state.close_more();
                    state.begin_delete(tx);
                },
            ));
    }
    menu.child(item(
        theme,
        pane,
        "more-close",
        t(Msg::CloseCurrentTab),
        move |state, tx| {
            state.close_more();
            state.close_active_tab(tx);
        },
    ))
}

fn item(
    theme: &Theme,
    pane: usize,
    suffix: &str,
    label: &str,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    el().key(pane_key(pane, suffix))
        .role("menuitem")
        .label(label)
        .focusable(true)
        .press_on_return()
        .w_full()
        .px(10.0)
        .py(6.0)
        .radius(theme::CONTROL_RADIUS)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.98)
        .on_press_tx(on_press)
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .w_full()
                .truncate(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use core_config::Language;
    use rune::{Env, Runtime};

    fn shell() -> Runtime<State> {
        let state = State::open(vec![crate::fixture::root()], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    fn open_more(rt: &mut Runtime<State>) {
        click(rt, &pane_key(0, "view-more"));
        assert!(
            rt.find(&pane_key(0, "more-menu")).is_some(),
            "the pane menu opens"
        );
    }

    #[test]
    fn the_menu_offers_every_action_for_a_note() {
        let mut rt = shell();
        open_more(&mut rt);
        for suffix in [
            "more-mode",
            "more-study-note",
            "more-study-quick",
            "split-right",
            "more-rename",
            "more-delete",
            "more-close",
        ] {
            assert!(
                rt.find(&pane_key(0, suffix)).is_some(),
                "{suffix} is in the note menu"
            );
        }
    }

    #[test]
    fn the_mode_item_switches_the_active_tab_and_closes_the_menu() {
        let mut rt = shell();
        assert_eq!(
            rt.state.panes[0].active_tab().editor.mode,
            crate::editor_view::Mode::Live
        );
        open_more(&mut rt);
        click(&mut rt, &pane_key(0, "more-mode"));
        assert_eq!(
            rt.state.panes[0].active_tab().editor.mode,
            crate::editor_view::Mode::Reading
        );
        assert!(
            rt.find(&pane_key(0, "more-menu")).is_none(),
            "choosing an item closes the menu"
        );
    }

    #[test]
    fn review_starts_the_session_for_the_open_note() {
        let mut rt = shell();
        assert!(!rt.state.study.is_open());
        open_more(&mut rt);
        click(&mut rt, &pane_key(0, "more-study-note"));
        assert!(rt.state.study.is_open(), "the review session opens");
        assert!(
            rt.find(&pane_key(0, "more-menu")).is_none(),
            "the menu steps aside for the overlay"
        );
    }

    #[test]
    fn rename_and_delete_open_their_prompts_and_close_the_menu() {
        let mut rt = shell();
        open_more(&mut rt);
        click(&mut rt, &pane_key(0, "more-rename"));
        assert!(matches!(
            rt.state.notes.dialog,
            Some(crate::notes_ops::Dialog::Rename { .. })
        ));
        assert!(rt.find(&pane_key(0, "more-menu")).is_none());

        rt.update(|state, tx| state.cancel_dialog(tx));
        rt.frame(0.0);
        open_more(&mut rt);
        click(&mut rt, &pane_key(0, "more-delete"));
        assert!(matches!(
            rt.state.notes.dialog,
            Some(crate::notes_ops::Dialog::Delete { .. })
        ));
        assert!(rt.find(&pane_key(0, "more-menu")).is_none());
    }

    #[test]
    fn an_empty_tab_keeps_the_pane_actions_only() {
        let mut rt = shell();
        rt.update(|state, tx| state.new_empty_tab(0, tx));
        rt.frame(0.0);
        open_more(&mut rt);
        assert!(rt.find(&pane_key(0, "split-right")).is_some());
        assert!(rt.find(&pane_key(0, "more-close")).is_some());
        for suffix in [
            "more-mode",
            "more-study-note",
            "more-study-quick",
            "more-rename",
            "more-delete",
        ] {
            assert!(
                rt.find(&pane_key(0, suffix)).is_none(),
                "{suffix} needs a note"
            );
        }
    }

    #[test]
    fn the_study_items_speak_both_languages() {
        assert_eq!(
            text_in(Lang::En, "Review flashcards", "Repasar tarjetas"),
            "Review flashcards"
        );
        i18n::set(Language::Es);
        assert_eq!(
            label("Review flashcards", "Repasar tarjetas"),
            "Repasar tarjetas"
        );
        i18n::set(Language::En);
        assert_eq!(
            label("Review flashcards", "Repasar tarjetas"),
            "Review flashcards"
        );
    }
}
