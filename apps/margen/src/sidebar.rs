//! The left sidebar: view tabs, explorer actions, the vault tree and the vault footer.

use std::collections::HashSet;

use rune::{Color, Current, El, ScrollSpec, col, el, icon, row, spacer, text};

use crate::icons;
use crate::theme::{self, Theme};
use crate::tree::{Kind, Node};
use crate::widgets::{icon_button, placeholder_button};

pub fn view(
    theme: &Theme,
    roots: &'static [Node],
    active: &'static str,
    collapsed: &HashSet<&'static str>,
) -> El {
    let header = row()
        .h(theme::SIDEBAR_HEADER_HEIGHT)
        .w_full()
        .px(6.0)
        .items_center()
        .child(
            placeholder_button(theme, "sidebar-files", "Files", &icons::FILES)
                .fill(theme.item_active)
                .hover_fill(theme.border),
        )
        .child(placeholder_button(
            theme,
            "sidebar-search",
            "Search",
            &icons::SEARCH,
        ))
        .child(placeholder_button(
            theme,
            "sidebar-bookmarks",
            "Bookmarks",
            &icons::BOOKMARK,
        ))
        .child(spacer())
        .child(
            icon_button(theme, "sidebar-toggle", "Collapse sidebar", &icons::SIDEBAR).on_press_tx(
                |s: &mut crate::State, tx: &mut rune::Tx| {
                    s.sidebar_open = false;
                    tx.focus("sidebar-rail-toggle", tx.focus_visible());
                },
            ),
        );

    let toolbar = row()
        .h(theme::SIDEBAR_TOOLBAR_HEIGHT)
        .w_full()
        .px(8.0)
        .gap(2.0)
        .items_center()
        .justify_center()
        .child(
            placeholder_button(theme, "explorer-new-note", "New note", &icons::NEW_NOTE)
                .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(
                theme,
                "explorer-new-folder",
                "New folder",
                &icons::NEW_FOLDER,
            )
            .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(theme, "explorer-sort", "Sort files", &icons::SORT)
                .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        )
        .child(
            placeholder_button(theme, "explorer-collapse", "Collapse all", &icons::COLLAPSE)
                .size(theme::TOOLBAR_BUTTON_SIZE, theme::TOOLBAR_BUTTON_SIZE),
        );

    let mut tree = col()
        .key("file-tree")
        .role("tree")
        .label("Vault files")
        .focus_group()
        .w_full();
    for entry in roots {
        tree.push_child(entry_row(theme, collapsed, active, entry, 0));
        if entry.kind == Kind::Folder && !collapsed.contains(entry.key) {
            tree.extend_children(children(theme, collapsed, active, entry.children, 1));
        }
    }

    let footer = row()
        .h(theme::SIDEBAR_FOOTER_HEIGHT)
        .w_full()
        .px(12.0)
        .items_center()
        .gap(6.0)
        .child(
            el().key("vault-switcher")
                .role("button")
                .label("Switch vault")
                .disabled(true)
                .size(18.0, 18.0)
                .radius(3.0)
                .center()
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(theme.text_faint)),
        )
        .child(
            text("my vault")
                .font(theme::ui(400.0).tracking(0.4))
                .color(theme.text_muted),
        )
        .child(spacer())
        .child(
            placeholder_button(theme, "help", "Help", &icons::HELP)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0),
        )
        .child(
            placeholder_button(theme, "settings", "Settings", &icons::SETTINGS)
                .size(theme::BUTTON_SIZE - 4.0, theme::BUTTON_SIZE - 4.0),
        );

    col()
        .key("sidebar")
        .w(theme::SIDEBAR_WIDTH)
        .h_full()
        .fill(theme.bg_secondary)
        .border_sides([0.0, 1.0, 0.0, 0.0], theme.border)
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

fn children(
    theme: &Theme,
    collapsed: &HashSet<&'static str>,
    active: &'static str,
    entries: &'static [Node],
    depth: usize,
) -> Vec<El> {
    let mut rows = Vec::new();
    for entry in entries {
        rows.push(entry_row(theme, collapsed, active, entry, depth));
        if entry.kind == Kind::Folder && !collapsed.contains(entry.key) {
            rows.extend(children(
                theme,
                collapsed,
                active,
                entry.children,
                depth + 1,
            ));
        }
    }
    rows
}

fn entry_row(
    theme: &Theme,
    collapsed: &HashSet<&'static str>,
    active: &'static str,
    entry: &'static Node,
    depth: usize,
) -> El {
    let folder = entry.kind == Kind::Folder;
    let open = folder && !collapsed.contains(entry.key);
    let selected = entry.key == active;
    let indent = depth as f32 * theme::TREE_INDENT;

    let mut content = row().h_full().grow(1.0).min_w(0.0).items_center().gap(2.0);
    content = content.child(match entry.kind {
        Kind::Folder => icon(
            if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            },
            theme::TREE_ICON,
        )
        .color(theme.text_faint),
        _ => el().w(theme::TREE_ICON).h(theme::TREE_ICON),
    });
    content = content.child(
        text(entry.name)
            .font(theme::ui(400.0))
            .color(if selected {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .grow(1.0)
            .truncate(),
    );
    if entry.kind == Kind::Pdf {
        content = content.child(
            el().border(1.0, theme.border)
                .radius(2.0)
                .px(3.0)
                .py(1.0)
                .child(
                    text("PDF")
                        .font(rune::TextStyle::new(8.0, 500.0))
                        .color(theme.text_faint),
                ),
        );
    }

    let mut row = row()
        .key(entry.key)
        .role("treeitem")
        .label(entry.name)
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
    if folder {
        row = row.expanded(open).on_press(move |s: &mut crate::State| {
            if !s.collapsed.remove(entry.key) {
                s.collapsed.insert(entry.key);
            }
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
