//! The vault switcher: a modal that opens a folder by path or one of the recent vaults.

use std::path::{Path, PathBuf};

use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::State;
use crate::commands::Command;
use crate::i18n::{Msg, t};
use crate::icons;
use crate::notes_ops::dialog_header;
use crate::theme::{self, Theme};
use crate::widgets::{Tier, button, icon_button};

/// Maximum recent vaults remembered per device.
pub const MAX_RECENT_VAULTS: usize = 10;

const INPUT_KEY: &str = "vault-switcher:input";
const LIST_KEY: &str = "vault-switcher:recent";
const ROW_HEIGHT: f32 = 44.0;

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

/// The folder a typed path names, with a leading `~` read as the home folder.
fn typed_path(input: &str) -> Option<PathBuf> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(rest) = input.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Some(home) = std::env::var_os("HOME")
    {
        return Some(PathBuf::from(home).join(rest.trim_start_matches('/')));
    }
    Some(PathBuf::from(input))
}

fn is_current(state: &State, recent: &str) -> bool {
    Path::new(recent) == state.vault_root()
}

/// Opens the typed folder, or the selected recent vault when the field is empty.
fn submit(state: &mut State, tx: &mut Tx) {
    if let Some(path) = typed_path(&state.vault_switcher.path_input.text) {
        state.switch_vault(path, tx);
        return;
    }
    let Some(recent) = state
        .recent_vaults
        .get(state.vault_switcher.selected)
        .cloned()
    else {
        return;
    };
    open_recent(state, recent, tx);
}

fn browse(state: &mut State, tx: &mut Tx) {
    state.vault_switcher.error = None;
    tx.open_folder(
        rune::FileDialogOptions {
            title: t(Msg::OpenVault).into(),
            ..Default::default()
        },
        |state: &mut State, result, tx| match result {
            Ok(Some(path)) => state.switch_vault(path, tx),
            Ok(None) => tx.focus(INPUT_KEY, true),
            Err(_) => {
                state.vault_switcher.error = Some(t(Msg::BrowseFoldersFailed).to_owned());
                tx.focus(INPUT_KEY, true);
            }
        },
    );
}

fn open_recent(state: &mut State, recent: String, tx: &mut Tx) {
    if is_current(state, &recent) {
        state.close_vault_switcher(tx);
    } else {
        state.switch_vault(PathBuf::from(recent), tx);
    }
}

fn input_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let count = state.recent_vaults.len();
    match event.key {
        Key::Down | Key::Up => {
            let delta = if event.key == Key::Down { 1 } else { -1 };
            state.vault_switcher.step(delta, count);
            if count > 0 {
                tx.scroll_into_view_in(LIST_KEY, row_key(state.vault_switcher.selected));
            }
            true
        }
        Key::Enter => {
            submit(state, tx);
            true
        }
        _ => false,
    }
}

fn row_key(index: usize) -> String {
    format!("vault-switcher:recent:{index}")
}

