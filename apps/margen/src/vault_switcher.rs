//! Vault switcher state and command registration. Opus 4A crafts the full modal view.

use rune::{El, TextEdit, Tx, col};

use crate::State;
use crate::commands::Command;
use crate::i18n::{Msg, t};
use crate::theme::Theme;

/// Maximum recent vaults remembered per device.
pub const MAX_RECENT_VAULTS: usize = 10;

/// UI state for the vault switcher modal.
#[derive(Default)]
pub struct VaultSwitcherState {
    pub open: bool,
    pub path_input: TextEdit,
    pub selected: usize,
    pub error: Option<String>,
    pub previous_focus: Option<String>,
}

impl VaultSwitcherState {
    pub fn step(&mut self, delta: isize, count: usize) {
        if count == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        self.selected = next;
    }
}

pub fn commands() -> Vec<Command> {
    vec![Command::new(
        "vault:switch",
        t(Msg::SwitchVault),
        |state, tx| {
            state.open_vault_switcher(tx);
        },
    )]
}

pub fn view(theme: &Theme, _state: &State) -> El {
    col()
        .key("vault-switcher:overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(theme.scrim())
        .child(
            col()
                .key("vault-switcher:modal")
                .role("dialog")
                .label(t(Msg::VaultSwitcherTitle))
                .modal_tx(true, |state: &mut State, tx: &mut Tx| {
                    state.close_vault_switcher(tx);
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rune::{Env, Runtime};

    use crate::{State, commands, on_key, poll, view};

    fn scratch_vault(files: &[(&str, &str)]) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "margen-vault-switch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (rel, body) in files {
            let file = dir.join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, body).unwrap();
        }
        dir
    }

    #[test]
    fn switching_vault_validates_folder_protects_dirty_edits_and_updates_recents() {
        let one = scratch_vault(&[("Alpha.md", "# Alpha\n")]);
        let two = scratch_vault(&[("Beta.md", "# Beta\n")]);
        let mut rt = Runtime::new(
            State::open_with(vec![one.clone()], true, false),
            view,
            (1000.0, 700.0),
            Env::new(true, 1.0),
        );
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);

        rt.update(|state, tx| commands::run(state, "vault:switch", tx));
        assert!(rt.state.vault_switcher.open);

        rt.update(|state, tx| state.switch_vault(one.join("missing"), tx));
        assert!(rt.state.vault_switcher.open);
        assert!(rt.state.vault_switcher.error.is_some());

        // Dirty edits in non-persisted mode must refuse switch rather than discard buffer.
        rt.update(|state, tx| {
            let id = state.panes[0].tabs[0].id;
            state.panes[0].tabs[0].editor.text.insert(" unsaved");
            state.editor_changed(id, tx);
            state.switch_vault(two.clone(), tx);
        });
        assert!(rt.state.vault_switcher.open);
        assert_eq!(rt.state.active_path(), Some("Alpha.md"));

        // Undo dirty state and switch cleanly.
        rt.update(|state, tx| {
            state.panes[0].tabs[0].editor.dirty = false;
            state.switch_vault(two.clone(), tx);
        });
        assert!(!rt.state.vault_switcher.open);
        assert_eq!(rt.state.active_path(), Some("Beta.md"));
        assert!(
            rt.state.recent_vaults.len() >= 2,
            "recents track switched vaults: {:?}",
            rt.state.recent_vaults
        );

        let _ = std::fs::remove_dir_all(&one);
        let _ = std::fs::remove_dir_all(&two);
    }
}
