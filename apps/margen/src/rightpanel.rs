//! The right sidebar: backlinks, outgoing links, tags and the note outline.
//!
//! Obsidian's right sidebar mirrors the left one: an icon tab header over a scrolling list. Every
//! view reads the loaded [`core_index::Index`] and the active pane's note, never the disk, and the
//! models it derives are cached until the index revision or the note changes. Long lists render a
//! page at a time with a "Show more" row.

use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use core_index::{Backlink, Index, LinkOccurrence, TagCount, canonical_tag};
use core_vault::VaultPath;
use rune::{
    Color, El, Icon, Key, KeyEvent, Mods, ScrollSpec, TextHighlight, Tx, col, el, icon, rich, row,
    spacer, text,
};

use crate::commands;
use crate::i18n::{self, Lang, Msg, fill, t};
use crate::splitter;
use crate::study::{self, Mode, Scope, store::NoteCardPreview};
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::widgets::{self, Tier, segment_tab, segment_track};
use crate::{LineTarget, State, pane_key};

/// Rows a list shows before its "Show more" row.
const PAGE: usize = 200;

/// The command every entry point shares: the tab strip button, the header button, the palette
/// and the hotkey.
pub const TOGGLE: &str = core_config::commands::TOGGLE_RIGHT_SIDEBAR;
const FLASHCARDS_COMMAND: &str = "study:flashcards-panel";

fn flashcards_command_name() -> &'static str {
    match i18n::active() {
        Lang::En => "Study: Open flashcards panel",
        Lang::Es => "Estudio: Abrir panel de tarjetas",
    }
}

pub fn localize_flashcards_command(state: &mut State) {
    if let Some(command) = state
        .commands
        .iter_mut()
        .find(|command| command.id == FLASHCARDS_COMMAND)
    {
        i18n::set(state.settings.config.general.language);
        command.name = flashcards_command_name();
    }
}

/// The right sidebar's commands.
pub fn commands() -> Vec<commands::Command> {
    vec![
        commands::Command::new(
            TOGGLE,
            t(Msg::ToggleRightSidebar),
            State::toggle_right_sidebar,
        ),
        commands::Command::new(
            FLASHCARDS_COMMAND,
            flashcards_command_name(),
            |state, tx| {
                state.show_right_view(View::Flashcards);
                tx.focus_when_shown(View::Flashcards.key(), tx.focus_visible());
            },
        ),
    ]
}

/// The right sidebar's views, in header order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Backlinks,
    Outgoing,
    Tags,
    Outline,
    Flashcards,
    Ai,
}

impl View {
    const ALL: [View; 6] = [
        Self::Backlinks,
        Self::Outgoing,
        Self::Tags,
        Self::Outline,
        Self::Flashcards,
        Self::Ai,
    ];

    pub(crate) fn key(self) -> String {
        format!("right-tab-{}", self.slug())
    }

    fn slug(self) -> &'static str {
        match self {
            View::Backlinks => "backlinks",
            View::Outgoing => "outgoing",
            View::Tags => "tags",
            View::Outline => "outline",
            View::Flashcards => "flashcards",
            View::Ai => "ai",
        }
    }

    fn label(self) -> &'static str {
        t(match self {
            View::Backlinks => Msg::RightBacklinks,
            View::Outgoing => Msg::RightOutgoing,
            View::Tags => Msg::RightTags,
            View::Outline => Msg::RightOutline,
            View::Flashcards => {
                return match i18n::active() {
                    Lang::En => "Flashcards",
                    Lang::Es => "Tarjetas",
                };
            }
            View::Ai => return crate::ai::strings::Label::Tab.text(),
        })
    }

    fn glyph(self) -> &'static Icon {
        match self {
            View::Backlinks => &crate::icons::BACKLINKS,
            View::Outgoing => &crate::icons::OUTGOING,
            View::Tags => &crate::icons::TAGS,
            View::Outline => &crate::icons::OUTLINE,
            View::Flashcards => &crate::icons::FLASHCARDS,
            View::Ai => &crate::icons::SPARKLE,
        }
    }
}

/// The panel's open state, the reader's expansions and the cached view models.
#[derive(Default)]
pub struct RightSidebar {
    /// The width the reader dragged it to; zero until then, which means the default.
    pub width: f32,
    /// Whether the panel is shown. Closed by default, as Obsidian opens a new vault.
    pub open: bool,
    /// The view the header shows.
    pub view: View,
    /// Backlink groups the reader expanded, by source path. Groups start collapsed.
    opened_groups: HashSet<String>,
    /// Unlinked mention groups the reader expanded, by source path.
    opened_unlinked: HashSet<String>,
    /// Whether the "Unlinked mentions" section is open. It starts closed, so the vault is
    /// scanned only when the reader asks.
    unlinked_open: bool,
    /// Tag branches the reader folded, by canonical tag. Branches start expanded.
    folded_tags: HashSet<String>,
    /// The canonical tag the reader selected last.
    selected_tag: Option<String>,
    cache: RefCell<Cache>,
    /// The last unlinked-mention answer and what it was asked about.
    unlinked: Option<(MentionKey, Backlinks)>,
    /// The scan in flight: its request number and what it asks about.
    pub(crate) unlinked_asked: Option<(u64, MentionKey)>,
    /// The newest scan request. A worker stops once this moves past its own.
    unlinked_latest: Arc<AtomicU64>,
}

/// What an unlinked-mention answer depends on: the installed index, its edits and the note.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct MentionKey {
    index: (u64, u64),
    path: String,
}

impl RightSidebar {
    /// Clears per-vault expansions and cached queries while keeping panel geometry and openness.
    pub(crate) fn reset_for_vault(&mut self) {
        self.cancel_mentions();
        self.opened_groups.clear();
        self.opened_unlinked.clear();
        self.folded_tags.clear();
        self.selected_tag = None;
        self.unlinked = None;
        *self.cache.get_mut() = Cache::default();
    }

    pub(crate) fn toggle_group(&mut self, source: &str) {
        if !self.opened_groups.remove(source) {
            self.opened_groups.insert(source.to_owned());
        }
    }

    fn toggle_unlinked_group(&mut self, source: &str) {
        if !self.opened_unlinked.remove(source) {
            self.opened_unlinked.insert(source.to_owned());
        }
    }

    pub(crate) fn toggle_branch(&mut self, tag: &str) {
        if !self.folded_tags.remove(tag) {
            self.folded_tags.insert(tag.to_owned());
        }
    }

    /// Opens the unlinked section and its first group, for the headless scene.
    pub(crate) fn expand_all_for_scene(&mut self) {
        self.unlinked_open = true;
    }

    fn select_tag(&mut self, tag: &str) {
        self.selected_tag = Some(tag.to_owned());
    }

    /// Takes a scan's answer. One for an older request is dropped.
    pub(crate) fn apply_mentions(&mut self, generation: u64, hits: Vec<Backlink>) -> bool {
        match self.unlinked_asked.take() {
            Some((asked, key)) if asked == generation => {
                self.unlinked = Some((key, Backlinks::group(hits)));
                true
            }
            other => {
                self.unlinked_asked = other;
                false
            }
        }
    }

    /// Stops the scan in flight, if any: its worker sees a newer request and gives up.
    fn cancel_mentions(&mut self) {
        if self.unlinked_asked.take().is_some() {
            self.unlinked_latest.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The unlinked mentions for `key`, once a scan of exactly that index and note has landed.
    fn mentions_for(&self, key: Option<&MentionKey>) -> Option<&Backlinks> {
        match (&self.unlinked, key) {
            (Some((found, model)), Some(key)) if found == key => Some(model),
            _ => None,
        }
    }

    /// Source paths of the shown unlinked mentions, for tests.
    #[cfg(test)]
    pub(crate) fn unlinked_hits(&self) -> Vec<String> {
        self.unlinked
            .iter()
            .flat_map(|(_, model)| &model.groups)
            .map(|group| group.source.clone())
            .collect()
    }

    fn show_more(&mut self, page: Page) {
        self.cache.borrow_mut().shown.more(page);
    }

    /// The view models for the active note, rebuilt only when the index revision, the installed
    /// index, the note path or the note's text changed.
    fn model<'a>(&'a self, state: &State, note: Option<&LoadedNote>) -> Ref<'a, Cache> {
        {
            let mut cache = self.cache.borrow_mut();
            cache.refresh(state, note, self.view);
        }
        self.cache.borrow()
    }
}

impl State {
    /// Open or close the right sidebar, as the tab strip toggle and the keyboard command do.
    pub fn toggle_right_sidebar(&mut self, tx: &mut Tx) {
        self.set_right_open(!self.right.open, tx);
    }

    /// Show or hide the right sidebar and move focus with it, mirroring the left sidebar.
    pub fn set_right_open(&mut self, open: bool, tx: &mut Tx) {
        if self.right.open == open {
            return;
        }
        self.right.open = open;
        self.panels_changed();
        let ring = tx.focus_visible();
        if open {
            tx.focus_when_shown(self.right.view.key(), ring);
        } else {
            tx.focus("sidebar-right-toggle", ring);
        }
    }

    /// The width the panel draws at, bounded by the current window.
    pub fn right_visible_width(&self) -> f32 {
        let width = if self.right.width > 0.0 {
            self.right.width
        } else {
            theme::RIGHT_SIDEBAR_WIDTH
        };
        width.clamp(theme::SIDEBAR_MIN_WIDTH, self.sidebar_max_width())
    }

    fn set_right_width(&mut self, width: f32) {
        self.right.width = width;
        self.panels_changed();
    }

    /// Show the right sidebar on `view` without taking focus, as the status bar item does.
    pub fn show_right_view(&mut self, view: View) {
        self.right.view = view;
        if !self.right.open {
            self.right.open = true;
            self.panels_changed();
        }
    }
}

