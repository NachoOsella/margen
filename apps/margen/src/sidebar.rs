//! The left sidebar: view tabs, explorer actions, the vault tree and the vault footer.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use core_vault::{Node, SortOrder, VaultTree};
use rune::{
    Color, Current, El, Family, GrowthSpec, Icon, ScrollSpec, TextStyle, Tx, col, el, icon, row,
    spacer, text,
};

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
        Panel::Files if state.vault_root().as_os_str().is_empty() => panel,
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
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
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
///
/// Only the rows around the viewport are built: a vault with thousands of notes is a flat list
/// of keys, not thousands of elements the runtime has to lay out on every commit.
fn explorer(theme: &Theme, state: &State) -> El {
    let (rows, version) = visible_rows(state);
    if rows.is_empty() && !state.loading && state.error.is_none() {
        return empty_explorer(theme);
    }
    let rows = Rc::new(rows);
    let count = rows.len();
    let key_rows = rows.clone();
    let build_rows = rows;
    let style = Rc::new(RowStyle::from_theme(theme));
    let tree = col()
        .key("file-tree")
        .role("tree")
        .label(t(Msg::VaultFiles))
        .focus_group()
        // Vim's explorer motions see a row's keys before the tree's own arrows and typeahead.
        .on_key(crate::vim::nav_key)
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            theme.tree_row_height(),
            move |_: &State, index| Cow::Owned(format!("tree:{}", key_rows[index].path)),
            move |state: &State, index| entry_row(&style, state, &build_rows[index]),
        )
        .virtual_rows_version(version);
    col()
        .key(TREE_SCROLL)
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(4.0)
        .scroll(ScrollSpec::default())
        .child(tree)
}

/// The explorer's scroll viewport, the scope that reveals an unmounted row.
pub(crate) const TREE_SCROLL: &str = "file-tree-scroll";

/// An open vault with nothing in it: a calm line and the one action that fills it.
fn empty_explorer(theme: &Theme) -> El {
    col()
        .key("file-tree-empty")
        .grow(1.0)
        .w_full()
        .px(16.0)
        .pt(24.0)
        .gap(10.0)
        .items_center()
        .child(
            text(t(Msg::NoNotesYet))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .align(rune::Align::Center)
                .wrap(),
        )
        .child(
            crate::widgets::button(
                theme,
                "file-tree-empty-new-note",
                t(Msg::CreateNewNote),
                crate::widgets::Tier::Secondary,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.new_note(tx)),
        )
}

/// One visible row of the tree: a file or folder with its nesting depth.
struct ExplorerRow {
    path: String,
    is_dir: bool,
    is_markdown: bool,
    depth: usize,
}

/// The rows the open folders make visible, and a hash of their keys so a reorder or a renamed
/// row rekeys the virtual list. Collapsing one folder and opening another keeps the same count,
/// so the count alone would leave the old keys in place.
fn visible_rows(state: &State) -> (Vec<ExplorerRow>, u64) {
    let mut rows = Vec::new();
    let mut hasher = DefaultHasher::new();
    collect_rows(&mut rows, &mut hasher, state.tree.children(), state, 0);
    (rows, hasher.finish())
}

/// The explorer's visible rows as `(path, is_dir)`, top to bottom, for keyboard navigation that
/// moves by rows rather than through the focus group (Vim's `j`, `G`, `<C-d>`).
pub(crate) fn visible_entries(state: &State) -> Vec<(String, bool)> {
    visible_rows(state)
        .0
        .into_iter()
        .map(|row| (row.path, row.is_dir))
        .collect()
}

/// Opens every folder of the vault, as Vim's `zR` does in the explorer.
pub(crate) fn expand_all_folders(state: &mut State) {
    fn walk(nodes: &[Node], expanded: &mut std::collections::HashSet<String>) {
        for node in nodes {
            if node.is_dir {
                expanded.insert(node.path.as_str().to_owned());
                walk(&node.children, expanded);
            }
        }
    }
    let mut expanded = std::mem::take(&mut state.expanded);
    walk(state.tree.children(), &mut expanded);
    state.expanded = expanded;
}

