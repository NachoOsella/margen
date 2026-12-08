//! The command registry: one row per action the shell can run, its id, its palette name and the
//! hotkey the vault's bindings give it.
//!
//! Every feature module lists its own commands with `commands()`; the shell concatenates them, so
//! a new lane adds a module provider instead of editing one shared list. Hotkeys resolve through
//! `core-config` for the host platform, and the palette lists commands the user picked recently
//! first.

use core_config::{Chord, Platform, commands as ids};
use rune::Tx;

use crate::State;

/// One row of the command palette.
pub struct Command {
    /// The command id, as `core-config` binds it.
    pub id: &'static str,
    /// The name shown in the palette.
    pub name: &'static str,
    /// Whether a held hotkey may run it again on auto-repeat.
    pub repeatable: bool,
    run: fn(&mut State, &mut Tx),
    /// Whether the action can run now; a disabled command does nothing from any entry point.
    enabled: fn(&State) -> bool,
}

impl Command {
    pub const fn new(id: &'static str, name: &'static str, run: fn(&mut State, &mut Tx)) -> Self {
        Self {
            id,
            name,
            repeatable: false,
            run,
            enabled: |_| true,
        }
    }

    /// Marks a command safe to run again while its hotkey auto-repeats. Off by default: a held
    /// close-tab or new-tab chord acts once.
    pub const fn repeatable(mut self) -> Self {
        self.repeatable = true;
        self
    }

    /// Limits the command to states where `enabled` holds, such as history that can step.
    pub const fn when(mut self, enabled: fn(&State) -> bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The name in the active language.
    pub fn title(&self) -> &'static str {
        crate::i18n::command_name(self.id, self.name)
    }

    /// Runs the action. Callers go through [`run`] so the palette closes first.
    pub fn run(&self, state: &mut State, tx: &mut Tx) {
        (self.run)(state, tx);
    }
}

/// The commands the shell itself owns: tabs, history, the explorer and note creation.
pub fn shell_commands() -> Vec<Command> {
    vec![
        Command::new("app:focus-explorer", "Focus file explorer", focus_explorer),
        // Creating, renaming and trashing notes belong to `notes_ops`, which owns the workspace
        // worker; the shell only dispatches their ids.
        Command::new(ids::SETTINGS, "Open settings", |state, tx| {
            state.open_settings(tx);
        }),
        Command::new(ids::NEW_TAB, "New tab", |state, tx| {
            let pane = state.active_pane;
            state.new_empty_tab(pane, tx);
        }),
        Command::new(ids::CLOSE_TAB, "Close current tab", |state, tx| {
            state.close_active_tab(tx);
        }),
        Command::new(ids::NEXT_TAB, "Next tab", |state, tx| {
            let pane = state.active_pane;
            state.cycle_tab(pane, 1, tx);
        }),
        Command::new(ids::PREVIOUS_TAB, "Previous tab", |state, tx| {
            let pane = state.active_pane;
            state.cycle_tab(pane, -1, tx);
        }),
        Command::new(ids::BACK, "Navigate back", |state, tx| {
            let pane = state.active_pane;
            state.go_back(pane, tx);
        })
        .when(|state| state.can_back(state.active_pane)),
        Command::new(ids::FORWARD, "Navigate forward", |state, tx| {
            let pane = state.active_pane;
            state.go_forward(pane, tx);
        })
        .when(|state| state.can_forward(state.active_pane)),
        Command::new(ids::SPLIT_RIGHT, "Split right", |state, tx| {
            let pane = state.active_pane;
            state.split_right(pane, tx);
        }),
    ]
}

/// Runs a command from a hotkey or the ribbon: closes the palette, then runs the action. Palette
/// picks go through [`run_from_palette`] so they update the recent order.
pub fn run(state: &mut State, id: &str, tx: &mut Tx) {
    state.palette.close();
    let Some(action) = state
        .commands
        .iter()
        .find(|command| command.id == id)
        .map(|command| (command.run as fn(&mut State, &mut Tx), command.enabled))
    else {
        return;
    };
    if action.1(state) {
        action.0(state, tx);
    }
}

