//! The left sidebar: view tabs, explorer actions, the vault tree and the vault footer.

use rune::{Color, Current, El, ScrollSpec, col, el, icon, row, spacer, text};

use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::icon_button;

/// Collapsed by default, as in the reference.
pub const DEFAULT_COLLAPSED: &[&str] = &[
    "assets",
    "daily",
    "journal",
    "personal",
    "references",
    "system",
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Folder,
    File,
    Pdf,
}

struct Entry {
    key: &'static str,
    name: &'static str,
    kind: Kind,
    children: &'static [Entry],
}

const UX: &[Entry] = &[
    Entry {
        key: "ux-accessibility",
        name: "Accessibility is a floor not a ceiling",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "ux-affordances",
        name: "Affordances tell users what is possible",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "ux-heuristics",
        name: "Heuristics are guardrails not rules",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "ux-hierarchy",
        name: "Hierarchy is a promise about what matters",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "ux-research",
        name: "Research replaces guessing with witnesses",
        kind: Kind::File,
        children: &[],
    },
];

const NOTES: &[Entry] = &[Entry {
    key: "notes-ux",
    name: "UX",
    kind: Kind::Folder,
    children: UX,
}];

const INDEX: &[Entry] = &[
    Entry {
        key: "index-active-projects",
        name: "active-projects",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-by-area",
        name: "by-area",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-config",
        name: "config",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-orphans",
        name: "orphans",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-skill",
        name: "SKILL",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-stalled",
        name: "stalled",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "index-this-week",
        name: "this-week",
        kind: Kind::File,
        children: &[],
    },
];

const PITCHES: &[Entry] = &[
    Entry {
        key: "pitches-local-llms",
        name: "Local LLMs make note-taking private again",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "pitches-open-source",
        name: "Open source design tools grew up in 2026",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "pitches-self-hosting",
        name: "Self-hosting is a design problem",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "pitches-productivity",
        name: "The productivity workflow after infinite context",
        kind: Kind::File,
        children: &[],
    },
    Entry {
        key: "pitches-designers",
        name: "Why designers should ship their own tools",
        kind: Kind::File,
        children: &[],
    },
];

const TREE: &[Entry] = &[
    Entry {
        key: "assets",
        name: "Assets",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "daily",
        name: "Daily",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "index",
        name: "index",
        kind: Kind::Folder,
        children: INDEX,
    },
    Entry {
        key: "journal",
        name: "Journal",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "notes",
        name: "Notes",
        kind: Kind::Folder,
        children: NOTES,
    },
    Entry {
        key: "personal",
        name: "Personal & Identity",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "pitches",
        name: "Pitches",
        kind: Kind::Folder,
        children: PITCHES,
    },
    Entry {
        key: "references",
        name: "References",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "system",
        name: "System & Maintenance",
        kind: Kind::Folder,
        children: &[],
    },
    Entry {
        key: "junk-skeuomorphism",
        name: "JUNK_skeuomorphism-2018",
        kind: Kind::Pdf,
        children: &[],
    },
    Entry {
        key: "ref-color-theory",
        name: "REF_color-theory-fundamentals",
        kind: Kind::Pdf,
        children: &[],
    },
    Entry {
        key: "ref-ja-principles",
        name: "REF_ja-principles",
        kind: Kind::Pdf,
        children: &[],
    },
    Entry {
        key: "welcome",
        name: "Welcome",
        kind: Kind::File,
        children: &[],
    },
];

const ACTIVE_FILE: &str = "index-active-projects";