fn collect_rows(
    rows: &mut Vec<ExplorerRow>,
    hasher: &mut DefaultHasher,
    nodes: &[Node],
    state: &State,
    depth: usize,
) {
    for node in nodes {
        let path = node.path.as_str();
        path.hash(hasher);
        node.is_dir.hash(hasher);
        depth.hash(hasher);
        rows.push(ExplorerRow {
            path: path.to_owned(),
            is_dir: node.is_dir,
            is_markdown: node.path.is_markdown(),
            depth,
        });
        if node.is_dir && state.expanded.contains(path) {
            collect_rows(rows, hasher, &node.children, state, depth + 1);
        }
    }
}

/// The theme values a tree row paints with, copied out so a virtual row's build closure can own
/// them instead of borrowing the whole theme.
struct RowStyle {
    ui_family: Family,
    ui_size: f32,
    text_muted: Color,
    text_faint: Color,
    nav_active_ink: Color,
    nav_hover_ink: Color,
    badge_ink: Color,
    badge_bg: Color,
    item_active: Color,
    item_hover: Color,
    border: Color,
    /// The keyboard cursor's tint, so the row Vim or the arrows are on is never in doubt.
    focus: Color,
    dark: bool,
    /// One row's height, from the interface text size.
    row_height: f32,
}

impl RowStyle {
    fn from_theme(theme: &Theme) -> Self {
        Self {
            ui_family: theme.ui_family,
            ui_size: theme.ui_size,
            text_muted: theme.text_muted,
            text_faint: theme.text_faint,
            nav_active_ink: theme.nav_active_ink,
            nav_hover_ink: theme.nav_hover_ink,
            badge_ink: theme.badge_ink,
            badge_bg: theme.badge_bg,
            item_active: theme.item_active,
            item_hover: theme.item_hover,
            border: theme.border,
            focus: theme.accent,
            dark: theme.dark,
            row_height: theme.tree_row_height(),
        }
    }

    fn ui(&self, weight: f32) -> TextStyle {
        self.ui_at(self.ui_size, weight)
            .lh(self.ui_size * theme::UI_LINE / theme::UI_SIZE)
    }

    fn ui_at(&self, size: f32, weight: f32) -> TextStyle {
        TextStyle::new(size, weight).family(self.ui_family)
    }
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

fn entry_row(style: &RowStyle, state: &State, node: &ExplorerRow) -> El {
    let path = node.path.as_str().to_owned();
    let selected = state.active_path() == Some(path.as_str());
    let open = node.is_dir && state.expanded.contains(&path);
    let indent = node.depth as f32 * theme::TREE_INDENT;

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
        .color(style.text_faint)
    } else {
        el().w(theme::TREE_ICON).h(theme::TREE_ICON)
    });
    content = content.child(
        text(display_name(&path, node.is_dir))
            .font(style.ui(if selected { 500.0 } else { 400.0 }))
            .color(if selected {
                style.nav_active_ink
            } else {
                style.text_muted
            })
            .group_color(if selected {
                style.nav_active_ink
            } else {
                style.nav_hover_ink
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
                .fill(style.badge_bg)
                .mr(4.0)
                .child(
                    text(badge)
                        .font(style.ui_at(9.0, 600.0).lh(12.0).tracking(0.3))
                        .color(style.badge_ink)
                        .nowrap(),
                ),
        );
    }

    let mut row = row()
        .key(format!("tree:{path}"))
        .role("treeitem")
        .label(display_name(&path, node.is_dir))
        .focusable(true)
        .hover_group_pointer()
        .level(node.depth as u32 + 1)
        .w_full()
        .h(style.row_height)
        .pl(TREE_PAD)
        .radius(theme::TREE_ROW_RADIUS)
        .fill(if selected {
            style.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if selected {
            style.item_active
        } else {
            style.item_hover
        })
        // The keyboard's row reads at a glance, apart from the open note's pill: an accent
        // tint and edge instead of the thin ring.
        .border(1.0, Color::TRANSPARENT)
        .focus_fill(style.focus.alpha(0.16))
        .focus_border(style.focus.alpha(0.85))
        .no_focus_ring()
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
    } else if node.is_markdown || crate::pdf::is_pdf(&path) {
        let target = path.clone();
        row = row.on_press_tx(move |s: &mut State, tx: &mut rune::Tx| {
            let new_tab = tx.mods().cmd || tx.mods().ctrl;
            s.open_path_and_focus(&target, new_tab, tx);
        });
        let middle = path.clone();
        row = row.on_middle_press(move |s: &mut State, tx: &mut rune::Tx| {
            s.open_path(&middle, true, tx);
        });
    }

    if selected {
        // The open note's row is marked by its pill and weight, as in Obsidian: no accent bar.
        row = row.current(Current::Page).focus_selected(true);
    }
    for level in 0..node.depth {
        row = row.child(
            el().absolute(
                TREE_PAD + (theme::TREE_ICON - 1.0) / 2.0 + level as f32 * theme::TREE_INDENT,
                0.0,
            )
            .w(1.0)
            .h_full()
            .fill(style.border.alpha(if style.dark { 0.8 } else { 0.6 }))
            .a11y_hidden(),
        );
    }
    row.child(content.ml(indent))
}