/// Runs a command picked in the palette and moves it to the front of the recent order.
pub fn run_from_palette(state: &mut State, id: &'static str, tx: &mut Tx) {
    state.palette.record(id);
    run(state, id, tx);
}

/// Commands that match the palette's query, recently picked first, then in registry order.
pub fn matches(state: &State) -> Vec<&'static str> {
    let query = state.palette.query.text.trim();
    let mut found: Vec<&'static str> = state
        .commands
        .iter()
        .filter(|command| is_subsequence(query, command.title()))
        .map(|command| command.id)
        .collect();
    found.sort_by_key(|id| {
        state
            .palette
            .recent
            .iter()
            .position(|seen| seen == id)
            .unwrap_or(usize::MAX)
    });
    found
}

/// The keycaps of a command's first hotkey, resolved for the host platform: `["Ctrl", "O"]` on
/// Linux and `["⌘", "O"]` on macOS.
pub fn hotkey(state: &State, id: &str) -> Vec<String> {
    let Some(sequence) = state.hotkeys.bindings().bindings_for(id).first() else {
        return Vec::new();
    };
    sequence
        .resolved(state.hotkeys.platform())
        .chords()
        .iter()
        .flat_map(|chord| keycaps(*chord, state.hotkeys.platform()))
        .collect()
}

fn keycaps(chord: Chord, platform: Platform) -> Vec<String> {
    let modifiers = chord.modifiers();
    let mut caps = Vec::new();
    if platform == Platform::MacOs {
        if modifiers.control {
            caps.push("⌃".to_owned());
        }
        if modifiers.alt {
            caps.push("⌥".to_owned());
        }
        if modifiers.shift {
            caps.push("⇧".to_owned());
        }
        if modifiers.command {
            caps.push("⌘".to_owned());
        }
    } else {
        if modifiers.control {
            caps.push("Ctrl".to_owned());
        }
        if modifiers.command {
            caps.push("Cmd".to_owned());
        }
        if modifiers.alt {
            caps.push("Alt".to_owned());
        }
        if modifiers.shift {
            caps.push("Shift".to_owned());
        }
    }
    caps.push(chord.key().to_string());
    caps
}

/// Whether every character of `query` appears in `text`, in order, ignoring case and the
/// spaces that separate query tokens.
pub fn is_subsequence(query: &str, text: &str) -> bool {
    let mut wanted = query
        .chars()
        .flat_map(|character| character.to_lowercase())
        .filter(|character| !character.is_whitespace());
    let mut next = wanted.next();
    for character in text.chars() {
        let Some(want) = next else {
            return true;
        };
        if character.to_lowercase().eq(std::iter::once(want)) {
            next = wanted.next();
        }
    }
    next.is_none()
}

/// Opens the explorer and focuses the open note's row, expanding its folders first.
fn focus_explorer(state: &mut State, tx: &mut Tx) {
    state.open_sidebar();
    let target = state.active_path().map(str::to_owned).or_else(|| {
        state
            .tree
            .children()
            .first()
            .map(|node| node.path.as_str().to_owned())
    });
    if let Some(path) = target {
        state.reveal_ancestors(&path);
        // The tree builds only the rows near its viewport: reveal the row, then focus it once
        // it is mounted.
        let key = format!("tree:{path}");
        tx.scroll_into_view_in(crate::sidebar::TREE_SCROLL, key.clone());
        tx.focus_when_shown(key, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsequence_matching_ignores_case_and_token_spaces() {
        assert!(is_subsequence("focus exp", "Focus file explorer"));
        assert!(is_subsequence("", "Anything"));
        assert!(!is_subsequence("toggle z", "Toggle left sidebar"));
        assert!(is_subsequence("FFE", "Focus file explorer"));
    }
}
