//! Margen's window: the static Obsidian-style shell that the editor, vault and study views grow
//! into.
//!
//! `cargo run -p margen` opens the window. Debug builds also accept Rune's headless flags, so
//! `cargo run -p margen -- --snap target/shell.png` renders the same view without a window and
//! `--tree` dumps its elements.

#![forbid(unsafe_code)]

mod icons;
mod ribbon;
mod sidebar;
mod statusbar;
mod theme;
mod tree;
mod widgets;
mod workspace;

use std::collections::HashSet;

use rune::{AppSpec, Cx, El, row};

pub struct State {
    sidebar_open: bool,
    collapsed: HashSet<&'static str>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            collapsed: tree::DEFAULT_COLLAPSED.iter().copied().collect(),
        }
    }
}

fn view(state: &State, cx: &mut Cx<State>) -> El {
    let theme = theme::Theme::obsidian_dark();
    cx.focus_ring(2.0, 2.0, theme.accent);
    let mut shell = row().w_full().h_full().fill(theme.bg_primary);
    if state.sidebar_open {
        shell = shell.child(ribbon::view(&theme, true)).child(sidebar::view(
            &theme,
            tree::TREE,
            tree::ACTIVE_FILE,
            &state.collapsed,
        ));
    } else {
        shell = shell.child(ribbon::view(&theme, false));
    }
    shell.child(workspace::view(&theme))
}

fn main() {
    rune::run(AppSpec {
        min_size: Some((900.0, 600.0)),
        ..AppSpec::new("Margen", (1500.0, 844.0), State::default, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn shell() -> Runtime<State> {
        let mut rt = Runtime::new(State::default(), view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    #[test]
    fn the_shell_has_a_ribbon_tree_tab_and_status_bar() {
        let rt = shell();
        for key in [
            "ribbon",
            "sidebar",
            "file-tree",
            "tab-active-projects",
            "note-content",
            "status-bar",
        ] {
            let (rect, _) = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key} is laid out"));
            assert!(rect[2] > 0.0 && rect[3] > 0.0, "{key} has a visible size");
        }

        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| e.text.as_deref() == Some("7 backlinks")),
            "status bar shows backlink count"
        );
        assert!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some("index-active-projects")
                    && e.fill == theme::Theme::obsidian_dark().item_active),
            "the active file is highlighted"
        );
        assert!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some("tab-active-projects") && e.item_selected),
            "the open tab is selected"
        );
        let (status, _) = rt.presented("status-bar").expect("status bar is laid out");
        assert_eq!(
            status[0] + status[2],
            1500.0,
            "status box meets the right edge"
        );
        assert_eq!(
            status[1] + status[3],
            844.0,
            "status box meets the bottom edge"
        );
    }

    #[test]
    fn collapsing_the_sidebar_leaves_a_rail_to_reopen_it() {
        let mut rt = shell();
        let (x, y) = rt
            .find("sidebar-toggle")
            .expect("sidebar toggle is visible");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(!rt.state.sidebar_open);
        assert!(rt.find("sidebar").is_none(), "the sidebar leaves the shell");
        let (x, y) = rt
            .find("sidebar-rail-toggle")
            .expect("the ribbon can bring the sidebar back");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.sidebar_open);
        assert!(rt.find("sidebar").is_some());
    }

    #[test]
    fn keyboard_toggle_collapses_and_reopens_with_focus_moving_between_toggles() {
        let mut rt = shell();
        let press = |rt: &mut Runtime<State>, key: Key| {
            rt.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            rt.frame(0.0);
        };

        press(&mut rt, Key::Tab);
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("sidebar-toggle"));

        press(&mut rt, Key::Text(" ".into()));
        assert!(!rt.state.sidebar_open);
        assert_eq!(
            rt.presented_focus_key(),
            Some("sidebar-rail-toggle"),
            "focus moves to the always-visible ribbon toggle"
        );

        press(&mut rt, Key::Text(" ".into()));
        assert!(rt.state.sidebar_open);
        assert_eq!(
            rt.presented_focus_key(),
            Some("sidebar-toggle"),
            "reopening returns focus to the sidebar header"
        );
    }

    #[test]
    fn page_down_scrolls_the_focused_note_while_the_tree_stays_put() {
        let mut rt = Runtime::new(State::default(), view, (900.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let note = rt.presented("note-content").expect("note content").0;
        let viewport = rt.presented("note-viewport").expect("note viewport").0;
        assert!(note[3] > viewport[3], "the note overflows its viewport");
        let tree = rt.presented("file-tree").expect("file tree").0;
        let sidebar = rt.presented("sidebar").expect("sidebar").0;
        assert!(tree[3] > sidebar[3], "the tree overflows the sidebar");

        rt.update(|_, tx| tx.focus("note-viewport", true));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some("note-viewport"));

        let before_note = rt.presented("note-content").expect("note content").0[1];
        let before_tree = rt.presented("assets").expect("assets row").0[1];
        rt.key(KeyEvent {
            key: Key::PageDown,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        let after_note = rt.presented("note-content").expect("note content").0[1];
        let after_tree = rt.presented("assets").expect("assets row").0[1];
        assert!(
            after_note < before_note - 100.0,
            "Page Down pages the note: {before_note} -> {after_note}"
        );
        assert_eq!(
            after_tree, before_tree,
            "Page Down leaves the file tree alone"
        );
    }

    #[test]
    fn collapsing_a_folder_hides_its_files() {
        let mut rt = shell();
        assert!(rt.find("index-by-area").is_some());
        let (x, y) = rt.find("index").expect("index folder is visible");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.collapsed.contains("index"));
        assert!(
            rt.find("index-by-area").is_none(),
            "children leave the tree when the folder folds"
        );
    }
}
