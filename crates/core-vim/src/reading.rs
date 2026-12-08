//! Vim motions for the rendered note.

use core_config::Vim;

use crate::{
    bindings::{Chords, Lookup},
    key::VimKeyEvent,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimReadingAction {
    ScrollDown(u32),
    ScrollUp(u32),
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    ScrollTop,
    ScrollBottom,
    NextHeading(usize),
    PrevHeading(usize),
    OpenFind,
    /// `?`: Find, with `n` stepping backward.
    OpenFindBackward,
    FindNext,
    FindPrev,
    EnterEditMode,
    CopySelection,
    GoBack,
    GoForward,
    NextTab,
    PrevTab,
    CloseTab,
    FocusExplorer,
    FocusPaneLeft,
    FocusPaneRight,
    CyclePane,
    QuickSwitcher,
}

/// Canonical action IDs and their primary default sequences. Empty means unbound.
/// `<C-w>h` focuses the explorer directly; `<C-h>` moves relative to the current pane.
pub const READING_ACTIONS: &[(&str, &str)] = &[
    ("scroll_down", "j"),
    ("scroll_up", "k"),
    ("half_page_down", "<C-d>"),
    ("half_page_up", "<C-u>"),
    ("page_down", "<C-f>"),
    ("page_up", "<C-b>"),
    ("scroll_top", "gg"),
    ("scroll_bottom", "G"),
    ("next_heading", "]]"),
    ("prev_heading", "[["),
    ("open_find", "/"),
    ("open_find_backward", "?"),
    ("find_next", "n"),
    ("find_prev", "N"),
    ("enter_edit", "i"),
    ("copy_selection", "y"),
    ("go_back", "<C-o>"),
    ("go_forward", "<C-i>"),
    ("next_tab", "gt"),
    ("prev_tab", "gT"),
    ("close_tab", "x"),
    ("focus_explorer", "<C-w>h"),
    ("focus_pane_left", "<C-h>"),
    ("focus_pane_right", "<C-w>l"),
    ("cycle_pane", "<C-w>w"),
    ("quick_switcher", ""),
];

const ALIASES: &[(&str, &str)] = &[
    ("half_page_down", "d"),
    ("half_page_up", "u"),
    ("page_down", "<Space>"),
    ("page_up", "<S-Space>"),
    ("next_heading", "}"),
    ("prev_heading", "{"),
    ("enter_edit", "a"),
    ("go_back", "H"),
    ("go_forward", "L"),
    ("focus_pane_right", "<C-l>"),
];

impl VimReadingAction {
    /// Stable ID accepted as a custom binding target.
    pub fn id(&self) -> &'static str {
        match self {
            Self::ScrollDown(_) => "scroll_down",
            Self::ScrollUp(_) => "scroll_up",
            Self::HalfPageDown => "half_page_down",
            Self::HalfPageUp => "half_page_up",
            Self::PageDown => "page_down",
            Self::PageUp => "page_up",
            Self::ScrollTop => "scroll_top",
            Self::ScrollBottom => "scroll_bottom",
            Self::NextHeading(_) => "next_heading",
            Self::PrevHeading(_) => "prev_heading",
            Self::OpenFind => "open_find",
            Self::OpenFindBackward => "open_find_backward",
            Self::FindNext => "find_next",
            Self::FindPrev => "find_prev",
            Self::EnterEditMode => "enter_edit",
            Self::CopySelection => "copy_selection",
            Self::GoBack => "go_back",
            Self::GoForward => "go_forward",
            Self::NextTab => "next_tab",
            Self::PrevTab => "prev_tab",
            Self::CloseTab => "close_tab",
            Self::FocusExplorer => "focus_explorer",
            Self::FocusPaneLeft => "focus_pane_left",
            Self::FocusPaneRight => "focus_pane_right",
            Self::CyclePane => "cycle_pane",
            Self::QuickSwitcher => "quick_switcher",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimReadingOutcome {
    Action(VimReadingAction),
    /// The empty string clears an incomplete sequence without invoking an action.
    Pending(String),
    Ignored,
}

#[derive(Debug, Default)]
pub struct VimReadingEngine(Chords);

impl VimReadingEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears pending keys after changing focus or replacing the current note.
    pub fn reset(&mut self) {
        self.0.reset();
    }

    pub fn handle_key(&mut self, event: VimKeyEvent, config: &Vim) -> VimReadingOutcome {
        use VimReadingAction::*;
        let (id, count) =
            match self
                .0
                .handle(event, &config.reading, READING_ACTIONS, ALIASES, None)
            {
                Lookup::Action(id, count) => (id, count),
                Lookup::Pending(keys) => return VimReadingOutcome::Pending(keys),
                Lookup::Ignored => return VimReadingOutcome::Ignored,
            };
        let lines = config.scroll_step_lines.saturating_mul(count as u32);
        let action = match id {
            "scroll_down" => ScrollDown(lines),
            "scroll_up" => ScrollUp(lines),
            "half_page_down" => HalfPageDown,
            "half_page_up" => HalfPageUp,
            "page_down" => PageDown,
            "page_up" => PageUp,
            "scroll_top" => ScrollTop,
            "scroll_bottom" => ScrollBottom,
            "next_heading" => NextHeading(count),
            "prev_heading" => PrevHeading(count),
            "open_find" => OpenFind,
            "open_find_backward" => OpenFindBackward,
            "find_next" => FindNext,
            "find_prev" => FindPrev,
            "enter_edit" => EnterEditMode,
            "copy_selection" => CopySelection,
            "go_back" => GoBack,
            "go_forward" => GoForward,
            "next_tab" => NextTab,
            "prev_tab" => PrevTab,
            "close_tab" => CloseTab,
            "focus_explorer" => FocusExplorer,
            "focus_pane_left" => FocusPaneLeft,
            "focus_pane_right" => FocusPaneRight,
            "cycle_pane" => CyclePane,
            "quick_switcher" => QuickSwitcher,
            _ => return VimReadingOutcome::Ignored,
        };
        VimReadingOutcome::Action(action)
    }
}
