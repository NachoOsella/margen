//! The left sidebar: view tabs, explorer actions, the vault tree and the vault footer.

use core_vault::Node;
use rune::{Color, Current, El, ScrollSpec, col, el, icon, row, spacer, text};

use crate::State;
use crate::commands::Command;
use crate::i18n::{Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::vault::{attachment_badge, display_name};
use crate::widgets::{icon_button, placeholder_button};

/// The sidebar's commands, listed by the command palette.
pub fn commands() -> Vec<Command> {
    vec![Command::new(
        "app:toggle-left-sidebar",
        "Toggle left sidebar",
        |state, _| state.sidebar_open = !state.sidebar_open,
    )]
}

pub fn view(theme: &Theme, state: &State) -> El {
    let header = row()
        .h(theme::SIDEBAR_HEADER_HEIGHT)
        .w_full()
        .px(6.0)
        .items_center()
        .child(
            placeholder_button(theme, "sidebar-files", t(Msg::Files), &icons::FILES)
                .fill(theme.item_active)
                .hover_fill(theme.border),
        )
        .child(placeholder_button(
            theme,
            "sidebar-search",
            t(Msg::Search),
            &icons::SEARCH,
        ))
        .child(placeholder_button(
            theme,
            "sidebar-bookmarks",
            t(Msg::Bookmarks),
            &icons::BOOKMARK,
        ))
        .child(spacer())
        .child(
            icon_button(
                theme,
                "sidebar-toggle",
                t(Msg::CollapseSidebar),
                &icons::SIDEBAR,
            )
            .on_press_tx(|s: &mut State, tx: &mut rune::Tx| {
                s.sidebar_open = false;
                tx.focus("sidebar-rail-toggle", tx.focus_visible());
            }),
        );

    let toolbar = row()
        .h(theme::SIDEBAR_TOOLBAR_HEIGHT)
        .w_full()
        .px(8.0)
        .gap(2.0)
        .items_center()
        .justify_center()
        .child(
            placeholder_button(
                theme,
                "explorer-new-note",
                t(Msg::NewNote),
                &icons::NEW_NOTE,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(
                theme,
                "explorer-new-folder",
                t(Msg::NewFolder),
                &icons::NEW_FOLDER,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(theme, "explorer-sort", t(Msg::SortFiles), &icons::SORT)
                .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(
                theme,
                "explorer-collapse",
                t(Msg::CollapseAll),
                &icons::COLLAPSE,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        );

    let mut tree = col()
        .key("file-tree")
        .role("tree")
        .label(t(Msg::VaultFiles))
        .focus_group()
        .w_full();
    append_nodes(&mut tree, theme, state, state.tree.children(), 0);

    let footer = row()
        .h(theme::SIDEBAR_FOOTER_HEIGHT)
        .w_full()
        .px(12.0)
        .items_center()
        .gap(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .child(
            el().key("vault-switcher")
                .role("button")
                .label(t(Msg::SwitchVault))
                .disabled(true)
                .size(18.0, 18.0)
                .radius(3.0)
                .center()
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(theme.text_faint)),
        )
        .child(
            text("my vault")
                .font(theme.ui(400.0).tracking(0.4))
                .color(theme.text_muted),
        )
        .child(spacer())
        .child(
            placeholder_button(theme, "help", t(Msg::Help), &icons::HELP)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0),
        )
        .child(
            icon_button(theme, "settings", t(Msg::Settings), &icons::SETTINGS)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0)
                .on_press_tx(|state: &mut State, tx: &mut rune::Tx| state.open_settings(tx)),
        );

    col()
        .key("sidebar")
        .w(theme::SIDEBAR_WIDTH)
        .h_full()
        .fill(theme.bg_secondary)
        .child(header)
        .child(toolbar)
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .px(4.0)
                .scroll(ScrollSpec::default())
                .child(tree),
        )
        .child(footer)
}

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
            .font(theme.ui(400.0))
            .color(if selected {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .grow(1.0)
            .truncate(),
    );
    if let Some(badge) = attachment_badge(&path) {
        content = content.child(
            el().border(1.0, theme.border)
                .radius(2.0)
                .px(3.0)
                .py(1.0)
                .child(
                    text(badge)
                        .font(rune::TextStyle::new(8.0, 500.0))
                        .color(theme.text_faint),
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
        .radius(theme::TREE_ROW_RADIUS)
        .fill(if selected {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .items_center();

    if node.is_dir {
        let toggle = path.clone();
        row = row.expanded(open).on_press(move |s: &mut State| {
            s.toggle_folder(&toggle);
        });
    } else if node.path.is_markdown() {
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
        row = row.current(Current::Page).focus_selected(true);
    }
    for level in 0..depth {
        row = row.child(
            el().absolute(
                theme::TREE_ICON / 2.0 + level as f32 * theme::TREE_INDENT,
                0.0,
            )
            .w(1.0)
            .h_full()
            .fill(theme.border),
        );
    }
    row.child(content.ml(indent))
}