/// The draggable rule between the workspace and the panel. Its value runs negative so a drag to
/// the left, which widens the panel, moves the value the way the splitter expects.
pub fn divider(theme: &Theme, state: &State) -> El {
    splitter::vertical(
        theme,
        state,
        splitter::Splitter {
            key: "right-sidebar-divider".to_owned(),
            label: t(Msg::ResizeRightSidebar).to_owned(),
            value: -state.right_visible_width(),
            min: -state.sidebar_max_width(),
            floor: -state.sidebar_max_width(),
            max: -theme::SIDEBAR_MIN_WIDTH,
            default: -theme::RIGHT_SIDEBAR_WIDTH,
            step: theme::RESIZE_STEP,
        },
        |state: &mut State, value| state.set_right_width(-value),
    )
}

pub fn view(theme: &Theme, state: &State) -> El {
    let note = state.active_note();
    let model = state.right.model(state, note);
    crate::vim::list_begin(crate::vim::List::Right);
    col()
        .key("right-sidebar")
        .w(state.right_visible_width())
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_secondary)
        .child(header(theme, state))
        .child(body(theme, state, note, &model))
}

/// The right "sidebar toggle" at the end of the last pane's tab strip, the mirror of the left one.
pub fn strip_toggle(theme: &Theme, state: &State) -> El {
    let label = t(if state.right.open {
        Msg::CollapseRightSidebar
    } else {
        Msg::OpenRightSidebar
    });
    tool_button(
        theme,
        "sidebar-right-toggle",
        label,
        &crate::icons::SIDEBAR_RIGHT,
        theme::BUTTON_SIZE,
    )
    .shortcut_hint(commands::hotkey(state, TOGGLE).join("+"))
    .help_keys(commands::hotkey(state, TOGGLE))
    .press_on_return()
    .on_press_tx(|state: &mut State, tx: &mut Tx| state.toggle_right_sidebar(tx))
}

fn tool_button(theme: &Theme, key: &str, label: &str, glyph: &'static Icon, size: f32) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .size(size, size)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .hover_group_pointer()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.94)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .child(
            icon(glyph, theme::ICON_SIZE)
                .color(theme.text_faint)
                .group_color(theme.text_normal),
        )
}

fn header(theme: &Theme, state: &State) -> El {
    let mut tabs = segment_track(theme)
        .key("right-tablist")
        .role("tablist")
        .label(t(Msg::RightViews));
    for view in View::ALL {
        tabs = tabs.child(tab(theme, state, view));
    }
    row()
        .key("right-header")
        .h(theme::SIDEBAR_HEADER_HEIGHT)
        .w_full()
        .px(6.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(tabs)
        .child(spacer())
        .child(
            tool_button(
                theme,
                "right-toggle",
                t(Msg::CollapseRightSidebar),
                &crate::icons::COLLAPSE_RIGHT,
                theme::BUTTON_SIZE,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.set_right_open(false, tx)),
        )
}

fn tab(theme: &Theme, state: &State, view: View) -> El {
    let active = state.right.view == view;
    // Six tabs and the collapse button fit the panel's narrowest width.
    let mut tab = segment_tab(theme, view.label(), view.glyph(), active);
    // A small accent dot on the assistant's tab while it works, so a long answer or a folder
    // of flashcards is visible from any other view.
    if view == View::Ai && state.ai.ui.is_busy() {
        tab = tab.child(
            el().key("right-tab-ai:busy")
                .absolute(theme::BUTTON_SIZE - 4.0 - 8.0, 3.0)
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(theme.accent)
                .border(1.0, theme.bg_secondary)
                .a11y_hidden(),
        );
    }
    tab.w(theme::BUTTON_SIZE - 4.0)
        .key(view.key())
        .controls("right-panel-body")
        .on_press(move |state: &mut State| {
            state.right.view = view;
            if view == View::Ai {
                state.ai_on_shown();
            }
        })
}

fn body(theme: &Theme, state: &State, note: Option<&LoadedNote>, cache: &Cache) -> El {
    if state.right.view == View::Ai {
        // The assistant scrolls its own middle so the composer stays pinned at the bottom.
        return col()
            .key("right-panel-body")
            .role("tabpanel")
            .labelled_by(state.right.view.key())
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .px(8.0)
            .pt(4.0)
            .pb(10.0)
            .child(crate::ai::view::panel(theme, state));
    }
    col()
        .key("right-panel-body")
        .role("tabpanel")
        .labelled_by(state.right.view.key())
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(8.0)
        .pt(4.0)
        .pb(12.0)
        .scroll(ScrollSpec::default())
        .child(match state.right.view {
            View::Backlinks => backlinks_view(theme, state, cache),
            View::Outgoing => outgoing_view(theme, state, note),
            View::Tags => tags_view(theme, state, cache),
            View::Outline => outline_view(theme, cache),
            View::Flashcards => flashcards_view(theme, note, cache),
            View::Ai => el(),
        })
}

fn section_header(theme: &Theme, key: &str, title: &str, count: Option<usize>) -> El {
    let mut row = row()
        .key(key)
        .role("heading")
        .label(match count {
            Some(count) => format!("{title}, {count}"),
            None => title.to_owned(),
        })
        .w_full()
        .h(28.0)
        .px(4.0)
        .gap(6.0)
        .items_center()
        .child(
            text(title)
                .font(theme.section_header())
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(spacer());
    if let Some(count) = count {
        row = row.child(widgets::count_pill(theme, count));
    }
    row
}

/// The "Unlinked mentions" header: a toggle that scans the vault when it opens.
fn unlinked_header(theme: &Theme, open: bool, count: Option<usize>) -> El {
    let title = t(Msg::UnlinkedMentions);
    let mut row = row()
        .key(crate::vim::list_row(
            crate::vim::List::Right,
            "right-unlinked-header",
        ))
        .role("button")
        .label(title)
        .expanded(open)
        .focusable(true)
        .w_full()
        .h(28.0)
        .mt(8.0)
        .px(4.0)
        .gap(6.0)
        .items_center()
        .radius(theme::TREE_ROW_RADIUS)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .hover_fill(theme.item_hover)
        .child(
            icon(
                if open {
                    &crate::icons::CHEVRON_DOWN
                } else {
                    &crate::icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(theme.text_faint),
        )
        .child(
            text(title)
                .font(theme.section_header())
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(spacer());
    if let Some(count) = count {
        row = row.child(widgets::count_pill(theme, count));
    }
    row.press_on_return()
        .on_press(|state: &mut State| state.right.unlinked_open = !state.right.unlinked_open)
}

fn empty(theme: &Theme, key: &str, message: &str) -> El {
    text(message)
        .key(key)
        .font(theme.ui(400.0))
        .color(theme.text_faint)
        .w_full()
        .px(4.0)
        .py(8.0)
        .wrap()
}

fn show_more(theme: &Theme, page: Page) -> El {
    el().key(crate::vim::list_row(
        crate::vim::List::Right,
        format!("right-show-more-{}", page.slug()),
    ))
    .role("button")
    .label(t(Msg::ShowMore))
    .focusable(true)
    .w_full()
    .h(26.0)
    .px(4.0)
    .radius(theme::TREE_ROW_RADIUS)
    .hover_fill(theme.item_hover)
    .items_center()
    .child(
        text(t(Msg::ShowMore))
            .font(theme.ui(400.0))
            .color(theme.text_muted),
    )
    .press_on_return()
    .on_press(move |state: &mut State| state.right.show_more(page))
}

/// Which of the two mention sections a group or snippet belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mentions {
    Linked,
    Unlinked,
}

impl Mentions {
    fn page(self) -> Page {
        match self {
            Mentions::Linked => Page::Backlinks,
            Mentions::Unlinked => Page::Unlinked,
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Mentions::Linked => "right-backlink",
            Mentions::Unlinked => "right-unlinked",
        }
    }

    fn opened(self, state: &State) -> &HashSet<String> {
        match self {
            Mentions::Linked => &state.right.opened_groups,
            Mentions::Unlinked => &state.right.opened_unlinked,
        }
    }

    fn toggle(self, state: &mut State, source: &str) {
        match self {
            Mentions::Linked => state.right.toggle_group(source),
            Mentions::Unlinked => state.right.toggle_unlinked_group(source),
        }
    }
}

fn backlinks_view(theme: &Theme, state: &State, cache: &Cache) -> El {
    let total = cache.backlinks.as_ref().map_or(0, |model| model.total);
    let mut list = col().key("right-backlinks").w_full().child(section_header(
        theme,
        "right-backlinks-header",
        t(Msg::LinkedMentions),
        Some(total),
    ));
    match cache.backlinks.as_ref() {
        Some(model) if total > 0 => {
            list = list.child(mention_tree(theme, state, cache, model, Mentions::Linked));
        }
        _ => {
            list = list.child(empty(theme, "right-backlinks-empty", t(Msg::NoBacklinks)));
        }
    }
    let open = state.right.unlinked_open;
    let unlinked = state
        .right
        .mentions_for(mention_key(state, state.active_note()).as_ref());
    list = list.child(unlinked_header(
        theme,
        open,
        unlinked.filter(|_| open).map(|model| model.total),
    ));
    if open && let Some(model) = unlinked {
        list = list.child(if model.total == 0 {
            empty(theme, "right-unlinked-empty", t(Msg::NoUnlinkedMentions))
        } else {
            mention_tree(theme, state, cache, model, Mentions::Unlinked)
        });
    }
    list
}

fn mention_tree(
    theme: &Theme,
    state: &State,
    cache: &Cache,
    model: &Backlinks,
    kind: Mentions,
) -> El {
    let shown = cache.shown.get(kind.page());
    let opened = kind.opened(state);
    let wanted: usize = model
        .groups
        .iter()
        .map(|group| {
            1 + if opened.contains(&group.source) {
                group.mentions.len()
            } else {
                0
            }
        })
        .sum();
    let mut tree = col()
        .key(format!("{}-list", kind.tag()))
        .role("tree")
        .label(t(match kind {
            Mentions::Linked => Msg::RightBacklinks,
            Mentions::Unlinked => Msg::UnlinkedMentions,
        }))
        .focus_group()
        .w_full();
    let mut nav = Nav::default();
    let mut rendered = 0;
    'groups: for group in &model.groups {
        if rendered >= shown {
            break;
        }
        let open = opened.contains(&group.source);
        let group_key = group_key(kind, &group.source);
        let first = group
            .mentions
            .first()
            .map(|mention| snippet_key(kind, &group.source, mention.line, 0));
        tree = tree.child(group_row(theme, group, open, kind));
        nav.item(
            group_key.clone(),
            None,
            first,
            Some(NavAction::Group(kind, group.source.clone())),
            open,
        );
        rendered += 1;
        if !open {
            continue;
        }
        for (ordinal, mention) in group.mentions.iter().enumerate() {
            if rendered >= shown {
                break 'groups;
            }
            tree = tree.child(snippet(theme, mention, ordinal, kind));
            nav.item(
                snippet_key(kind, &group.source, mention.line, ordinal),
                Some(group_key.clone()),
                None,
                None,
                false,
            );
            rendered += 1;
        }
    }
    tree = tree
        .on_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| nav.key(state, event, tx));
    let mut wrapper = col()
        .key(format!("{}-section", kind.tag()))
        .w_full()
        .child(tree);
    if rendered < wanted {
        wrapper = wrapper.child(show_more(theme, kind.page()));
    }
    wrapper
}

fn group_key(kind: Mentions, source: &str) -> String {
    format!("{}-group:{source}", kind.tag())
}

fn snippet_key(kind: Mentions, source: &str, line: usize, ordinal: usize) -> String {
    format!("{}:{source}:{line}:{ordinal}", kind.tag())
}

fn group_row(theme: &Theme, group: &Group, open: bool, kind: Mentions) -> El {
    let title = vault::note_title(&group.source);
    let count = group.mentions.len();
    let toggle = group.source.clone();
    row()
        .key(crate::vim::list_row(
            crate::vim::List::Right,
            group_key(kind, &group.source),
        ))
        .role("treeitem")
        .label(format!("{title}, {}", mention_summary(count)))
        .level(1)
        .expanded(open)
        .focusable(true)
        .w_full()
        .h(28.0)
        .gap(6.0)
        .px(4.0)
        .radius(theme::TREE_ROW_RADIUS)
        .hover_fill(theme.item_hover)
        .hover_group_pointer()
        .items_center()
        .child(
            icon(
                if open {
                    &crate::icons::CHEVRON_DOWN
                } else {
                    &crate::icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(theme.text_faint)
            .group_color(theme.text_normal),
        )
        .child(
            text(title.clone())
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .grow(1.0)
                .truncate()
                .help_when_truncated(title),
        )
        .child(widgets::count_pill(theme, count))
        .press_on_return()
        .on_press(move |state: &mut State| kind.toggle(state, &toggle))
}

fn mention_summary(count: usize) -> String {
    fill(
        if count == 1 {
            Msg::MentionOne
        } else {
            Msg::MentionMany
        },
        &count.to_string(),
    )
}

fn snippet(theme: &Theme, backlink: &Backlink, ordinal: usize, kind: Mentions) -> El {
    let source = backlink.source.as_str().to_owned();
    let line = backlink.line;
    let needle = backlink
        .context
        .get(backlink.highlight.clone())
        .unwrap_or_default()
        .to_owned();
    let display = context_display(&backlink.context, backlink.highlight.clone());
    let mut context = rich(display.text, Vec::new())
        .font(theme.ui(400.0))
        .color(theme.text_normal)
        .w_full()
        .wrap();
    if let Some(range) = display.highlight {
        context = context.text_highlight(TextHighlight::new(range, theme.search_match));
    }
    let item_label = format!(
        "{}, {}",
        vault::note_title(&source),
        fill(Msg::LineNumber, &line.to_string())
    );
    if kind == Mentions::Unlinked {
        let link_source = source.clone();
        let link_needle = needle.clone();
        return row()
            .w_full()
            .px(10.0)
            .py(8.0)
            .mb(4.0)
            .gap(8.0)
            .items_start()
            .radius(6.0)
            .fill(theme.snippet_bg)
            .border(1.0, theme.border.alpha(0.6))
            .hover_fill(theme.item_hover)
            .hover_border(theme.modal_border)
            .child(
                row()
                    .key(crate::vim::list_row(
                        crate::vim::List::Right,
                        snippet_key(kind, &source, line, ordinal),
                    ))
                    .role("treeitem")
                    .label(item_label)
                    .level(2)
                    .focusable(true)
                    .grow(1.0)
                    .min_w(0.0)
                    .hover_group_pointer()
                    .child(context)
                    .press_on_return()
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        state.open_search_match(
                            &source,
                            Some(crate::LineTarget {
                                line,
                                needle: needle.clone(),
                            }),
                            tx,
                        );
                    }),
            )
            .child(
                el().key(format!(
                    "right-unlinked-link:{link_source}:{line}:{ordinal}"
                ))
                .role("button")
                .label(t(Msg::LinkMention))
                .focusable(true)
                .press_on_return()
                .h(22.0)
                .px(6.0)
                .center()
                .radius(theme::CONTROL_RADIUS)
                .fill(Color::TRANSPARENT)
                .hover_group_pointer()
                .hover_fill(theme.item_active)
                .press_scale(0.97)
                .focus_border(theme.text_faint)
                .on_press(move |state: &mut State| {
                    state.link_unlinked_mention(link_source.clone(), line, link_needle.clone());
                })
                .child(
                    text(t(Msg::LinkMention))
                        .font(theme.ui_small(500.0))
                        .color(theme.accent)
                        .nowrap(),
                ),
            );
    }
    row()
        .key(crate::vim::list_row(
            crate::vim::List::Right,
            snippet_key(kind, &source, line, ordinal),
        ))
        .role("treeitem")
        .label(item_label)
        .level(2)
        .focusable(true)
        .w_full()
        .px(10.0)
        .py(8.0)
        .mb(4.0)
        .radius(6.0)
        .fill(theme.snippet_bg)
        .border(1.0, theme.border.alpha(0.6))
        .hover_fill(theme.item_hover)
        .hover_border(theme.modal_border)
        .child(context)
        .press_on_return()
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.open_search_match(
                &source,
                Some(crate::LineTarget {
                    line,
                    needle: needle.clone(),
                }),
                tx,
            );
        })
}

