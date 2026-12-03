//! The left sidebar: view tabs, explorer actions, the vault tree and the vault footer.

use core_vault::{Node, SortOrder, VaultTree};
use rune::{Color, Current, El, Icon, ScrollSpec, Tx, col, el, icon, row, spacer, text};

use crate::State;
use crate::commands::Command;
use crate::i18n::{Msg, t};
use crate::icons;
use crate::search;
use crate::theme::{self, Theme};
use crate::vault::{TreeIndex, attachment_badge, build_tree_index, display_name};
use crate::widgets::{icon_button, icon_toggle, segment_tab, segment_track};

/// The sidebar's commands, listed by the command palette.
pub fn commands() -> Vec<Command> {
    vec![Command::new(
        "app:toggle-left-sidebar",
        t(Msg::ToggleLeftSidebar),
        |state, _| state.toggle_sidebar(),
    )]
}

/// Which view the sidebar header shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Panel {
    #[default]
    Files,
    Search,
    Bookmarks,
}

impl State {
    pub fn set_explorer_sort(&mut self, order: SortOrder) {
        self.explorer_sort = order;
        self.tree.resort(order);
        self.tree_index = build_tree_index(&self.tree);
        self.notice = Some(sort_notice(order).to_owned());
    }

    pub(crate) fn replace_explorer_tree(&mut self, mut tree: VaultTree, mut index: TreeIndex) {
        if self.explorer_sort != SortOrder::default() {
            tree.resort(self.explorer_sort);
            index = build_tree_index(&tree);
        }
        self.tree = tree;
        self.tree_index = index;
    }

    pub fn vault_name(&self) -> &str {
        self.root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Margen")
    }

    fn toggle_explorer_folders(&mut self) {
        let expand = !self.explorer_folders_open();
        self.expanded.clear();
        if expand {
            self.expanded.extend(
                self.tree
                    .children()
                    .iter()
                    .filter(|node| node.is_dir)
                    .map(|node| node.path.as_str().to_owned()),
            );
        }
    }

    fn explorer_folders_open(&self) -> bool {
        self.tree
            .children()
            .iter()
            .any(|node| node.is_dir && self.expanded.contains(node.path.as_str()))
    }
}

fn sort_notice(order: SortOrder) -> &'static str {
    use crate::notes_ops::localized;
    match order {
        SortOrder::NameAsc => localized("Name: A to Z", "Nombre: de A a Z"),
        SortOrder::NameDesc => localized("Name: Z to A", "Nombre: de Z a A"),
        SortOrder::ModifiedDesc => localized(
            "Modified: newest first",
            "Modificación: más recientes primero",
        ),
        SortOrder::ModifiedAsc => localized(
            "Modified: oldest first",
            "Modificación: más antiguas primero",
        ),
    }
}

pub fn view(theme: &Theme, state: &State) -> El {
    let mut panel = col()
        .key("sidebar-panel")
        .role("tabpanel")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .labelled_by(match state.sidebar_panel {
            Panel::Files => "sidebar-files",
            Panel::Search => "sidebar-search",
            Panel::Bookmarks => "sidebar-bookmarks",
        });
    panel = match state.sidebar_panel {
        Panel::Files => panel
            .child(toolbar(theme, state))
            .child(explorer(theme, state)),
        Panel::Search => panel.child(search::view(theme, state)),
        Panel::Bookmarks => panel.child(crate::bookmarks::view(theme, state)),
    };

    col()
        .key("sidebar")
        .w(state.sidebar_visible_width())
        .h_full()
        .fill(theme.bg_secondary)
        .child(header(theme, state))
        .child(panel)
        .child(footer(theme, state))
}