/// One AI action of the explorer's context menu, for `notes_ops`' menu to draw as a row.
pub type AiMenuCallback = Box<dyn Fn(&mut State, &mut rune::Tx)>;

pub struct AiMenuAction {
    pub key: &'static str,
    pub label: &'static str,
    pub glyph: &'static rune::Icon,
    pub run: AiMenuCallback,
}

/// The AI rows of the explorer's context menu on `path`, empty while the assistant is off.
/// A note gets Ask AI, its flashcards and a quiz; a folder gets flashcards from its notes.
/// Each action closes the menu first.
pub fn ai_menu_actions(state: &State, path: &str, is_dir: bool) -> Vec<AiMenuAction> {
    use crate::ai::strings::Label;
    if !state.settings.config.ai.enabled {
        return Vec::new();
    }
    if is_dir {
        let folder = path.to_owned();
        return vec![AiMenuAction {
            key: "notes-menu:ai-folder-flashcards",
            label: Label::ContextMenuFolderFlashcards.text(),
            glyph: &icons::SPARKLE,
            run: Box::new(move |state: &mut State, tx: &mut rune::Tx| {
                state.notes.menu = None;
                state.ai_open_folder_cards_for(folder.as_str(), tx);
            }),
        }];
    }
    let Ok(note) = core_vault::VaultPath::new(path) else {
        return Vec::new();
    };
    if !path.to_ascii_lowercase().ends_with(".md") {
        return Vec::new();
    }
    let action =
        |key: &'static str, label: Label, glyph: &'static rune::Icon, verb: &'static str| {
            let note = note.clone();
            AiMenuAction {
                key,
                label: label.text(),
                glyph,
                run: Box::new(move |state: &mut State, tx: &mut rune::Tx| {
                    state.notes.menu = None;
                    state.ai_open_with_note_action(&note, verb, tx);
                }),
            }
        };
    vec![
        action(
            "notes-menu:ai-ask",
            Label::ContextMenuAskAi,
            &icons::SPARKLE,
            "ask",
        ),
        action(
            "notes-menu:ai-flashcards",
            Label::ContextMenuFlashcards,
            &icons::CARDS,
            "flashcards",
        ),
        action(
            "notes-menu:ai-quiz",
            Label::ContextMenuQuiz,
            &icons::WAND,
            "/quiz",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes_ops::test_support::{TestVault, click};

    #[test]
    fn a_large_folder_only_mounts_the_rows_around_the_viewport() {
        let files: Vec<(String, String)> = (0..400)
            .map(|index| (format!("Folder/Note {index:03}.md"), String::new()))
            .collect();
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        let vault = TestVault::new(&files);
        let mut rt = vault.open("Folder/Note 000.md");

        assert!(
            rt.find("tree:Folder/Note 000.md").is_some(),
            "the row at the viewport stays mounted"
        );
        assert!(
            rt.find("tree:Folder/Note 399.md").is_none(),
            "a row hundreds below the viewport is built only when scrolled to"
        );

        // Arrow keys still walk the flat list: the mounted window realizes the next rows as
        // focus moves through them.
        click(&mut rt, "tree:Folder/Note 000.md");
        for _ in 0..10 {
            rt.key(rune::KeyEvent {
                key: rune::Key::Down,
                mods: rune::Mods::default(),
            });
            rt.frame(0.0);
        }
        assert_eq!(rt.presented_focus_key(), Some("tree:Folder/Note 010.md"));
    }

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