struct Group {
    source: String,
    mentions: Vec<Backlink>,
}

#[derive(Default)]
struct Backlinks {
    total: usize,
    groups: Vec<Group>,
}

impl Backlinks {
    fn build(index: &Index, path: &str) -> Self {
        let Ok(path) = VaultPath::new(path) else {
            return Self::default();
        };
        Self::group(index.backlinks(&path))
    }

    fn group(entries: Vec<Backlink>) -> Self {
        let total = entries.len();
        let mut groups: Vec<Group> = Vec::new();
        let mut by_source: HashMap<String, usize> = HashMap::new();
        for entry in entries {
            let source = entry.source.as_str().to_owned();
            match by_source.get(&source) {
                Some(&at) => groups[at].mentions.push(entry),
                None => {
                    by_source.insert(source.clone(), groups.len());
                    groups.push(Group {
                        source,
                        mentions: vec![entry],
                    });
                }
            }
        }
        Self { total, groups }
    }
}

/// A context line as the reading view would show it, with the match mapped through the rewrite.
struct Display {
    text: String,
    highlight: Option<Range<usize>>,
}

/// One substitution in the raw line: its bytes and where its display text landed.
struct Edit {
    raw: Range<usize>,
    out_start: usize,
    out_len: usize,
}

impl Edit {
    fn raw_len(&self) -> usize {
        self.raw.end - self.raw.start
    }
}

/// Turn a backlink's raw source line into display text.
///
/// This is line-level cleanup, not a Markdown parse: wikilinks and links become their display
/// text, table pipes, heading hashes, list and task markers and inline emphasis markers go away,
/// and the highlight range is carried through the same substitutions.
fn context_display(raw: &str, highlight: Range<usize>) -> Display {
    let mut text = String::with_capacity(raw.len());
    let mut edits: Vec<Edit> = Vec::new();
    let mut at = 0;
    while at < raw.len() {
        let rest = &raw[at..];
        if let Some((consumed, replacement)) = construct(rest, at == 0) {
            let out_start = text.len();
            text.push_str(&replacement);
            edits.push(Edit {
                raw: at..at + consumed,
                out_start,
                out_len: replacement.len(),
            });
            at += consumed;
        } else {
            let Some(character) = rest.chars().next() else {
                break;
            };
            text.push(character);
            at += character.len_utf8();
        }
    }
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    let highlight = highlight_range(&edits, highlight, &text);
    Display { text, highlight }
}

/// The display substitution at the start of `rest`, with the bytes it consumes.
fn construct(rest: &str, line_start: bool) -> Option<(usize, String)> {
    if let Some(inner) = rest.strip_prefix("![[") {
        return wikilink(inner, "![[".len());
    }
    if let Some(inner) = rest.strip_prefix("[[") {
        return wikilink(inner, "[[".len());
    }
    if rest.starts_with('|') {
        let mut consumed = 1;
        while rest[consumed..].starts_with(' ') {
            consumed += 1;
        }
        return Some((consumed, String::new()));
    }
    if let Some(rest) = rest.strip_prefix('[')
        && let Some((label, target)) = rest.split_once("](")
        && let Some(end) = target.find(')')
    {
        return Some((label.len() + end + 4, label.to_owned()));
    }
    if line_start {
        for marker in ["- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] "] {
            if rest.starts_with(marker) {
                return Some((marker.len(), String::new()));
            }
        }
        for marker in ["- ", "* ", "+ ", "> "] {
            if rest.starts_with(marker) {
                return Some((marker.len(), String::new()));
            }
        }
        let hashes = rest.bytes().take_while(|byte| *byte == b'#').count();
        if (1..=6).contains(&hashes) && rest[hashes..].starts_with(' ') {
            return Some((hashes + 1, String::new()));
        }
    }
    for marker in ["**", "__", "~~"] {
        if rest.starts_with(marker) {
            return Some((marker.len(), String::new()));
        }
    }
    let run = rest
        .bytes()
        .take_while(|byte| matches!(byte, b'*' | b'~' | b'`'))
        .count();
    if run > 0 {
        return Some((run, String::new()));
    }
    None
}