fn header(theme: &Theme, state: &State) -> El {
    row()
        .h(theme::SIDEBAR_HEADER_HEIGHT)
        .w_full()
        .px(6.0)
        .items_center()
        .child(
            segment_track(theme)
                .key("sidebar-views")
                .role("tablist")
                .label("Sidebar views")
                .child(view_tab(
                    theme,
                    state,
                    Panel::Files,
                    "sidebar-files",
                    t(Msg::Files),
                    &icons::FILES,
                ))
                .child(view_tab(
                    theme,
                    state,
                    Panel::Search,
                    "sidebar-search",
                    t(Msg::Search),
                    &icons::SEARCH,
                ))
                .child(view_tab(
                    theme,
                    state,
                    Panel::Bookmarks,
                    "sidebar-bookmarks",
                    t(Msg::Bookmarks),
                    &icons::BOOKMARK,
                )),
        )
        .child(spacer())
        .child(
            icon_button(
                theme,
                "sidebar-toggle",
                t(Msg::CollapseSidebar),
                &icons::SIDEBAR,
            )
            .on_press_tx(|s: &mut State, tx: &mut rune::Tx| {
                s.collapse_sidebar();
                tx.focus("sidebar-rail-toggle", tx.focus_visible());
            }),
        )
}

/// One sidebar view tab. The active one carries the selection and the raised icon.
fn view_tab(
    theme: &Theme,
    state: &State,
    panel: Panel,
    key: &str,
    label: &str,
    glyph: &'static Icon,
) -> El {
    let active = state.sidebar_panel == panel;
    segment_tab(theme, label, glyph, active)
        .key(key)
        .controls("sidebar-panel")
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.sidebar_panel = panel;
            // A pointer press on Search goes straight into the field, as Obsidian's does; the
            // keyboard keeps its focus on the tab so arrows can still switch views.
            if panel == Panel::Search && !tx.focus_visible() {
                tx.focus("search-input", true);
            }
        })
}

fn toolbar(theme: &Theme, state: &State) -> El {
    row()
        .h(theme::SIDEBAR_TOOLBAR_HEIGHT)
        .w_full()
        .px(8.0)
        .gap(2.0)
        .items_center()
        .justify_center()
        .child(
            icon_button(
                theme,
                "explorer-new-note",
                t(Msg::NewNote),
                &icons::NEW_NOTE,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE)
            .help_keys(crate::commands::hotkey(
                state,
                core_config::commands::NEW_NOTE,
            ))
            .on_press_tx(|state: &mut State, tx: &mut rune::Tx| state.new_note(tx)),
        )
        .child(
            icon_button(
                theme,
                "explorer-new-folder",
                t(Msg::NewFolder),
                &icons::NEW_FOLDER,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE)
            .on_press_tx(|state: &mut State, tx: &mut rune::Tx| state.new_folder(tx)),
        )
        .child(
            icon_toggle(
                theme,
                "explorer-sort",
                t(Msg::SortFiles),
                &icons::SORT,
                state.explorer_sort != SortOrder::default(),
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE)
            .on_press(|state: &mut State| {
                let next = match state.explorer_sort {
                    SortOrder::NameAsc => SortOrder::NameDesc,
                    SortOrder::NameDesc => SortOrder::ModifiedDesc,
                    SortOrder::ModifiedDesc => SortOrder::ModifiedAsc,
                    SortOrder::ModifiedAsc => SortOrder::NameAsc,
                };
                state.set_explorer_sort(next);
            }),
        )
        .child(
            icon_button(
                theme,
                "explorer-collapse",
                if state.explorer_folders_open() {
                    t(Msg::CollapseAll)
                } else {
                    crate::notes_ops::localized(
                        "Expand top-level folders",
                        "Expandir carpetas de primer nivel",
                    )
                },
                &icons::COLLAPSE,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE)
            .on_press(|state: &mut State| state.toggle_explorer_folders()),
        )
}

/// The vault tree inside its own scroll viewport.
fn explorer(theme: &Theme, state: &State) -> El {
    let mut tree = col()
        .key("file-tree")
        .role("tree")
        .label(t(Msg::VaultFiles))
        .focus_group()
        .w_full();
    append_nodes(&mut tree, theme, state, state.tree.children(), 0);
    col()
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(4.0)
        .scroll(ScrollSpec::default())
        .child(tree)
}

