//! Rune-free Vim input engines. The caller decides when Vim is active, applies editor patches,
//! and handles platform effects such as scrolling, search, history and clipboard access.

pub mod editor;
pub mod key;
pub mod navigation;
pub mod reading;

mod bindings;
mod motion;
mod objects;

pub use editor::{
    EDITOR_ACTIONS, Register, TextPatch, VimEditorAction, VimEditorEngine, VimEditorOutcome,
    VimMode, is_editor_action,
};
pub use key::{VimKey, VimKeyEvent, VimMods, VimNotationError, format_sequence, parse_sequence};
pub use navigation::{NAV_ACTIONS, VimNavAction, VimNavEngine, VimNavOutcome};
pub use reading::{READING_ACTIONS, VimReadingAction, VimReadingEngine, VimReadingOutcome};
