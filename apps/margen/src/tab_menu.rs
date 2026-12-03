//! The tab strip's chevron menu and the pane's more menu: both close on an outside click or
//! Escape and hand focus back to the control that opened them.

use rune::{Color, El, Icon, Tx, col, el, icon, row, text};

use crate::i18n::{self, Lang, Msg, t};
use crate::icons;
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

/// The tallest a menu pinned `top` points down the window grows before it scrolls.
fn menu_max_height(state: &State, top: f32) -> f32 {
    if state.window_height <= 0.0 {
        return f32::INFINITY;
    }
    (state.window_height - top - 12.0).max(120.0)
}

pub fn tab_menu(theme: &Theme, state: &State, pane_index: usize, pane: &Pane) -> El {
    const TOP: f32 = 44.0;
    let mut menu = col()
        .key(pane_key(pane_index, "tab-menu"))
        .role("menu")
        .label(t(Msg::OpenTabs))
        .pin(None, Some(TOP), Some(8.0), None)
        .w(240.0)
        // Many open tabs scroll inside the menu instead of running off the window.
        .max_h(menu_max_height(state, TOP))
        .scroll(rune::ScrollSpec::default())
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
            row()
                .key(format!("pane:{pane_index}:tab-menu:{}", tab.id))
                .role("menuitem")
                .label(title.clone())
                .focusable(true)
                .press_on_return()
                .no_focus_ring()
                .w_full()
                .h(theme.menu_row_height() + 2.0)
                .px(8.0)
                .gap(8.0)
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .fill(if active {
                    theme.item_active
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if active {
                    theme.item_active
                } else {
                    theme.menu_hover()
                })
                .focus_fill(if active {
                    theme.item_active
                } else {
                    theme.menu_hover()
                })
                .press_scale(0.98)
                .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.activate_tab(pane_index, index, tx);
                    state.close_tab_menu();
                    tx.focus(active_tab_key(state, pane_index), true);
                })
                .child(
                    // A check marks the active tab, as the dropdowns mark their choice.
                    el().size(14.0, 14.0)
                        .center()
                        .a11y_hidden()
                        .child(if active {
                            icon(&icons::CHECK, 14.0).color(theme.accent)
                        } else {
                            el()
                        }),
                )
                .child(
                    text(title)
                        .font(theme.ui(if active { 500.0 } else { 400.0 }))
                        .color(if active {
                            theme.text_normal
                        } else {
                            theme.text_muted
                        })
                        .grow(1.0)
                        .min_w(0.0)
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
    const TOP: f32 = 84.0;
    // The menu sizes to its longest action and keycaps, between a floor and a ceiling, so a
    // Spanish label or a wide UI font is not cut short.
    let mut menu = col()
        .key(pane_key(pane, "more-menu"))
        .role("menu")
        .label(t(Msg::PaneOptions))
        .pin(None, Some(TOP), Some(8.0), None)
        .min_w(theme::MENU_WIDTH + 30.0)
        .max_w(360.0)
        .max_h(menu_max_height(state, TOP))
        .scroll(rune::ScrollSpec::default())
        .padding(4.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            state.close_more();
            tx.focus(pane_key(pane, "view-more"), true);
        });
    use core_config::commands as ids;
    if note_path.is_some() {
        let (reading, glyph) = match tab.editor.mode {
            crate::editor_view::Mode::Live | crate::editor_view::Mode::Source => {
                (t(Msg::ReadingView), &icons::BOOK_OPEN)
            }
            crate::editor_view::Mode::Reading => (t(Msg::LivePreview), &icons::PENCIL),
        };
        menu = menu.child(item(
            theme,
            state,
            pane,
            "more-mode",
            reading,
            glyph,
            ids::TOGGLE_READING_VIEW,
            Danger::No,
            move |state, tx| {
                state.close_more();
                state.toggle_editor_mode(pane, tx);
            },
        ));
        let (source, glyph) = match tab.editor.mode {
            crate::editor_view::Mode::Source => (t(Msg::LivePreviewMode), &icons::PENCIL),
            _ => (t(Msg::SourceMode), &icons::TERMINAL),
        };
        menu = menu.child(item(
            theme,
            state,
            pane,
            "more-source",
            source,
            glyph,
            "markdown:source-mode",
            Danger::No,
            move |state, tx| {
                state.close_more();
                state.toggle_source_mode(pane, tx);
            },
        ));
    }
    if let Some(path) = note_path {
        let review_path = path.to_owned();
        menu = menu.child(separator(theme)).child(item(
            theme,
            state,
            pane,
            "more-study-note",
            label("Review flashcards", "Repasar tarjetas"),
            &icons::CARDS,
            "",
            Danger::No,
            move |state, _| {
                state.close_more();
                state.start_study(Scope::Note(review_path.clone()));
            },
        ));
        let quick_path = path.to_owned();
        menu = menu.child(item(
            theme,
            state,
            pane,
            "more-study-quick",
            label("Quick review", "Repaso rápido"),
            &icons::FLASHCARDS,
            "",
            Danger::No,
            move |state, _| {
                state.close_more();
                state.start_session(Scope::Note(quick_path.clone()), Mode::Quick);
            },
        ));
    }
    menu = menu.child(separator(theme)).child(item(
        theme,
        state,
        pane,
        "split-right",
        t(Msg::SplitRight),
        &icons::SPLIT,
        ids::SPLIT_RIGHT,
        Danger::No,
        move |state, tx| {
            state.split_right(pane, tx);
        },
    ));
    if note_path.is_some() {
        menu = menu
            .child(item(
                theme,
                state,
                pane,
                "more-rename",
                t(Msg::RenameFile),
                &icons::PENCIL,
                ids::RENAME,
                Danger::No,
                move |state, tx| {
                    state.close_more();
                    state.begin_rename(tx);
                },
            ))
            .child(item(
                theme,
                state,
                pane,
                "more-delete",
                t(Msg::DeleteFile),
                &icons::TRASH,
                ids::DELETE,
                Danger::Yes,
                move |state, tx| {
                    state.close_more();
                    state.begin_delete(tx);
                },
            ));
    }
    menu.child(separator(theme)).child(item(
        theme,
        state,
        pane,
        "more-close",
        t(Msg::CloseCurrentTab),
        &icons::CLOSE,
        ids::CLOSE_TAB,
        Danger::No,
        move |state, tx| {
            state.close_more();
            state.close_active_tab(tx);
        },
    ))
}