fn footer(theme: &Theme, state: &State) -> El {
    row()
        .h(theme::SIDEBAR_FOOTER_HEIGHT + 6.0)
        .w_full()
        .pl(4.0)
        .pr(6.0)
        .items_center()
        .gap(4.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .child(
            row()
                .key("vault-switcher")
                .role("button")
                .label(t(Msg::SwitchVault))
                .help(t(Msg::SwitchVault))
                .help_keys(crate::commands::hotkey(state, "vault:switch"))
                .help_above()
                .focusable(true)
                .press_on_return()
                .hover_group_pointer()
                .h(theme::BUTTON_SIZE - 2.0)
                .shrink()
                .min_w(0.0)
                .pl(4.0)
                .pr(8.0)
                .gap(4.0)
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .fill(Color::TRANSPARENT)
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .press_scale(0.98)
                .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_vault_switcher(tx))
                .child(
                    icon(&icons::CHEVRON_DOWN, 12.0)
                        .color(theme.text_faint)
                        .group_color(theme.text_muted),
                )
                .child(
                    text(state.vault_name())
                        .font(theme.ui(500.0))
                        .color(theme.text_muted)
                        .group_color(theme.text_normal)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(spacer())
        .child(
            icon_button(theme, "help", t(Msg::Help), &icons::HELP)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0)
                .help_keys(crate::commands::hotkey(state, "app:help"))
                .help_above()
                .on_press_tx(|state: &mut State, tx: &mut rune::Tx| {
                    state.open_help();
                    tx.focus_when_shown(crate::help::CLOSE_KEY, tx.focus_visible());
                }),
        )
        .child(
            icon_button(theme, "settings", t(Msg::Settings), &icons::SETTINGS)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0)
                .help_keys(crate::commands::hotkey(
                    state,
                    core_config::commands::SETTINGS,
                ))
                .help_above()
                .on_press_tx(|state: &mut State, tx: &mut rune::Tx| state.open_settings(tx)),
        )
}

/// Room before the first chevron, so it never touches the row's rounded edge.
const TREE_PAD: f32 = 4.0;

fn append_nodes(parent: &mut El, theme: &Theme, state: &State, nodes: &[Node], depth: usize) {
    for node in nodes {
        parent.push_child(entry_row(theme, state, node, depth));
        if node.is_dir && state.expanded.contains(node.path.as_str()) {
            append_nodes(parent, theme, state, &node.children, depth + 1);
        }
    }
}