pub fn view(theme: &Theme, collapsed: &std::collections::HashSet<&'static str>) -> El {
    let header = row()
        .h(40.0)
        .w_full()
        .px(6.0)
        .items_center()
        .child(
            icon_button(theme, "sidebar-files", "Files", &icons::FILES)
                .fill(theme.item_active)
                .hover_fill(theme.border),
        )
        .child(icon_button(
            theme,
            "sidebar-search",
            "Search",
            &icons::SEARCH,
        ))
        .child(icon_button(
            theme,
            "sidebar-bookmarks",
            "Bookmarks",
            &icons::BOOKMARK,
        ))
        .child(spacer())
        .child(
            icon_button(theme, "sidebar-toggle", "Collapse sidebar", &icons::SIDEBAR)
                .on_press(|s: &mut crate::State| s.sidebar_open = false),
        );

    let toolbar = row()
        .h(30.0)
        .w_full()
        .px(8.0)
        .gap(2.0)
        .items_center()
        .justify_center()
        .child(
            icon_button(theme, "explorer-new-note", "New note", &icons::NEW_NOTE).size(26.0, 26.0),
        )
        .child(
            icon_button(
                theme,
                "explorer-new-folder",
                "New folder",
                &icons::NEW_FOLDER,
            )
            .size(26.0, 26.0),
        )
        .child(icon_button(theme, "explorer-sort", "Sort files", &icons::SORT).size(26.0, 26.0))
        .child(
            icon_button(theme, "explorer-collapse", "Collapse all", &icons::COLLAPSE)
                .size(26.0, 26.0),
        );

    let mut tree = col()
        .key("file-tree")
        .role("tree")
        .label("Vault files")
        .w_full();
    for entry in TREE {
        tree.push_child(entry_row(theme, collapsed, entry, 0));
        if entry.kind == Kind::Folder && !collapsed.contains(entry.key) {
            tree.extend_children(children(theme, collapsed, entry.children, 1));
        }
    }

    let footer = row()
        .h(40.0)
        .w_full()
        .px(12.0)
        .items_center()
        .gap(6.0)
        .child(
            el().key("vault-switcher")
                .role("button")
                .label("Switch vault")
                .focusable(true)
                .size(18.0, 18.0)
                .radius(3.0)
                .center()
                .hover_fill(theme.item_hover)
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(theme.text_faint)),
        )
        .child(
            text("my vault")
                .font(theme::ui(400.0).tracking(0.4))
                .color(theme.text_muted),
        )
        .child(spacer())
        .child(icon_button(theme, "help", "Help", &icons::HELP).size(24.0, 24.0))
        .child(icon_button(theme, "settings", "Settings", &icons::SETTINGS).size(24.0, 24.0));

    col()
        .key("sidebar")
        .w(260.0)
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
                .pt(2.0)
                .scroll(ScrollSpec::default())
                .child(tree),
        )
        .child(footer)
}

fn children(
    theme: &Theme,
    collapsed: &std::collections::HashSet<&'static str>,
    entries: &'static [Entry],
    depth: usize,
) -> Vec<El> {
    let mut rows = Vec::new();
    for entry in entries {
        rows.push(entry_row(theme, collapsed, entry, depth));
        if entry.kind == Kind::Folder && !collapsed.contains(entry.key) {
            rows.extend(children(theme, collapsed, entry.children, depth + 1));
        }
    }
    rows
}

fn entry_row(
    theme: &Theme,
    collapsed: &std::collections::HashSet<&'static str>,
    entry: &'static Entry,
    depth: usize,
) -> El {
    let folder = entry.kind == Kind::Folder;
    let open = folder && !collapsed.contains(entry.key);
    let active = entry.key == ACTIVE_FILE;
    let indent = depth as f32 * 16.0;

    let mut content = row().h_full().grow(1.0).min_w(0.0).items_center().gap(2.0);
    content = content.child(match entry.kind {
        Kind::Folder => icon(
            if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            },
            12.0,
        )
        .color(theme.text_faint),
        _ => el().w(12.0).h(12.0),
    });
    content = content.child(
        text(entry.name)
            .font(theme::ui(400.0))
            .color(if active {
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
        .h(22.0)
        .radius(4.0)
        .fill(if active {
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
    if active {
        row = row.current(Current::Page);
    }
    for level in 0..depth {
        row = row.child(
            el().absolute(6.0 + level as f32 * 16.0, 0.0)
                .w(1.0)
                .h_full()
                .fill(theme.border),
        );
    }
    row.child(content.ml(indent))
}
