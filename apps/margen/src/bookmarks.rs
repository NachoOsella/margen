//! Vault bookmarks in the sidebar.

use core_vault::VaultPath;
use core_workspace::{Bookmark, Bookmarks};
use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};

use crate::State;
use crate::commands::Command;
use crate::icons;
use crate::notes_ops::{BookmarkChange, LibraryJob, localized};
use crate::sidebar::Panel;
use crate::theme::{self, Theme};
use crate::vault::display_name;
use crate::widgets::{Tier, button, icon_button};

pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            "bookmarks:open",
            localized("Open bookmarks", "Abrir marcadores"),
            |state, tx| {
                state.open_sidebar();
                state.sidebar_panel = Panel::Bookmarks;
                tx.focus_when_shown("sidebar-bookmarks", true);
            },
        ),
        Command::new(
            "bookmarks:toggle-note",
            localized(
                "Toggle note bookmark",
                "Añadir o quitar marcador de la nota",
            ),
            toggle_note,
        )
        .when(|state| current_note(state).is_some()),
        Command::new(
            "bookmarks:add-search",
            localized("Pin current search", "Guardar la búsqueda actual"),
            pin_search,
        )
        .when(|state| current_search(state).is_some()),
    ]
}

pub(crate) fn path_bookmark(path: &str, is_dir: bool) -> Option<Bookmark> {
    let path = VaultPath::new(path).ok()?;
    let title = display_name(path.as_str(), is_dir);
    if is_dir {
        Some(Bookmark::Folder { path, title })
    } else if path.is_markdown() {
        Some(Bookmark::Note { path, title })
    } else {
        None
    }
}

pub(crate) fn contains(state: &State, item: &Bookmark) -> bool {
    state
        .bookmarks
        .items()
        .iter()
        .any(|saved| saved.is_same_target(item))
}

fn current_note(state: &State) -> Option<Bookmark> {
    path_bookmark(state.active_path()?, false)
}

fn current_search(state: &State) -> Option<Bookmark> {
    let query = state.search.input().trim();
    (!query.is_empty()).then(|| Bookmark::Search {
        query: query.to_owned(),
        title: query.to_owned(),
    })
}

fn toggle_note(state: &mut State, _: &mut Tx) {
    if let Some(item) = current_note(state) {
        change(state, BookmarkChange::Toggle(item));
    }
}

fn pin_search(state: &mut State, _: &mut Tx) {
    if let Some(item) = current_search(state) {
        change(state, BookmarkChange::Add(item));
    }
}

pub(crate) fn change(state: &mut State, change: BookmarkChange) {
    if !state.request_library(LibraryJob::Bookmark(change)) {
        state.notice = Some(
            localized(
                "Bookmarks are unavailable",
                "Los marcadores no están disponibles",
            )
            .to_owned(),
        );
    }
}

pub(crate) fn apply(state: &mut State, result: Result<Bookmarks, String>) {
    match result {
        Ok(bookmarks) => state.bookmarks = bookmarks,
        Err(error) => {
            state.notice = Some(format!(
                "{}: {error}",
                localized(
                    "Could not update bookmarks",
                    "No se pudieron actualizar los marcadores"
                )
            ))
        }
    }
}

fn open(state: &mut State, item: &Bookmark, tx: &mut Tx) {
    match item {
        Bookmark::Note { path, .. } => state.open_path_and_focus(path.as_str(), false, tx),
        Bookmark::Folder { path, .. } => {
            let path = path.as_str();
            state.sidebar_panel = Panel::Files;
            if state.tree_index.node(path).is_some_and(|node| node.is_dir) {
                state.expand_ancestors(path);
                state.expanded.insert(path.to_owned());
                tx.focus_when_shown(format!("tree:{path}"), true);
            } else {
                state.notice = Some(format!(
                    "{}: {path}",
                    localized("Folder not found", "No se encontró la carpeta")
                ));
                tx.focus_when_shown("sidebar-files", true);
            }
        }
        Bookmark::Search { query, .. } => {
            state.sidebar_panel = Panel::Search;
            state.search.set_query(query);
            tx.focus_when_shown("search-input", true);
        }
    }
}

