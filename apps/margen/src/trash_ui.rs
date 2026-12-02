//! Browse and restore items from the vault trash.

use core_vault::VaultPath;
use core_workspace::TrashItem;
use rune::{El, ScrollSpec, Tx, col, icon, row, text};

use crate::commands::Command;
use crate::icons;
use crate::notes_ops::{LibraryJob, library_dialog, localized};
use crate::theme::{self, Theme};
use crate::widgets::{Tier, button};
use crate::{State, pane_viewport};

#[derive(Default)]
pub struct Dialog {
    items: Option<Vec<TrashItem>>,
    restoring: bool,
    status: Option<String>,
}

fn label() -> &'static str {
    localized("Restore from trash", "Restaurar de la papelera")
}

pub fn commands() -> Vec<Command> {
    vec![Command::new("trash:open", label(), open).when(|state| !state.root.as_os_str().is_empty())]
}

fn open(state: &mut State, tx: &mut Tx) {
    let submitted = state.request_library(LibraryJob::ListTrash);
    state.trash_dialog = Some(Dialog {
        status: (!submitted).then(|| {
            localized("Trash is unavailable", "La papelera no está disponible").to_owned()
        }),
        ..Dialog::default()
    });
    tx.focus_when_shown("trash:modal:close", true);
}

fn close(state: &mut State, tx: &mut Tx) {
    state.trash_dialog = None;
    tx.focus_when_shown(pane_viewport(state.active_pane), true);
}

fn restore(state: &mut State, item: TrashItem, tx: &mut Tx) {
    if state
        .trash_dialog
        .as_ref()
        .is_none_or(|dialog| dialog.restoring)
    {
        return;
    }
    let submitted = state.request_library(LibraryJob::RestoreTrash { item });
    if let Some(dialog) = &mut state.trash_dialog {
        dialog.restoring = submitted;
        dialog.status = (!submitted).then(|| {
            localized("Trash is unavailable", "La papelera no está disponible").to_owned()
        });
    }
    tx.focus_when_shown("trash:modal:close", true);
}

pub(crate) fn listed(state: &mut State, result: Result<Vec<TrashItem>, String>) {
    if let Some(dialog) = &mut state.trash_dialog {
        match result {
            Ok(items) => dialog.items = Some(items),
            Err(error) => {
                dialog.status = Some(format!(
                    "{}: {error}",
                    localized("Could not list trash", "No se pudo listar la papelera")
                ))
            }
        }
    }
}

pub(crate) fn restored(state: &mut State, item: &TrashItem, result: Result<VaultPath, String>) {
    let notice = match result {
        Ok(path) => {
            let prefix = localized("Restored", "Restaurado");
            let suffix = if &path == item.original() {
                ""
            } else {
                localized(
                    " (renamed to avoid overwriting)",
                    " (se cambió el nombre para evitar sobrescribir)",
                )
            };
            if let Some(items) = state
                .trash_dialog
                .as_mut()
                .and_then(|dialog| dialog.items.as_mut())
            {
                items.retain(|entry| entry != item);
            }
            format!("{prefix}: {path}{suffix}")
        }
        Err(error) => format!(
            "{}: {error}",
            localized(
                "Could not restore the item",
                "No se pudo restaurar el elemento"
            )
        ),
    };
    if let Some(dialog) = &mut state.trash_dialog {
        dialog.restoring = false;
        dialog.status = Some(notice.clone());
    }
    state.notice = Some(notice);
}

pub fn view(theme: &Theme, state: &State) -> Option<El> {
    let dialog = state.trash_dialog.as_ref()?;
    let mut body = col().w_full().gap(6.0);
    let status = if dialog.restoring {
        Some(localized("Restoring…", "Restaurando…"))
    } else if let Some(status) = &dialog.status {
        Some(status.as_str())
    } else if dialog.items.is_none() {
        Some(localized("Loading trash…", "Cargando papelera…"))
    } else {
        None
    };
    if let Some(status) = status {
        body = body.child(
            text(status)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .wrap(),
        );
    }
    if let Some(items) = &dialog.items {
        if items.is_empty() {
            body = body.child(
                text(localized("Trash is empty.", "La papelera está vacía."))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted),
            );
        } else {
            let mut list = col().w_full().gap(4.0);
            for (index, item) in items.iter().enumerate() {
                let glyph = if item.is_dir() {
                    &icons::FILES
                } else {
                    &icons::BOOK_OPEN
                };
                let target = item.clone();
                let label = localized("Restore", "Restaurar");
                list = list.child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(icon(glyph, theme::ICON_SIZE).color(theme.text_muted))
                        .child(
                            text(item.original().as_str())
                                .font(theme.ui(400.0))
                                .color(theme.text_normal)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(
                            button(
                                theme,
                                &format!("trash:restore:{index}"),
                                label,
                                Tier::Secondary,
                            )
                            .label(format!("{label}: {}", item.original()))
                            .disabled(dialog.restoring)
                            .on_press_tx(move |state, tx| restore(state, target.clone(), tx)),
                        ),
                );
            }
            body = body.child(
                col()
                    .w_full()
                    .max_h(252.0)
                    .scroll(ScrollSpec::default())
                    .child(list),
            );
        }
    }
    Some(library_dialog(theme, "trash:modal", label(), close, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes_ops::test_support::{TestVault, click, command, press, settle};
    use crate::vault::block_on;
    use core_vault::LocalFs;
    use core_workspace::Workspace;
    use rune::Key;

    #[test]
    fn workspace_feature_trash_restore_keeps_both_versions_and_updates_explorer() {
        let vault = TestVault::new(&[("Note.md", "old version")]);
        let path = VaultPath::new("Note.md").unwrap();
        let mut workspace =
            block_on(Workspace::load(LocalFs::open(vault.path()).unwrap())).unwrap();
        block_on(workspace.delete(&path)).unwrap();
        std::fs::write(vault.path().join(path.as_str()), "live version").unwrap();

        let mut rt = vault.open("Note.md");
        command(&mut rt, "trash:open");
        settle(&mut rt);
        assert!(rt.find("trash:modal").is_some());
        click(&mut rt, "trash:restore:0");
        settle(&mut rt);

        assert_eq!(
            std::fs::read_to_string(vault.path().join(path.as_str())).unwrap(),
            "live version"
        );
        let restored = VaultPath::new("Note 1.md").unwrap();
        assert_eq!(
            rt.state.index.note(&restored).unwrap().source(),
            "old version"
        );
        assert!(rt.find("tree:Note 1.md").is_some());
        assert!(rt.find("trash:restore:0").is_none());
        let notice = rt.state.notice.as_deref().unwrap();
        assert!(notice.contains("Note 1.md") && notice.contains("avoid overwriting"));

        press(&mut rt, Key::Escape);
        assert!(rt.find("trash:modal").is_none());
    }
}