fn wikilink(inner: &str, prefix: usize) -> Option<(usize, String)> {
    let close = inner.find("]]")?;
    let inside = &inner[..close];
    let display = match inside.split_once('|') {
        Some((_, alias)) if !alias.trim().is_empty() => alias.trim(),
        _ => match inside.split_once('#') {
            Some((target, heading)) if target.trim().is_empty() => heading.trim(),
            Some((target, _)) => target.trim(),
            None => inside.trim(),
        },
    };
    Some((prefix + close + 2, display.to_owned()))
}

fn highlight_range(edits: &[Edit], highlight: Range<usize>, text: &str) -> Option<Range<usize>> {
    if highlight.start >= highlight.end {
        return None;
    }
    if let Some(edit) = edits
        .iter()
        .find(|edit| edit.raw.start == highlight.start && edit.raw.end == highlight.end)
    {
        return (edit.out_len > 0).then_some(edit.out_start..edit.out_start + edit.out_len);
    }
    let start = map_offset(edits, highlight.start, false).min(text.len());
    let end = map_offset(edits, highlight.end, true).min(text.len());
    (start < end).then_some(start..end)
}

fn map_offset(edits: &[Edit], offset: usize, at_end: bool) -> usize {
    let mut shift: isize = 0;
    for edit in edits {
        if edit.raw.end <= offset {
            shift += edit.out_len as isize - edit.raw_len() as isize;
        } else if edit.raw.start < offset {
            let start = edit.out_start;
            return if at_end { start + edit.out_len } else { start };
        } else {
            break;
        }
    }
    (offset as isize + shift).max(0) as usize
}

fn outgoing_view(theme: &Theme, state: &State, note: Option<&LoadedNote>) -> El {
    let list = col().key("right-outgoing").w_full();
    let Some(note) = note else {
        return list.child(empty(theme, "right-outgoing-empty", t(Msg::NoNoteOpen)));
    };
    let Ok(path) = VaultPath::new(&note.path) else {
        return list.child(empty(theme, "right-outgoing-empty", t(Msg::NoOutgoing)));
    };
    let Some(record) = state.index.note(&path) else {
        return list.child(empty(theme, "right-outgoing-empty", t(Msg::NoOutgoing)));
    };
    let mut seen: HashSet<(&str, Option<&str>)> = HashSet::new();
    let mut rows: Vec<&LinkOccurrence> = Vec::new();
    for link in &record.links {
        if seen.insert((link.target.as_str(), link.heading.as_deref())) {
            rows.push(link);
        }
    }
    if rows.is_empty() {
        return list.child(empty(theme, "right-outgoing-empty", t(Msg::NoOutgoing)));
    }
    let mut rendering = col()
        .key("right-outgoing-list")
        .role("list")
        .label(t(Msg::RightOutgoing))
        .focus_group()
        .w_full();
    for (ordinal, link) in rows.iter().enumerate() {
        rendering = rendering.child(outgoing_row(theme, state, &path, link, ordinal));
    }
    list.child(rendering)
}

fn outgoing_row(
    theme: &Theme,
    state: &State,
    source: &VaultPath,
    link: &LinkOccurrence,
    ordinal: usize,
) -> El {
    let same_note = link.target.trim().is_empty();
    let resolved = same_note || state.index.resolve(source, &link.target).is_some();
    let label = outgoing_label(link);
    let row = row()
        .key(if resolved {
            crate::vim::list_row(crate::vim::List::Right, format!("right-outgoing:{ordinal}"))
        } else {
            format!("right-outgoing:{ordinal}")
        })
        .role("listitem")
        .focusable(resolved)
        .h(theme.tree_row_height())
        .px(6.0)
        .radius(theme::TREE_ROW_RADIUS)
        .items_center();
    let row = if resolved {
        let target = link.target.clone();
        let heading = link.heading.clone();
        row.label(label.clone())
            .hover_fill(theme.item_hover)
            .press_on_return()
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                let pane = state.active_pane;
                state.open_wikilink(pane, &target, heading.as_deref(), tx, false);
            })
    } else {
        row.label(format!("{label}, {}", t(Msg::Unresolved)))
    };
    row.child(
        text(label.clone())
            .font(theme.ui(400.0))
            .color(if resolved {
                theme.text_normal
            } else {
                theme.text_faint
            })
            .grow(1.0)
            .truncate()
            .help_when_truncated(label),
    )
}

fn outgoing_label(link: &LinkOccurrence) -> String {
    let target = if link.target.trim().is_empty() {
        String::new()
    } else {
        link.target.trim().to_owned()
    };
    match (&link.alias, &link.heading) {
        (Some(alias), _) => alias.clone(),
        (None, Some(heading)) if target.is_empty() => format!("#{heading}"),
        (None, Some(heading)) => format!("{target} > {heading}"),
        (None, None) => target,
    }
}

struct TagNode {
    /// Segment spelling as the index first reported it.
    name: String,
    /// Full tag spelling as the index first reported it.
    full: String,
    /// Canonical folded tag, the node's identity.
    identity: String,
    count: usize,
    depth: usize,
    parent: Option<usize>,
    children: Vec<usize>,
}

#[derive(Default)]
struct TagTree {
    nodes: Vec<TagNode>,
    roots: Vec<usize>,
}

impl TagTree {
    /// Nest tags by canonical identity, so `#Area/UX` and `#area/ux` build one branch.
    fn build(counts: Vec<TagCount>) -> Self {
        let mut tree = Self::default();
        let mut index: HashMap<String, usize> = HashMap::new();
        for entry in counts {
            let segments: Vec<&str> = entry.tag.split('/').collect();
            let mut parent = None;
            let mut prefix = String::new();
            for (depth, segment) in segments.iter().enumerate() {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(segment);
                let identity = canonical_tag(&prefix);
                let at = *index.entry(identity.clone()).or_insert_with(|| {
                    tree.nodes.push(TagNode {
                        name: (*segment).to_owned(),
                        full: prefix.clone(),
                        identity,
                        count: 0,
                        depth,
                        parent,
                        children: Vec::new(),
                    });
                    let at = tree.nodes.len() - 1;
                    match parent {
                        Some(parent) => tree.nodes[parent].children.push(at),
                        None => tree.roots.push(at),
                    }
                    at
                });
                if depth + 1 == segments.len() {
                    tree.nodes[at].count = entry.count;
                    tree.nodes[at].full = entry.tag.clone();
                    tree.nodes[at].name = entry
                        .tag
                        .rsplit_once('/')
                        .map_or(entry.tag.clone(), |(_, name)| name.to_owned());
                }
                parent = Some(at);
            }
        }
        tree
    }
}

fn tags_view(theme: &Theme, state: &State, cache: &Cache) -> El {
    let list = col().key("right-tags").w_full();
    let Some(tree) = cache.tags.as_ref() else {
        return list;
    };
    if tree.nodes.is_empty() {
        return list.child(empty(theme, "right-tags-empty", t(Msg::NoTags)));
    }
    let shown = cache.shown.get(Page::Tags);
    let mut visible = Vec::new();
    for &root in &tree.roots {
        collect_tags(tree, state, root, &mut visible);
    }
    let mut rendering = col()
        .key("right-tag-tree")
        .role("tree")
        .label(t(Msg::RightTags))
        .focus_group()
        .w_full();
    let mut nav = Nav::default();
    for (position, &node) in visible.iter().enumerate() {
        if position >= shown {
            rendering = rendering.child(show_more(theme, Page::Tags));
            break;
        }
        rendering = rendering.child(tag_row(theme, state, tree, node));
        let node_ref = &tree.nodes[node];
        nav.item(
            tag_key(node_ref),
            node_ref.parent.map(|parent| tag_key(&tree.nodes[parent])),
            node_ref
                .children
                .first()
                .map(|&child| tag_key(&tree.nodes[child])),
            Some(NavAction::Tag(node_ref.identity.clone())),
            !state.right.folded_tags.contains(&node_ref.identity),
        );
    }
    rendering = rendering
        .on_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| nav.key(state, event, tx));
    list.child(rendering)
}

fn collect_tags(tree: &TagTree, state: &State, node: usize, rows: &mut Vec<usize>) {
    rows.push(node);
    if state.right.folded_tags.contains(&tree.nodes[node].identity) {
        return;
    }
    for &child in &tree.nodes[node].children {
        collect_tags(tree, state, child, rows);
    }
}

fn tag_key(node: &TagNode) -> String {
    format!("right-tag:{}", node.identity)
}

