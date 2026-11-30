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
