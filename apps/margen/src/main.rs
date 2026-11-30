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
            collapsed: sidebar::DEFAULT_COLLAPSED.iter().copied().collect(),
        }
    }
}

fn view(state: &State, _: &mut Cx<State>) -> El {
    let theme = theme::Theme::obsidian_dark();
    let mut shell = row().w_full().h_full().fill(theme.bg_primary);
    if state.sidebar_open {
        shell = shell
            .child(ribbon::view(&theme, true))
            .child(sidebar::view(&theme, &state.collapsed));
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
    use rune::{Env, Runtime};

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
