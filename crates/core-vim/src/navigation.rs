//! Vim motions for workspace navigation.

use core_config::Vim;

use crate::{
    bindings::{Chords, Lookup},
    key::VimKeyEvent,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimNavAction {
    MoveDown(usize),
    MoveUp(usize),
    HalfPageDown,
    HalfPageUp,
    First,
    Last,
    CollapseOrParent,
    ExpandOrOpen,
    Open,
    /// Opens the highlighted note in the active pane and keeps the keyboard in the explorer.
    Preview,
    OpenInNewTab,
    NewNote,
    Rename,
    Delete,
    ExpandAll,
    CollapseAll,
    FocusNote,
    NextTab,
    PrevTab,
    GoBack,
    GoForward,
    OpenSearch,
}

/// Canonical action IDs and their primary default sequences. Empty means unbound.
pub const NAV_ACTIONS: &[(&str, &str)] = &[
    ("move_down", "j"),
    ("move_up", "k"),
    ("half_page_down", "<C-d>"),
    ("half_page_up", "<C-u>"),
    ("first", "gg"),
    ("last", "G"),
    ("collapse_or_parent", "h"),
    ("expand_or_open", "l"),
    ("open", "o"),
    ("preview", "<Space>"),
    ("open_in_new_tab", "t"),
    ("new_note", "a"),
    ("rename", "r"),
    ("delete", "D"),
    ("expand_all", "zR"),
    ("collapse_all", "zM"),
    ("focus_note", "<Esc>"),
    ("next_tab", "gt"),
    ("prev_tab", "gT"),
    ("go_back", "<C-o>"),
    ("go_forward", "<C-i>"),
    ("open_search", "/"),
];

const ALIASES: &[(&str, &str)] = &[
    ("open", "<CR>"),
    ("focus_note", "<C-l>"),
    ("focus_note", "<C-w>l"),
    ("focus_note", "<C-w>w"),
    ("focus_note", "q"),
];

impl VimNavAction {
    /// Stable ID accepted as a custom binding target.
    pub fn id(&self) -> &'static str {
        match self {
            Self::MoveDown(_) => "move_down",
            Self::MoveUp(_) => "move_up",
            Self::HalfPageDown => "half_page_down",
            Self::HalfPageUp => "half_page_up",
            Self::First => "first",
            Self::Last => "last",
            Self::CollapseOrParent => "collapse_or_parent",
            Self::ExpandOrOpen => "expand_or_open",
            Self::Open => "open",
            Self::Preview => "preview",
            Self::OpenInNewTab => "open_in_new_tab",
            Self::NewNote => "new_note",
            Self::Rename => "rename",
            Self::Delete => "delete",
            Self::ExpandAll => "expand_all",
            Self::CollapseAll => "collapse_all",
            Self::FocusNote => "focus_note",
            Self::NextTab => "next_tab",
            Self::PrevTab => "prev_tab",
            Self::GoBack => "go_back",
            Self::GoForward => "go_forward",
            Self::OpenSearch => "open_search",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimNavOutcome {
    Action(VimNavAction),
    /// The empty string clears an incomplete sequence without invoking an action.
    Pending(String),
    Ignored,
}

#[derive(Debug, Default)]
pub struct VimNavEngine(Chords);

impl VimNavEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears pending keys after changing focus or replacing the current note.
    pub fn reset(&mut self) {
        self.0.reset();
    }

    pub fn handle_key(&mut self, event: VimKeyEvent, config: &Vim) -> VimNavOutcome {
        use VimNavAction::*;
        let (id, count) = match self.0.handle(
            event,
            &config.navigation,
            NAV_ACTIONS,
            ALIASES,
            Some("focus_note"),
        ) {
            Lookup::Action(id, count) => (id, count),
            Lookup::Pending(keys) => return VimNavOutcome::Pending(keys),
            Lookup::Ignored => return VimNavOutcome::Ignored,
        };
        let action = match id {
            "move_down" => MoveDown(count),
            "move_up" => MoveUp(count),
            "half_page_down" => HalfPageDown,
            "half_page_up" => HalfPageUp,
            "first" => First,
            "last" => Last,
            "collapse_or_parent" => CollapseOrParent,
            "expand_or_open" => ExpandOrOpen,
            "open" => Open,
            "preview" => Preview,
            "open_in_new_tab" => OpenInNewTab,
            "new_note" => NewNote,
            "rename" => Rename,
            "delete" => Delete,
            "expand_all" => ExpandAll,
            "collapse_all" => CollapseAll,
            "focus_note" => FocusNote,
            "next_tab" => NextTab,
            "prev_tab" => PrevTab,
            "go_back" => GoBack,
            "go_forward" => GoForward,
            "open_search" => OpenSearch,
            _ => return VimNavOutcome::Ignored,
        };
        VimNavOutcome::Action(action)
    }
}