pub fn view(theme: &Theme, state: &State) -> El {
    crate::vim::list_begin(crate::vim::List::Bookmarks);
    let mut panel = col()
        .key("bookmarks:panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(8.0)
        .gap(6.0);
    if let Some(item) = current_note(state) {
        let pinned = contains(state, &item);
        let label = if pinned {
            localized("Unpin current note", "Quitar marcador")
        } else {
            localized("Pin current note", "Marcar la nota actual")
        };
        panel = panel.child(
            button(theme, "bookmarks:toggle-note", label, Tier::Secondary)
                .w_full()
                .on_press(move |state: &mut State| {
                    let change_request = if pinned {
                        BookmarkChange::Remove(item.clone())
                    } else {
                        BookmarkChange::Add(item.clone())
                    };
                    change(state, change_request);
                }),
        );
    }
    if let Some(item) = current_search(state) {
        let pinned = contains(state, &item);
        let label = if pinned {
            localized("Search already pinned", "Búsqueda guardada")
        } else {
            localized("Pin current search", "Guardar la búsqueda actual")
        };
        panel = panel.child(
            button(theme, "bookmarks:add-search", label, Tier::Secondary)
                .w_full()
                .disabled(pinned)
                .on_press_tx(pin_search),
        );
    }
    if state.bookmarks.is_empty() {
        return panel.child(
            col()
                .w_full()
                .mt(24.0)
                .gap(10.0)
                .items_center()
                .child(icon(&icons::BOOKMARK, 20.0).color(theme.text_faint))
                .child(
                    text(localized(
                        "Pin notes, folders, and searches here.",
                        "Guarda notas, carpetas y búsquedas aquí.",
                    ))
                    .font(theme.ui(400.0))
                    .color(theme.text_faint)
                    .align(rune::Align::Center)
                    .wrap(),
                ),
        );
    }
    let mut list = col().w_full().gap(2.0);
    for item in state.bookmarks.items() {
        let (kind, detail, glyph) = match item {
            Bookmark::Note { path, .. } => ("note", path.as_str(), &icons::BOOK_OPEN),
            Bookmark::Folder { path, .. } => ("folder", path.as_str(), &icons::FILES),
            Bookmark::Search { query, .. } => ("search", query.as_str(), &icons::SEARCH),
        };
        let key = format!("bookmarks:{kind}:{detail}");
        let remove_key = format!("bookmarks:remove:{kind}:{detail}");
        let target = item.clone();
        let remove = item.clone();
        list = list.child(
            row()
                .w_full()
                .items_center()
                .gap(2.0)
                .hover_group_pointer()
                .radius(theme::CONTROL_RADIUS)
                .hover_fill(theme.item_hover)
                .child(
                    row()
                        .key(crate::vim::list_row(
                            crate::vim::List::Bookmarks,
                            key.as_str(),
                        ))
                        .role("button")
                        .label(item.title())
                        .focusable(true)
                        .press_on_return()
                        .grow(1.0)
                        .min_w(0.0)
                        .items_center()
                        .gap(10.0)
                        .px(8.0)
                        .py(5.0)
                        .radius(theme::CONTROL_RADIUS)
                        .on_press_tx(move |state, tx| open(state, &target, tx))
                        .child(
                            el().size(26.0, 26.0)
                                .radius(theme::CONTROL_RADIUS)
                                .center()
                                .fill(theme.tint)
                                .child(icon(glyph, 14.0).color(theme.text_muted)),
                        )
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(
                                    text(item.title())
                                        .font(theme.ui(500.0))
                                        .color(theme.text_normal)
                                        .truncate()
                                        .help_when_truncated(item.title()),
                                )
                                .child(
                                    text(detail)
                                        .font(theme.ui_small(400.0))
                                        .color(theme.text_faint)
                                        .truncate()
                                        .help_when_truncated(detail),
                                ),
                        ),
                )
                .child(
                    icon_button(
                        theme,
                        &remove_key,
                        localized("Remove bookmark", "Quitar marcador"),
                        &icons::CLOSE,
                    )
                    .size(24.0, 24.0)
                    .mr(4.0)
                    // Hidden until the row is hovered, and shown while Tab is on it.
                    .group_opacity(0.0, 1.0)
                    .group_focus_within(remove_key.clone())
                    .on_press_tx(move |state: &mut State, tx| {
                        change(state, BookmarkChange::Remove(remove.clone()));
                        tx.focus_when_shown("sidebar-bookmarks", true);
                    }),
                ),
        );
    }
    panel.child(
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(list),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes_ops::test_support::{TestVault, await_bookmarks, click, command, settle};
    use core_workspace::Change;

    #[test]
    fn workspace_feature_bookmarks_follow_a_rename_and_reopen() {
        let vault = TestVault::new(&[("Notes/Note.md", "rareword")]);
        let mut rt = vault.open("Notes/Note.md");
        command(&mut rt, "bookmarks:open");
        click(&mut rt, "bookmarks:toggle-note");
        settle(&mut rt);
        assert!(rt.find("bookmarks:note:Notes/Note.md").is_some());

        let path = VaultPath::new("Notes").unwrap();
        click(&mut rt, "sidebar-files");
        rt.update(|state, tx| {
            state.open_note_menu(
                path.as_str().to_owned(),
                true,
                rune::PointerPress { x: 120.0, y: 190.0 },
                tx,
            )
        });
        rt.frame(0.0);
        click(&mut rt, "notes-menu:bookmark");
        rt.update(|state, _| state.search.set_query("rareword"));
        command(&mut rt, "bookmarks:open");
        click(&mut rt, "bookmarks:add-search");
        settle(&mut rt);
        assert_eq!(rt.state.bookmarks.len(), 3);

        let destination = VaultPath::new("Archive").unwrap();
        std::fs::rename(
            vault.path().join(path.as_str()),
            vault.path().join(destination.as_str()),
        )
        .unwrap();
        rt.update(|state, tx| {
            state.notes_external(
                vec![Change::Renamed {
                    from: path.clone(),
                    to: destination.clone(),
                }],
                tx,
            )
        });
        rt.frame(0.0);
        assert!(rt.find("bookmarks:note:Archive/Note.md").is_some());
        drop(rt);

        let mut reopened = vault.open("Archive/Note.md");
        await_bookmarks(&mut reopened, 3);
        click(&mut reopened, "sidebar-bookmarks");
        click(&mut reopened, "bookmarks:folder:Archive");
        assert_eq!(reopened.state.sidebar_panel, Panel::Files);
        assert!(reopened.find("tree:Archive/Note.md").is_some());

        click(&mut reopened, "sidebar-bookmarks");
        click(&mut reopened, "bookmarks:search:rareword");
        reopened.frame(0.0);
        assert_eq!(reopened.state.sidebar_panel, Panel::Search);
        assert_eq!(reopened.state.search.input(), "rareword");
        assert!(reopened.find("search-file:Archive/Note.md").is_some());

        click(&mut reopened, "sidebar-bookmarks");
        click(&mut reopened, "bookmarks:remove:note:Archive/Note.md");
        settle(&mut reopened);
        assert!(reopened.find("bookmarks:note:Archive/Note.md").is_none());
    }
}