fn entry_row(theme: &Theme, state: &State, node: &Node, depth: usize) -> El {
    let path = node.path.as_str().to_owned();
    let selected = state.active_path() == Some(path.as_str());
    let open = node.is_dir && state.expanded.contains(&path);
    let indent = depth as f32 * theme::TREE_INDENT;

    let mut content = row().h_full().grow(1.0).min_w(0.0).items_center().gap(2.0);
    content = content.child(if node.is_dir {
        icon(
            if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            },
            theme::TREE_ICON,
        )
        .color(theme.text_faint)
    } else {
        el().w(theme::TREE_ICON).h(theme::TREE_ICON)
    });
    content = content.child(
        text(display_name(&path, node.is_dir))
            .font(theme.ui(if selected { 500.0 } else { 400.0 }))
            .color(if selected {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .grow(1.0)
            .truncate()
            .help_when_truncated(path.clone()),
    );
    if let Some(badge) = attachment_badge(&path) {
        content = content.child(
            el().radius(3.0)
                .px(4.0)
                .h(14.0)
                .center()
                .fill(theme.tint)
                .mr(4.0)
                .child(
                    text(badge)
                        .font(theme.ui_at(9.0, 600.0).lh(12.0).tracking(0.3))
                        .color(theme.text_faint)
                        .nowrap(),
                ),
        );
    }

    let mut row = row()
        .key(format!("tree:{path}"))
        .role("treeitem")
        .label(display_name(&path, node.is_dir))
        .focusable(true)
        .level(depth as u32 + 1)
        .w_full()
        .h(theme::TREE_ROW_HEIGHT)
        .pl(TREE_PAD)
        .radius(theme::TREE_ROW_RADIUS)
        .fill(if selected {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            theme.item_active
        } else {
            theme.item_hover
        })
        .items_center();

    // The context menu is the explorer's own command list: create beside this row, open the
    // daily note, rename or trash it.
    let menu_path = path.clone();
    let menu_is_dir = node.is_dir;
    row = row.on_secondary_press(move |s: &mut State, press, tx: &mut rune::Tx| {
        s.open_note_menu(menu_path.clone(), menu_is_dir, press, tx);
    });

    if node.is_dir {
        let toggle = path.clone();
        row = row.expanded(open).on_press(move |s: &mut State| {
            s.toggle_folder(&toggle);
        });
    } else if node.path.is_markdown() || crate::pdf::is_pdf(&path) {
        let target = path.clone();
        row = row.on_press_tx(move |s: &mut State, tx: &mut rune::Tx| {
            let new_tab = tx.mods().cmd || tx.mods().ctrl;
            s.open_path(&target, new_tab, tx);
        });
        let middle = path.clone();
        row = row.on_middle_press(move |s: &mut State, tx: &mut rune::Tx| {
            s.open_path(&middle, true, tx);
        });
    }

    if selected {
        row = row.current(Current::Page).focus_selected(true).child(
            el().absolute(0.0, 5.0)
                .w(2.0)
                .h(theme::TREE_ROW_HEIGHT - 10.0)
                .radius(1.0)
                .fill(theme.accent)
                .a11y_hidden(),
        );
    }
    for level in 0..depth {
        row = row.child(
            el().absolute(
                TREE_PAD + (theme::TREE_ICON - 1.0) / 2.0 + level as f32 * theme::TREE_INDENT,
                0.0,
            )
            .w(1.0)
            .h_full()
            .fill(theme.border.alpha(if theme.dark { 0.8 } else { 0.6 }))
            .a11y_hidden(),
        );
    }
    row.child(content.ml(indent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes_ops::test_support::{TestVault, click};

    #[test]
    fn workspace_feature_explorer_sort_updates_navigation_and_collapse() {
        let vault = TestVault::new(&[
            ("Notes/Note 2.md", ""),
            ("Notes/Note 10.md", ""),
            ("Notes/Nested/One.md", ""),
            ("Notes/Nested/Two.md", ""),
        ]);
        let mut rt = vault.open("Notes/Note 2.md");
        let first = |state: &State| {
            state
                .tree_index
                .node("Notes/Nested")
                .unwrap()
                .first_child
                .clone()
        };
        assert_eq!(first(&rt.state).as_deref(), Some("Notes/Nested/One.md"));
        click(&mut rt, "explorer-sort");
        assert_eq!(rt.state.explorer_sort, SortOrder::NameDesc);
        assert_eq!(first(&rt.state).as_deref(), Some("Notes/Nested/Two.md"));
        let files = &rt.state.tree.children()[0].children;
        assert_eq!(files[1].path.as_str(), "Notes/Note 10.md");
        assert_eq!(files[2].path.as_str(), "Notes/Note 2.md");
        assert_eq!(rt.state.active_path(), Some("Notes/Note 2.md"));

        click(&mut rt, "explorer-collapse");
        assert!(rt.find("tree:Notes/Note 2.md").is_none());
        click(&mut rt, "explorer-collapse");
        assert!(rt.find("tree:Notes/Note 2.md").is_some());
        assert!(rt.find("tree:Notes/Nested/One.md").is_none());
        assert_eq!(
            rt.state.vault_name(),
            vault.path().file_name().unwrap().to_str().unwrap()
        );
    }
}