pub fn view(theme: &Theme, state: &State) -> El {
    let switcher = &state.vault_switcher;
    let field = text_input(&switcher.path_input, theme.ui(400.0))
        .key(INPUT_KEY)
        .label(t(Msg::OpenFolderPlaceholder))
        .single_line()
        .autofocus()
        .h(theme::CONTROL_HEIGHT + 2.0)
        .grow(1.0)
        .min_w(0.0)
        .px(10.0)
        .py(6.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(
            1.0,
            if switcher.error.is_some() {
                theme.warning.alpha(0.7)
            } else {
                theme.border
            },
        )
        .hover_border(theme.text_faint)
        .focus_border(theme.text_faint)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .placeholder(t(Msg::OpenFolderPlaceholder), theme.text_faint)
        .on_edit(|state: &mut State| &mut state.vault_switcher.path_input)
        .on_input_change(|state: &mut State, _: &mut Tx| state.vault_switcher.error = None)
        .on_input_key(input_key);
    let open = button(
        theme,
        "vault-switcher:open",
        t(Msg::OpenVault),
        Tier::Primary,
    )
    .h(theme::CONTROL_HEIGHT + 2.0)
    .on_press_tx(submit);
    let mut body = col()
        .w_full()
        .padding(theme::DIALOG_PAD)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(field)
                .child(open),
        )
        .child(
            row().child(
                button(
                    theme,
                    "vault-switcher:browse",
                    t(Msg::BrowseFolders),
                    Tier::Secondary,
                )
                .on_press_tx(browse),
            ),
        );
    if let Some(error) = &switcher.error {
        body = body.child(
            row()
                .key("vault-switcher:error")
                .role("alert")
                .label(error.clone())
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    el().size(6.0, 6.0)
                        .radius(3.0)
                        .fill(theme.warning)
                        .a11y_hidden(),
                )
                .child(
                    text(error.clone())
                        .font(theme.ui_small(400.0))
                        .color(theme.warning)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    if !state.recent_vaults.is_empty() {
        let selected = switcher.selected.min(state.recent_vaults.len() - 1);
        let mut list = col()
            .key(LIST_KEY)
            .role("listbox")
            .label(t(Msg::RecentVaults))
            .w_full()
            .max_h(ROW_HEIGHT * 6.0)
            .scroll(rune::ScrollSpec::default());
        for (index, recent) in state.recent_vaults.iter().enumerate() {
            list = list.child(recent_row(
                theme,
                index,
                recent,
                index == selected,
                is_current(state, recent),
            ));
        }
        body = body
            .child(
                text(t(Msg::RecentVaults))
                    .font(theme.ui_small(500.0))
                    .color(theme.text_faint)
                    .mt(8.0)
                    .px(10.0),
            )
            .child(list);
    }
    let title = if state.vault_root().as_os_str().is_empty() {
        t(Msg::OpenVault)
    } else {
        t(Msg::VaultSwitcherTitle)
    };
    col()
        .key("vault-switcher:overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(theme.scrim())
        .child(
            col()
                .key("vault-switcher:modal")
                .role("dialog")
                .label(title)
                .modal_tx(true, |state: &mut State, tx: &mut Tx| {
                    state.close_vault_switcher(tx);
                })
                .w(theme::DIALOG_WIDTH + 80.0)
                .radius(theme::DIALOG_RADIUS)
                .clip_rounded(theme::DIALOG_RADIUS)
                .fill(theme.bg_elevated)
                .border(1.0, theme.modal_border)
                .box_shadow(theme.modal_shadow())
                .child(dialog_header(
                    theme,
                    title,
                    Some(
                        icon_button(theme, "vault-switcher:close", t(Msg::Close), &icons::CLOSE)
                            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                                state.close_vault_switcher(tx);
                            }),
                    ),
                ))
                .child(body),
        )
}

/// One recent vault: its folder name over its full path. The open vault reads "Current" in
/// faint text at the end of its row.
fn recent_row(theme: &Theme, index: usize, recent: &str, selected: bool, current: bool) -> El {
    let path = Path::new(recent);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(recent)
        .to_owned();
    let target = recent.to_owned();
    let mut item = row()
        .key(row_key(index))
        .role("option")
        .label(name.clone())
        .focus_selected(selected)
        .hover_group_pointer()
        .w_full()
        .h(ROW_HEIGHT)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(if selected {
            theme.item_hover
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.vault_switcher.selected = index;
            open_recent(state, target.clone(), tx);
        })
        .child(
            icon(&icons::FILES, 14.0)
                .color(if selected {
                    theme.text_muted
                } else {
                    theme.text_faint
                })
                .group_color(theme.text_muted),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(name)
                        .font(theme.ui(500.0))
                        .color(theme.text_normal)
                        .truncate(),
                )
                .child(
                    text(recent.to_owned())
                        .font(theme.ui_small(400.0))
                        .color(theme.text_faint)
                        .truncate(),
                ),
        );
    if current {
        item = item.child(
            text(t(Msg::CurrentVault))
                .font(theme.ui_small(400.0))
                .color(theme.text_faint)
                .nowrap(),
        );
    }
    item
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
    fn a_desktop_launch_without_a_vault_can_open_one_and_enable_sync() {
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Example.md"), "# Example\n").unwrap();
        let mut state = State::open(Vec::new(), false);
        // The scenario owns only the synthetic vault, not the device's AI settings.
        state.ai.attach(false);
        let mut rt = Runtime::new(state, view, (1200.0, 780.0), Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);
        assert!(rt.find("pane:0:open-vault").is_some());
        assert!(rt.find("file-tree-empty-new-note").is_none());

        rt.update(|state, tx| state.open_sync_panel(tx));
        rt.frame(0.0);
        assert!(rt.find("sync:no-vault").is_some());
        assert!(rt.find("sync:pat-field").is_none());
        let click = |rt: &mut Runtime<State>, key| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        click(&mut rt, "sync:primary");
        click(&mut rt, "vault-switcher:browse");
        assert!(matches!(
            rt.file_dialog(),
            Some((rune::FileDialogKind::Folder, _))
        ));
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.0);
        assert!(rt.state.vault_switcher.open);

        click(&mut rt, "vault-switcher:browse");
        rt.resolve_file_dialog(Some(dir.path().to_owned())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while rt.find("sync:oauth:start").is_none() && Instant::now() < deadline {
            rt.frame(1.0 / 60.0);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(rt.state.active_path(), Some("Example.md"));
        assert!(rt.state.persist);
        assert!(!rt.state.is_sync(), "desktop loads run off the UI thread");
        assert_eq!(rt.state.sync_ui.phase, crate::sync::Phase::SignedOut);
        assert!(rt.find("sync:oauth:start").is_some());
        assert!(!rt.state.vault_switcher.open);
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

    #[test]
    fn footer_button_opens_modal_arrows_step_selection_and_click_switches_vault() {
        let one = scratch_vault(&[("Alpha.md", "# Alpha\n")]);
        let two = scratch_vault(&[("Beta.md", "# Beta\n")]);
        let mut state = State::open_with(vec![one.clone()], true, false);
        state.recent_vaults = vec![one.display().to_string(), two.display().to_string()];
        let mut rt = Runtime::new(state, view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);

        let (x, y) = rt.find("vault-switcher").expect("footer vault button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(rt.state.vault_switcher.open);
        assert!(rt.find("vault-switcher:recent:0").is_some());
        assert!(rt.find("vault-switcher:recent:1").is_some());

        rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.vault_switcher.selected, 1);
        rt.key(rune::KeyEvent {
            key: rune::Key::Up,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.vault_switcher.selected, 0);

        let (rx, ry) = rt
            .find("vault-switcher:recent:1")
            .expect("second recent vault row");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(0.0);
        assert!(!rt.state.vault_switcher.open);
        assert_eq!(rt.state.active_path(), Some("Beta.md"));

        let _ = std::fs::remove_dir_all(&one);
        let _ = std::fs::remove_dir_all(&two);
    }
}