/// The widest a more-menu label asks to be before it truncates.
const LABEL_MAX_WIDTH: f32 = 220.0;

/// One menu row: a leading glyph, the action and the keys bound to `command`, if any.
#[allow(clippy::too_many_arguments)]
fn item(
    theme: &Theme,
    state: &State,
    pane: usize,
    suffix: &str,
    label: &str,
    glyph: &'static Icon,
    command: &str,
    tier: Danger,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let ink = match tier {
        Danger::No => theme.text_normal,
        Danger::Yes => theme.danger,
    };
    let mut row = row()
        .key(pane_key(pane, suffix))
        .role("menuitem")
        .label(label)
        .focusable(true)
        .press_on_return()
        .no_focus_ring()
        .hover_group_pointer()
        .w_full()
        .h(theme.menu_row_height() + 2.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .hover_fill(match tier {
            Danger::No => theme.menu_hover(),
            Danger::Yes => theme.danger.alpha(0.12),
        })
        .focus_fill(match tier {
            Danger::No => theme.menu_hover(),
            Danger::Yes => theme.danger.alpha(0.12),
        })
        .press_fill(theme.item_active)
        .press_scale(0.98)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(on_press)
        .child(
            icon(glyph, 15.0)
                .color(match tier {
                    Danger::No => theme.text_faint,
                    Danger::Yes => theme.danger,
                })
                .group_color(ink),
        )
        .child(
            // The label asks for its full width, so the menu grows to fit it up to its
            // ceiling; only a label longer than that truncates.
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(ink)
                .grow(1.0)
                .min_w(
                    rune::text::measure(label, &[], theme.ui(400.0), None)
                        .0
                        .ceil()
                        .min(LABEL_MAX_WIDTH),
                )
                .truncate()
                .help_when_truncated(label.to_owned()),
        );
    if !command.is_empty() {
        for cap in crate::commands::hotkey(state, command) {
            row = row.child(theme.keycap(cap));
        }
    }
    row
}

/// Whether a menu row destroys something and reads in the danger color.
#[derive(Clone, Copy)]
enum Danger {
    No,
    Yes,
}

/// A hairline between groups of menu rows.
fn separator(theme: &Theme) -> El {
    el().w_full()
        .h(1.0)
        .my(4.0)
        .fill(theme.border)
        .a11y_hidden()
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
            "more-source",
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
    fn the_source_item_toggles_source_mode_and_closes_the_menu() {
        use crate::editor_view::Mode as View;
        let mut rt = shell();
        open_more(&mut rt);
        click(&mut rt, &pane_key(0, "more-source"));
        assert_eq!(rt.state.panes[0].active_tab().editor.mode, View::Source);
        assert!(rt.find(&pane_key(0, "more-menu")).is_none());

        open_more(&mut rt);
        let label = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(&pane_key(0, "more-source")))
            .and_then(|element| element.label);
        assert_eq!(label.as_deref(), Some(t(Msg::LivePreviewMode)));
        click(&mut rt, &pane_key(0, "more-source"));
        assert_eq!(rt.state.panes[0].active_tab().editor.mode, View::Live);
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