fn tag_row(theme: &Theme, state: &State, tree: &TagTree, node: usize) -> El {
    let node = &tree.nodes[node];
    let selected = state.right.selected_tag.as_deref() == Some(node.identity.as_str());
    let folded = state.right.folded_tags.contains(&node.identity);
    let has_children = !node.children.is_empty();
    let label = if node.depth == 0 {
        format!("#{}", node.name)
    } else {
        node.name.clone()
    };
    let identity = node.identity.clone();
    let branch = has_children;
    let mut content = row().h_full().grow(1.0).min_w(0.0).items_center().gap(4.0);
    content = content.child(if has_children {
        icon(
            if folded {
                &crate::icons::CHEVRON_RIGHT
            } else {
                &crate::icons::CHEVRON_DOWN
            },
            10.0,
        )
        .color(theme.text_faint)
    } else {
        el().w(10.0).h(10.0)
    });
    content = content.child(
        text(label.clone())
            .font(theme.ui(400.0))
            .color(if selected {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .grow(1.0)
            .truncate()
            .help_when_truncated(label),
    );
    content = content.child(widgets::count_pill(theme, node.count));
    row()
        .key(crate::vim::list_row(crate::vim::List::Right, tag_key(node)))
        .role("treeitem")
        .label(format!(
            "{}, {}",
            node.full,
            fill(
                if node.count == 1 {
                    Msg::TagNotesOne
                } else {
                    Msg::TagNotesMany
                },
                &node.count.to_string()
            )
        ))
        .level(node.depth as u32 + 1)
        .expanded(has_children && !folded)
        .focusable(true)
        .focus_selected(selected)
        .w_full()
        .h(theme.tree_row_height() + 2.0)
        .px(4.0)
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
        .items_center()
        .child(content.ml(node.depth as f32 * 14.0))
        .press_on_return()
        .on_press(move |state: &mut State| {
            state.right.select_tag(&identity);
            if branch {
                state.right.toggle_branch(&identity);
            }
        })
}

fn flashcards_view(theme: &Theme, note: Option<&LoadedNote>, cache: &Cache) -> El {
    let cards = cache.flashcards.as_deref().unwrap_or_default();
    let list = col()
        .key("right-flashcards")
        .w_full()
        .gap(6.0)
        .child(section_header(
            theme,
            "right-flashcards-heading",
            View::Flashcards.label(),
            Some(cards.len()),
        ));
    let Some(note) = note.filter(|_| !cards.is_empty()) else {
        let hint = match i18n::active() {
            Lang::En => {
                "Tag a note with #flashcards. Use Q :: A, ==cloze==, or ? on its own line between question and answer."
            }
            Lang::Es => {
                "Etiqueta una nota con #flashcards. Usa P :: R, ==texto== o ? en una línea entre la pregunta y la respuesta."
            }
        };
        return list.child(empty(theme, "right-flashcards-empty", hint));
    };
    let button = |key, label, tier, mode| {
        let path = note.path.clone();
        widgets::button_at(theme, key, label, tier, 30.0)
            .grow(1.0)
            .on_press(move |state: &mut State| state.start_session(Scope::Note(path.clone()), mode))
    };
    let mut list = list.child(
        row()
            .w_full()
            .gap(6.0)
            .child(button(
                "right-flashcards-review",
                t(Msg::StudyReview),
                Tier::Primary,
                Mode::Review,
            ))
            .child(button(
                "right-flashcards-quick",
                study::strings::quick(),
                Tier::Secondary,
                Mode::Quick,
            )),
    );
    for (index, card) in cards.iter().enumerate() {
        if index >= cache.shown.get(Page::Flashcards) {
            return list.child(show_more(theme, Page::Flashcards));
        }
        let path = note.path.clone();
        let kind = study::strings::card_kind(card.kind);
        let front = card
            .front
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or(&card.front);
        let line = card.line + 1;
        list = list.child(
            col()
                .key(crate::vim::list_row(
                    crate::vim::List::Right,
                    format!("right-flashcards-card:{index}"),
                ))
                .role("button")
                .label(format!("{kind}: {front}"))
                .focusable(true)
                .press_on_return()
                .w_full()
                .gap(6.0)
                .px(10.0)
                .py(8.0)
                .items_start()
                .radius(6.0)
                .fill(theme.snippet_bg)
                .border(1.0, theme.border.alpha(0.6))
                .hover_fill(theme.item_hover)
                .hover_border(theme.modal_border)
                .child(
                    text(kind)
                        .font(theme.ui_small(600.0).tracking(0.2))
                        .color(theme.accent)
                        .fill(theme.accent_soft)
                        .px(6.0)
                        .py(1.0)
                        .radius(4.0)
                        .nowrap(),
                )
                .child(
                    text(front.to_owned())
                        .font(theme.ui(400.0))
                        .color(theme.text_normal)
                        .w_full()
                        .truncate()
                        .help_when_truncated(front.to_owned()),
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.open_search_match(
                        &path,
                        Some(LineTarget {
                            line,
                            needle: String::new(),
                        }),
                        tx,
                    );
                }),
        );
    }
    list
}

fn outline_view(theme: &Theme, cache: &Cache) -> El {
    let list = col().key("right-outline").w_full();
    let Some(outline) = cache.outline.as_ref() else {
        return list;
    };
    if outline.is_empty() {
        return list.child(empty(theme, "right-outline-empty", t(Msg::NoHeadings)));
    }
    let shown = cache.shown.get(Page::Outline);
    let mut rendering = col()
        .key("right-outline-tree")
        .role("tree")
        .label(t(Msg::RightOutline))
        .focus_group()
        .w_full();
    for (position, row) in outline.iter().enumerate() {
        if position >= shown {
            rendering = rendering.child(show_more(theme, Page::Outline));
            break;
        }
        rendering = rendering.child(outline_row(theme, row));
    }
    list.child(rendering)
}

fn outline_row(theme: &Theme, row: &OutlineRow) -> El {
    let anchor = row.anchor.clone();
    let offset = row.offset;
    el().key(crate::vim::list_row(
        crate::vim::List::Right,
        format!("right-outline:{}", row.anchor),
    ))
    .role("treeitem")
    .label(row.text.clone())
    .level(row.level as u32)
    .focusable(true)
    .w_full()
    .h(theme.tree_row_height() + 2.0)
    .pl(8.0)
    .pr(4.0)
    .radius(theme::TREE_ROW_RADIUS)
    .hover_fill(theme.item_hover)
    .hover_group_pointer()
    .items_center()
    .child(
        text(row.text.clone())
            .font(theme.ui(if row.level <= 1 { 500.0 } else { 400.0 }))
            .color(if row.level <= 1 {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .group_color(theme.text_normal)
            .grow(1.0)
            .truncate()
            .help_when_truncated(row.text.clone())
            .ml(row.level.saturating_sub(1) as f32 * 14.0),
    )
    .press_on_return()
    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
        let pane = state.active_pane;
        if !state.reveal_heading(pane, &anchor, tx)
            && let Some(tab) = state.active_tab_mut()
        {
            // The outline read a buffer the note no longer matches: land on its offset.
            tab.editor.reveal_source_offset(offset);
            tx.focus(pane_key(pane, "editor"), true);
        }
    })
}

struct OutlineRow {
    level: u8,
    text: String,
    anchor: String,
    /// Where the heading's block starts in the whole file.
    offset: usize,
}

/// Every heading, nested ones too, with the anchor the reading view keys it by.
fn outline_rows(document: &core_markdown::Document) -> Vec<OutlineRow> {
    core_markdown::heading_blocks(document)
        .into_iter()
        .map(|(heading, start)| {
            let title = heading.text();
            OutlineRow {
                level: heading.level,
                text: if title.is_empty() {
                    t(Msg::UntitledHeading).to_owned()
                } else {
                    title
                },
                anchor: heading.id.clone(),
                offset: start,
            }
        })
        .collect()
}

/// Roving keyboard behavior for a tree or list: Up and Down are Rune's, Right and Left expand,
/// collapse and move between a branch and its rows.
#[derive(Default)]
struct Nav {
    items: HashMap<String, NavItem>,
}

#[derive(Default)]
struct NavItem {
    parent: Option<String>,
    first_child: Option<String>,
    action: Option<NavAction>,
    expanded: bool,
}

enum NavAction {
    Group(Mentions, String),
    Tag(String),
}

impl NavAction {
    fn apply(&self, state: &mut State) {
        match self {
            NavAction::Group(kind, source) => kind.toggle(state, source),
            NavAction::Tag(tag) => state.right.toggle_branch(tag),
        }
    }
}

impl Nav {
    fn item(
        &mut self,
        key: String,
        parent: Option<String>,
        first_child: Option<String>,
        action: Option<NavAction>,
        expanded: bool,
    ) {
        self.items.insert(
            key,
            NavItem {
                parent,
                first_child,
                action,
                expanded,
            },
        );
    }

    fn key(&self, state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
        if event.mods != Mods::default() {
            return false;
        }
        let Some(focused) = tx.focused().map(str::to_owned) else {
            return false;
        };
        let Some(item) = self.items.get(&focused) else {
            return false;
        };
        match event.key {
            Key::Right => {
                let Some(first) = &item.first_child else {
                    return false;
                };
                if item.expanded {
                    tx.focus(first.clone(), true);
                } else if let Some(action) = &item.action {
                    action.apply(state);
                }
                true
            }
            Key::Left => {
                if item.expanded {
                    if let Some(action) = &item.action {
                        action.apply(state);
                    }
                    true
                } else if let Some(parent) = &item.parent {
                    tx.focus(parent.clone(), true);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// The lists that page their rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Backlinks,
    Unlinked,
    Tags,
    Outline,
    Flashcards,
}

impl Page {
    fn slug(self) -> &'static str {
        match self {
            Page::Backlinks => "backlinks",
            Page::Unlinked => "unlinked",
            Page::Tags => "tags",
            Page::Outline => "outline",
            Page::Flashcards => "flashcards",
        }
    }
}

#[derive(Clone, Copy)]
struct Shown {
    backlinks: usize,
    unlinked: usize,
    tags: usize,
    outline: usize,
    flashcards: usize,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            backlinks: PAGE,
            unlinked: PAGE,
            tags: PAGE,
            outline: PAGE,
            flashcards: PAGE,
        }
    }
}

impl Shown {
    fn get(&self, page: Page) -> usize {
        match page {
            Page::Backlinks => self.backlinks,
            Page::Unlinked => self.unlinked,
            Page::Tags => self.tags,
            Page::Outline => self.outline,
            Page::Flashcards => self.flashcards,
        }
    }

    fn more(&mut self, page: Page) {
        match page {
            Page::Backlinks => self.backlinks += PAGE,
            Page::Unlinked => self.unlinked += PAGE,
            Page::Tags => self.tags += PAGE,
            Page::Outline => self.outline += PAGE,
            Page::Flashcards => self.flashcards += PAGE,
        }
    }
}

/// Unlinked mentions the scan keeps.
const MENTION_LIMIT: usize = 500;

/// What the cached models were built from. Any change drops the models that depend on it.
#[derive(Clone, PartialEq, Eq, Default)]
struct Stamp {
    /// Installed indexes, then edits inside the current one.
    index: (u64, u64),
    path: Option<String>,
    /// The text the outline reads: the live buffer's revision or the loaded note's length.
    text: (bool, u64, usize),
}

#[derive(Default)]
struct Cache {
    stamp: Stamp,
    shown: Shown,
    backlinks: Option<Backlinks>,
    tags: Option<TagTree>,
    outline: Option<Vec<OutlineRow>>,
    flashcards: Option<Vec<NoteCardPreview>>,
}

impl Cache {
    /// Rebuild only what `view` needs, and only when the index, the note or its text changed.
    fn refresh(&mut self, state: &State, note: Option<&LoadedNote>, view: View) {
        let index = state.index();
        let editor = state.active_editor().filter(|editor| {
            editor.mode.is_editable() && note.is_some_and(|n| n.path == editor.path)
        });
        let stamp = Stamp {
            index: (state.index_revision, index.revision()),
            path: note.map(|note| note.path.clone()),
            text: (
                editor.is_some(),
                editor.map_or(0, |editor| editor.revision),
                note.map_or(0, |note| note.source.len()),
            ),
        };
        if stamp != self.stamp {
            if stamp.index != self.stamp.index {
                self.tags = None;
            }
            if stamp.index != self.stamp.index || stamp.path != self.stamp.path {
                self.backlinks = None;
            }
            if stamp.path != self.stamp.path {
                self.shown = Shown::default();
            }
            self.outline = None;
            self.flashcards = None;
            self.stamp = stamp;
        }
        match view {
            View::Backlinks => {
                if self.backlinks.is_none() {
                    self.backlinks = Some(match note {
                        Some(note) => Backlinks::build(index, &note.path),
                        None => Backlinks::default(),
                    });
                }
            }
            View::Tags => {
                if self.tags.is_none() {
                    self.tags = Some(TagTree::build(index.tags()));
                }
            }
            View::Outline => {
                if self.outline.is_none() {
                    self.outline = Some(match (editor, note) {
                        (Some(editor), _) => outline_rows(&core_markdown::parse(&editor.source())),
                        (None, Some(note)) => outline_rows(&note.document),
                        _ => Vec::new(),
                    });
                }
            }
            View::Flashcards => {
                if self.flashcards.is_none() {
                    self.flashcards = Some(match (editor, note) {
                        (Some(editor), _) => {
                            study::store::extract_note_preview(&editor.source(), &editor.path)
                        }
                        (None, Some(note)) => {
                            study::store::extract_note_preview(&note.source, &note.path)
                        }
                        _ => Vec::new(),
                    });
                }
            }
            View::Outgoing | View::Ai => {}
        }
    }
}

fn mention_key(state: &State, note: Option<&LoadedNote>) -> Option<MentionKey> {
    Some(MentionKey {
        index: (state.index_revision, state.index().revision()),
        path: note?.path.clone(),
    })
}

/// Starts or cancels the unlinked-mention scan the panel needs, from the window's poll.
///
/// The scan reads every note, so it runs on a task thread against the shared index; a headless
/// state scans inline so scenes and tests stay deterministic. Returns whether the shown answer
/// changed.
pub fn poll(state: &mut State) -> bool {
    let right = &state.right;
    let wanted = (right.open && right.view == View::Backlinks && right.unlinked_open)
        .then(|| mention_key(state, state.active_note()))
        .flatten();
    let Some(wanted) = wanted else {
        state.right.cancel_mentions();
        return false;
    };
    if state.right.mentions_for(Some(&wanted)).is_some()
        || state
            .right
            .unlinked_asked
            .as_ref()
            .is_some_and(|(_, asked)| *asked == wanted)
    {
        return false;
    }
    state.right.cancel_mentions();
    let generation = state.right.unlinked_latest.fetch_add(1, Ordering::Relaxed) + 1;
    state.right.unlinked_asked = Some((generation, wanted.clone()));
    let Ok(path) = VaultPath::new(&wanted.path) else {
        return state.right.apply_mentions(generation, Vec::new());
    };
    if state.sync {
        let scan = state
            .index()
            .unlinked_mentions(&path, MENTION_LIMIT, &|| false);
        return state.right.apply_mentions(generation, scan.hits);
    }
    let latest = Arc::clone(&state.right.unlinked_latest);
    state.loader.start_mentions(
        Arc::clone(&state.index),
        path,
        MENTION_LIMIT,
        generation,
        latest,
    );
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use core_markdown::parse;
    use rune::{Color, Env, Key, KeyEvent, Mods, Runtime};

    use crate::vault::LoadedNote;
    use crate::view as shell_view;
    use crate::{ACTIVE_PROJECTS_NOTE, KITCHEN_SINK_NOTE, PITCH_NOTE};

    fn sample_root() -> PathBuf {
        crate::fixture::root()
    }

    fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
        let mut rt = Runtime::new(state, shell_view, size, Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn shell(note: Option<&str>, size: (f32, f32)) -> Runtime<State> {
        let mut state = State::open(vec![sample_root()], true);
        if let Some(note) = note {
            state.open_sync(note).expect("the fixture note opens");
        }
        runtime(state, size)
    }

    fn synthetic(
        path: &str,
        source: &str,
        others: &[(&str, &str)],
        size: (f32, f32),
    ) -> Runtime<State> {
        let mut state = State::open(vec![sample_root()], true);
        for (path, source) in others {
            state.index_upsert(VaultPath::new(path).expect("valid path"), source);
        }
        state.index_upsert(VaultPath::new(path).expect("valid path"), source);
        set_note(&mut state, path, source);
        runtime(state, size)
    }

    fn set_note(state: &mut State, path: &str, source: &str) {
        state.panes[0].tabs[0].note = Some(LoadedNote {
            path: path.to_owned(),
            source: source.to_owned(),
            document: parse(source),
        });
        state.panes[0].tabs[0].history = vec![crate::HistoryEntry {
            path: path.to_owned(),
            heading: None,
            scroll: 0.0,
        }];
    }

    fn open_panel(rt: &mut Runtime<State>, view: &str) {
        click(rt, "sidebar-right-toggle");
        settle(rt);
        click(rt, view);
        settle(rt);
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.0);
    }

    fn settle(rt: &mut Runtime<State>) {
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    fn element(rt: &Runtime<State>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is laid out"))
    }

    fn backlinks_to(rt: &Runtime<State>, path: &str) -> usize {
        rt.state
            .index()
            .backlink_count(&VaultPath::new(path).expect("valid path"))
    }

    fn count_keys(rt: &Runtime<State>, prefix: &str) -> usize {
        rt.elements()
            .iter()
            .filter(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(prefix))
            })
            .count()
    }

    /// The color of the first text a keyed row draws.
    fn row_text_color(rt: &Runtime<State>, key: &str) -> Option<Color> {
        let elements = rt.elements();
        let row = elements
            .iter()
            .position(|element| element.key.as_deref() == Some(key))?;
        let mut stack = vec![row];
        while let Some(index) = stack.pop() {
            for (child, element) in elements.iter().enumerate() {
                if element.parent != Some(index) {
                    continue;
                }
                if element.text.is_some() {
                    return element.text_color;
                }
                stack.push(child);
            }
        }
        None
    }

    #[test]
    fn the_tab_strip_toggle_opens_the_panel_and_survives_a_split() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
        assert!(
            rt.find("right-sidebar").is_none(),
            "the panel starts closed"
        );

        click(&mut rt, "sidebar-right-toggle");
        settle(&mut rt);
        let panel = element(&rt, "right-sidebar");
        assert_eq!(panel.rect[2], theme::RIGHT_SIDEBAR_WIDTH);
        assert_eq!(panel.rect[0] + panel.rect[2], 1500.0);
        assert_eq!(panel.rect[3], 844.0);
        assert_eq!(panel.fill, rt.state.theme(true).bg_secondary);
        for view in View::ALL {
            let tab = element(&rt, &view.key());
            assert_eq!(tab.role, "tab");
            assert!(tab.focusable);
            assert_eq!(tab.label.as_deref(), Some(view.label()));
        }
        assert_eq!(count_keys(&rt, "sidebar-right-toggle"), 1);

        rt.update(|state, _| state.split_with_note(PITCH_NOTE).expect("split"));
        settle(&mut rt);
        assert_eq!(rt.state.panes.len(), 2);
        assert_eq!(
            count_keys(&rt, "sidebar-right-toggle"),
            1,
            "one toggle even with split panes"
        );
        let toggle = element(&rt, "sidebar-right-toggle");
        let left_pane = element(&rt, "pane:0").rect;
        assert!(
            toggle.rect[0] > left_pane[0] + left_pane[2],
            "the toggle lives in the last pane's strip"
        );

        click(&mut rt, "right-toggle");
        assert!(rt.find("right-sidebar").is_none());
        assert_eq!(rt.presented_focus_key(), Some("sidebar-right-toggle"));
    }

    #[test]
    fn backlink_groups_expand_to_snippets_in_cards() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 1000.0));
        click(&mut rt, "sidebar-right-toggle");
        settle(&mut rt);

        assert!(texts(&rt).iter().any(|text| text == "Linked mentions"));
        assert!(texts(&rt).iter().any(|text| text == "7"));
        assert_eq!(count_keys(&rt, "right-backlink-group:"), 7);
        assert_eq!(
            element(&rt, "right-backlink-group:index/by-area.md").expanded,
            Some(false)
        );
        assert_eq!(count_keys(&rt, "right-backlink:"), 0, "groups start closed");
        assert!(
            rt.find("right-unlinked-header").is_some(),
            "Obsidian's second section is present"
        );
        assert!(element(&rt, "right-unlinked-header").focusable);
        assert_eq!(
            count_keys(&rt, "right-unlinked"),
            1,
            "closed: only the header"
        );

        click(&mut rt, "right-unlinked-header");
        settle(&mut rt);
        assert!(
            count_keys(&rt, "right-unlinked-group:") + count_keys(&rt, "right-unlinked-empty") > 0,
            "opening the section scans the vault and shows groups or the empty message"
        );
        click(&mut rt, "right-unlinked-header");
        settle(&mut rt);

        click(&mut rt, "right-backlink-group:index/by-area.md");
        settle(&mut rt);
        assert_eq!(
            element(&rt, "right-backlink-group:index/by-area.md").expanded,
            Some(true)
        );
        let snippet = element(&rt, "right-backlink:index/by-area.md:7:0");
        assert_eq!(snippet.label.as_deref(), Some("by-area, line 7"));
        let theme = rt.state.theme(true);
        assert_eq!(snippet.fill, theme.snippet_bg, "the snippet sits on a card");
        assert_eq!(snippet.radius, 6.0);
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("Local LLMs make note-taking private again (drafting)")),
            "the wikilink markup is gone: {:?}",
            texts(&rt)
        );

        click(&mut rt, "right-backlink-group:index/active-projects.md");
        settle(&mut rt);
        let row = texts(&rt)
            .into_iter()
            .find(|text| text.contains("drafting 2026-07-19"))
            .expect("the table-row snippet");
        assert!(!row.contains('|'), "table pipes are gone: {row:?}");
        assert!(!row.contains("[["), "wikilink markup is gone: {row:?}");
        click(&mut rt, "right-backlink-group:index/active-projects.md");
        settle(&mut rt);

        click(&mut rt, "right-backlink:index/by-area.md:7:0");
        settle(&mut rt);
        assert_eq!(
            rt.state.active_note().expect("the source opened").path,
            "index/by-area.md"
        );
    }

    #[test]
    fn the_panel_and_status_follow_the_active_pane() {
        let mut rt = shell(Some(ACTIVE_PROJECTS_NOTE), (1500.0, 844.0));
        rt.update(|state, _| state.split_with_note(PITCH_NOTE).expect("split"));
        settle(&mut rt);
        assert_eq!(rt.state.active_pane, 1);
        click(&mut rt, "sidebar-right-toggle");
        settle(&mut rt);

        let pitch_count = backlinks_to(&rt, PITCH_NOTE);
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text == &pitch_count.to_string())
        );
        assert_eq!(
            element(&rt, "right-backlinks-header").label.as_deref(),
            Some(&format!("Linked mentions, {pitch_count}")[..])
        );

        let left_tab = {
            let pane = &rt.state.panes[0];
            format!("pane:0:tab:{}", pane.tabs[pane.active].id)
        };
        click(&mut rt, &left_tab);
        settle(&mut rt);
        assert_eq!(rt.state.active_pane, 0);
        let left_count = backlinks_to(&rt, ACTIVE_PROJECTS_NOTE);
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text == &left_count.to_string())
        );
        assert_eq!(
            element(&rt, "right-backlinks-header").label.as_deref(),
            Some(&format!("Linked mentions, {left_count}")[..])
        );
        assert!(count_keys(&rt, "right-backlink-group:") > 0);

        click(&mut rt, "right-tab-outline");
        settle(&mut rt);
        assert!(rt.find("right-outline:active-projects").is_some());
        assert_eq!(
            count_keys(&rt, "right-backlink-group:"),
            0,
            "the outline replaces the backlink rows"
        );

        click(&mut rt, "right-tab-backlinks");
        settle(&mut rt);
        let group = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("right-backlink-group:"))
            })
            .and_then(|element| element.key)
            .expect("a backlink group");
        click(&mut rt, &group);
        settle(&mut rt);
        let snippet = rt
            .elements()
            .into_iter()
            .find(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("right-backlink:"))
            })
            .and_then(|element| element.key)
            .expect("a snippet");
        click(&mut rt, &snippet);
        settle(&mut rt);
        assert_eq!(
            rt.state.active_pane, 0,
            "the snippet opened beside the pitch"
        );
        assert_eq!(rt.state.pane_note(1).expect("right pane").path, PITCH_NOTE);
        assert_ne!(rt.state.active_note().expect("left note").path, PITCH_NOTE);
    }

    #[test]
    fn roving_keys_walk_the_backlink_tree() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 1000.0));
        click(&mut rt, "sidebar-right-toggle");
        settle(&mut rt);

        rt.update(|_, tx| tx.focus("right-backlink-group:index/active-projects.md", true));
        rt.frame(0.0);
        press(&mut rt, Key::Down, Mods::default());
        assert_eq!(
            rt.presented_focus_key(),
            Some("right-backlink-group:index/by-area.md"),
            "Down moves between source notes"
        );
        press(&mut rt, Key::Right, Mods::default());
        assert_eq!(
            element(&rt, "right-backlink-group:index/by-area.md").expanded,
            Some(true),
            "Right expands a closed group"
        );
        press(&mut rt, Key::Right, Mods::default());
        assert_eq!(
            rt.presented_focus_key(),
            Some("right-backlink:index/by-area.md:7:0"),
            "Right again enters the group"
        );
        press(&mut rt, Key::Left, Mods::default());
        assert_eq!(
            rt.presented_focus_key(),
            Some("right-backlink-group:index/by-area.md")
        );
        press(&mut rt, Key::Left, Mods::default());
        assert_eq!(
            element(&rt, "right-backlink-group:index/by-area.md").expanded,
            Some(false),
            "Left collapses an open group"
        );
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(
            element(&rt, "right-backlink-group:index/by-area.md").expanded,
            Some(true),
            "Enter toggles the focused group"
        );
    }

    #[test]
    fn tags_use_canonical_identity_and_select() {
        let others = [
            ("One.md", "#Area/UX #other\n"),
            ("Two.md", "#area/ux/deep\n"),
            ("Three.md", "#AREA\n"),
        ];
        let mut rt = synthetic("index/Tags.md", "Body.\n", &others, (900.0, 900.0));
        open_panel(&mut rt, "right-tab-tags");

        for key in [
            "right-tag:area",
            "right-tag:area/ux",
            "right-tag:area/ux/deep",
            "right-tag:other",
        ] {
            assert_eq!(element(&rt, key).key.as_deref(), Some(key));
        }
        assert_eq!(
            rt.elements()
                .iter()
                .filter(|element| element.key.as_deref() == Some("right-tag:area"))
                .count(),
            1,
            "case variants collapse to one node"
        );
        let root = element(&rt, "right-tag:area");
        assert_eq!(root.label.as_deref(), Some("Area, 3 notes"));
        assert_eq!(root.level, Some(1));
        let child = element(&rt, "right-tag:area/ux");
        assert_eq!(child.label.as_deref(), Some("Area/UX, 2 notes"));
        assert_eq!(child.level, Some(2));
        assert_eq!(element(&rt, "right-tag:area/ux/deep").level, Some(3));
        assert!(texts(&rt).iter().any(|text| text == "#Area"));
        assert!(texts(&rt).iter().any(|text| text == "UX"));
        assert!(!texts(&rt).iter().any(|text| text == "#area"));

        click(&mut rt, "right-tag:area/ux");
        settle(&mut rt);
        let selected = element(&rt, "right-tag:area/ux");
        assert!(selected.item_selected);
        assert_eq!(
            rt.state.right.selected_tag.as_deref(),
            Some("area/ux"),
            "selection is kept by canonical identity"
        );
        assert_eq!(
            row_text_color(&rt, "right-tag:area/ux"),
            Some(rt.state.theme(true).text_normal)
        );

        rt.update(|_, tx| tx.focus("right-tag:area", true));
        rt.frame(0.0);
        press(&mut rt, Key::Left, Mods::default());
        assert_eq!(
            element(&rt, "right-tag:area").expanded,
            Some(false),
            "Left folds a branch"
        );
        assert!(rt.find("right-tag:area/ux").is_none());
        press(&mut rt, Key::Right, Mods::default());
        assert!(rt.find("right-tag:area/ux").is_some());
    }

    #[test]
    fn outline_scrolls_to_the_exact_rendered_heading_key() {
        let filler = "Filler paragraph.\n\n".repeat(60);
        let source =
            format!("# Start\n\n{filler}## !!!\n\nMore.\n\n## ???\n\n## Deep\n\nThe end.\n");
        let mut rt = synthetic("index/Outline.md", &source, &[], (900.0, 700.0));
        rt.update(|state, _| {
            let tab = &mut state.panes[0].tabs[0];
            tab.editor.load(tab.note.as_ref().expect("note"));
            state.set_editor_mode(0, crate::editor_view::Mode::Reading);
        });
        open_panel(&mut rt, "right-tab-outline");

        let anchors: Vec<String> = rt
            .state
            .right
            .cache
            .borrow()
            .outline
            .as_ref()
            .expect("outline model")
            .iter()
            .map(|row| row.anchor.clone())
            .collect();
        assert_eq!(anchors, ["start", "_", "_-1", "deep"]);
        let punctuation = anchors[2].clone();
        assert!(
            rt.find(&pane_key(0, &format!("heading-{punctuation}")))
                .is_some(),
            "the reading view renders the same key"
        );

        click(&mut rt, &format!("right-outline:{punctuation}"));
        settle(&mut rt);
        let heading = rt
            .presented(&pane_key(0, &format!("heading-{punctuation}")))
            .expect("rendered heading")
            .0;
        assert!(
            heading[1] > 60.0 && heading[1] < 700.0,
            "the note scrolled to the punctuation-only heading: {heading:?}"
        );
    }

    #[test]
    fn unlinked_mentions_list_notes_that_name_the_title_without_linking() {
        let mut rt = synthetic(
            "Target.md",
            "Body.\n",
            &[
                ("Linked.md", "See [[Target]].\n"),
                ("Plain.md", "A target is mentioned here.\n"),
            ],
            (900.0, 900.0),
        );
        open_panel(&mut rt, "right-tab-backlinks");
        assert_eq!(
            count_keys(&rt, "right-unlinked-group:"),
            0,
            "closed by default"
        );
        click(&mut rt, "right-unlinked-header");
        settle(&mut rt);
        assert!(rt.find("right-unlinked-group:Plain.md").is_some());
        assert!(rt.find("right-unlinked-group:Linked.md").is_none());
    }

    #[test]
    fn unlinked_mention_link_button_rewrites_source_note_and_keeps_active_tab() {
        let vault = crate::notes_ops::test_support::TestVault::new(&[
            ("Target.md", "Body.\n"),
            ("Plain.md", "A Target is mentioned here.\n"),
        ]);
        let mut rt = vault.open("Target.md");
        open_panel(&mut rt, "right-tab-backlinks");
        click(&mut rt, "right-unlinked-header");
        settle(&mut rt);
        click(&mut rt, "right-unlinked-group:Plain.md");
        settle(&mut rt);

        assert!(rt.find("right-unlinked-link:Plain.md:1:0").is_some());
        click(&mut rt, "right-unlinked-link:Plain.md:1:0");
        crate::notes_ops::test_support::settle(&mut rt);
        settle(&mut rt);

        let rewritten = std::fs::read_to_string(vault.path().join("Plain.md")).unwrap();
        assert_eq!(rewritten, "A [[Target]] is mentioned here.\n");
        assert_eq!(rt.state.active_path(), Some("Target.md"));
    }

    #[test]
    fn the_flashcards_panel_reads_the_active_note_and_jumps_to_the_card() {
        let source = "#flashcards\n\nCell :: Unit\nWall :: Membrane\n";
        let mut rt = synthetic("Cards.md", source, &[], (1000.0, 800.0));
        assert!(rt.state.command("study:flashcards-panel").is_some());
        rt.update(|state, tx| {
            crate::commands::run(state, "study:flashcards-panel", tx);
        });
        settle(&mut rt);
        assert_eq!(rt.state.right.view, View::Flashcards);
        assert_eq!(
            element(&rt, "right-tab-flashcards").label.as_deref(),
            Some("Flashcards")
        );
        assert_eq!(count_keys(&rt, "right-flashcards-card:"), 2);
        assert!(rt.find("right-flashcards-review").is_some());
        assert!(rt.find("right-flashcards-quick").is_some());

        rt.update(|state, _| {
            let tab = &mut state.panes[0].tabs[0];
            tab.editor.load(tab.note.as_ref().unwrap());
        });
        settle(&mut rt);
        click(&mut rt, "right-flashcards-card:1");
        settle(&mut rt);
        let caret = rt.state.panes[0].tabs[0].editor.text.focus;
        assert!(source[caret..].starts_with("Wall"));

        rt.update(|state, _| {
            set_note(state, "Plain.md", "No card :: No tag.\n");
            state.settings.config.general.language = core_config::Language::Es;
        });
        settle(&mut rt);
        assert_eq!(
            element(&rt, "right-tab-flashcards").label.as_deref(),
            Some("Tarjetas")
        );
        assert!(rt.find("right-flashcards-empty").is_some());
        assert!(rt.find("right-flashcards-review").is_none());
        assert_eq!(count_keys(&rt, "right-flashcards-card:"), 0);

        rt.update(|state, _| state.open_palette(crate::palette::Mode::Commands));
        assert_eq!(
            rt.state.command(FLASHCARDS_COMMAND).unwrap().title(),
            "Estudio: Abrir panel de tarjetas"
        );
    }

    #[test]
    fn the_outline_moves_the_live_caret_to_the_heading() {
        let source = "# Start\n\nText.\n\n## Deep\n\nEnd.\n";
        let mut rt = synthetic("Live.md", source, &[], (900.0, 700.0));
        rt.update(|state, _| {
            let tab = &mut state.panes[0].tabs[0];
            tab.editor.load(tab.note.as_ref().expect("note"));
        });
        open_panel(&mut rt, "right-tab-outline");
        let key = {
            let cache = rt.state.right.cache.borrow();
            format!(
                "right-outline:{}",
                cache.outline.as_ref().expect("rows")[1].anchor
            )
        };
        click(&mut rt, &key);
        settle(&mut rt);
        let caret = rt.state.panes[0].tabs[0].editor.text.focus;
        assert_eq!(&source[caret..caret + 7], "## Deep");
    }

    #[test]
    fn long_lists_show_a_page_at_a_time() {
        let others: Vec<(String, String)> = (0..250)
            .map(|index| (format!("Tag{index}.md"), format!("#tag{index:03}\n")))
            .collect();
        let borrowed: Vec<(&str, &str)> = others
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        let mut rt = synthetic("index/Tags.md", "Body.\n", &borrowed, (900.0, 900.0));
        open_panel(&mut rt, "right-tab-tags");
        assert_eq!(count_keys(&rt, "right-tag:"), PAGE);
        assert!(rt.find("right-show-more-tags").is_some());
        let total = rt.state.index().tags().len();
        assert!(total > PAGE);

        rt.update(|_, tx| tx.scroll_to_instant("right-panel-body", 0.0, 10_000.0));
        settle(&mut rt);
        click(&mut rt, "right-show-more-tags");
        settle(&mut rt);
        assert_eq!(count_keys(&rt, "right-tag:"), total);
        assert!(rt.find("right-show-more-tags").is_none());
    }

    #[test]
    fn the_cached_models_follow_index_and_note_changes() {
        let mut rt = synthetic(
            "Target.md",
            "Body.\n",
            &[("Source.md", "[[Target]]\n")],
            (900.0, 900.0),
        );
        open_panel(&mut rt, "right-tab-backlinks");
        assert_eq!(count_keys(&rt, "right-backlink-group:"), 1);

        rt.update(|state, _| {
            state.index_upsert(
                VaultPath::new("New.md").expect("valid path"),
                "[[Target]] again\n",
            );
        });
        settle(&mut rt);
        assert_eq!(
            count_keys(&rt, "right-backlink-group:"),
            2,
            "a new index revision rebuilds the backlinks model"
        );

        rt.update(|state, _| {
            state.panes[0].tabs[0].note = Some(LoadedNote {
                path: "Source.md".to_owned(),
                source: "[[Target]]\n".to_owned(),
                document: parse("[[Target]]\n"),
            });
        });
        settle(&mut rt);
        assert_eq!(
            rt.state.right.cache.borrow().stamp.path.as_deref(),
            Some("Source.md")
        );
        assert_eq!(
            count_keys(&rt, "right-backlink-group:"),
            0,
            "the model follows the active note"
        );
    }

    #[test]
    fn ctrl_shift_b_toggles_the_panel_and_moves_focus_with_it() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
        let chord = Mods {
            cmd: true,
            shift: true,
            ..Mods::default()
        };
        press(&mut rt, Key::Command('b'), chord);
        assert!(rt.state.right.open);
        assert_eq!(rt.presented_focus_key(), Some("right-tab-backlinks"));

        press(&mut rt, Key::Command('b'), chord);
        assert!(!rt.state.right.open);
        assert_eq!(rt.presented_focus_key(), Some("sidebar-right-toggle"));
    }

    #[test]
    fn tab_keys_switch_views_without_the_pointer() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
        click(&mut rt, "sidebar-right-toggle");
        settle(&mut rt);
        rt.update(|_, tx| tx.focus("right-tab-backlinks", true));
        rt.frame(0.0);

        press(&mut rt, Key::Right, Mods::default());
        assert_eq!(rt.presented_focus_key(), Some("right-tab-outgoing"));
        press(&mut rt, Key::Enter, Mods::default());
        assert_eq!(rt.state.right.view, View::Outgoing);
        assert!(rt.find("right-outgoing").is_some());
    }

    #[test]
    fn outgoing_links_open_resolved_notes_and_fade_unresolved_ones() {
        let mut rt = synthetic(
            "index/Outgoing.md",
            "See [[Welcome]] and [[Missing note]].\n",
            &[("Welcome.md", "Body.\n")],
            (900.0, 700.0),
        );
        open_panel(&mut rt, "right-tab-outgoing");

        let resolved = element(&rt, "right-outgoing:0");
        let unresolved = element(&rt, "right-outgoing:1");
        assert!(resolved.focusable, "a resolved link opens its note");
        assert!(!unresolved.focusable, "an unresolved link is inert for now");
        let theme = rt.state.theme(true);
        assert_eq!(
            row_text_color(&rt, "right-outgoing:0"),
            Some(theme.text_normal)
        );
        assert_eq!(
            row_text_color(&rt, "right-outgoing:1"),
            Some(theme.text_faint)
        );

        click(&mut rt, "right-outgoing:0");
        assert_eq!(
            rt.state.active_note().expect("the target opened").path,
            "Welcome.md"
        );
    }

    #[test]
    fn context_display_strips_markup_and_keeps_the_match() {
        let raw = "| [[Local LLMs|the pitch]] | **drafting** | [link](https://example.com) |";
        let start = raw.find("[[Local").expect("the link");
        let end = start + "[[Local LLMs|the pitch]]".len();
        let display = context_display(raw, start..end);
        assert_eq!(
            display.text, "the pitch drafting link",
            "pipes, bold and the Markdown link target are gone"
        );
        assert_eq!(
            display
                .highlight
                .as_ref()
                .map(|range| &display.text[range.clone()]),
            Some("the pitch")
        );

        let heading = context_display("## A heading with `code`", 5..12);
        assert_eq!(heading.text, "A heading with code");
        assert_eq!(
            heading
                .highlight
                .as_ref()
                .map(|range| &heading.text[range.clone()]),
            Some("heading")
        );

        let plain = context_display("No markup here", 3..9);
        assert_eq!(plain.text, "No markup here");
        assert_eq!(
            plain
                .highlight
                .as_ref()
                .map(|range| &plain.text[range.clone()]),
            Some("markup")
        );
    }

    #[test]
    fn a_closed_panel_lays_out_no_views() {
        let rt = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
        for key in [
            "right-tablist",
            "right-panel-body",
            "right-sidebar",
            "right-backlinks",
        ] {
            assert!(rt.find(key).is_none(), "{key} is gone while closed");
        }
    }
}
