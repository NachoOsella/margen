//! Markdown editing for Margen: a rope buffer, multiple selections and undoable commands.
//!
//! The crate keeps Rune out and builds for `wasm32-unknown-unknown`. It owns no files and no
//! clock: the caller passes text in, applies [`Command`]s with a monotonic millisecond clock, and
//! draws the result.
//!
//! ```
//! use core_editor::{Command, Editor};
//!
//! let mut editor = Editor::new("- uno");
//! editor.set_caret(5);
//! editor.apply(Command::Enter, 0);
//! assert_eq!(editor.text(), "- uno\n- ");
//! editor.apply(Command::InsertText("dos".into()), 600);
//! editor.undo();
//! assert_eq!(editor.text(), "- uno\n- ");
//! ```
//!
//! What the crate covers:
//!
//! - [`Buffer`]: character offsets, with byte, line and column conversions.
//! - [`Selection`] and [`Selections`]: anchor and head, one primary cursor, merged overlaps.
//! - [`Command`]: typing, character and word deletion, list and quote continuation, indentation,
//!   inline toggles, headings, task boxes, links, line moves and duplication.
//! - [`Editor`]: applies commands, groups consecutive typing into one undo step and maps the
//!   selections through every change.
//!
//! All positions are character offsets. Byte offsets only appear where the buffer converts.

mod block;
mod buffer;
mod change;
mod command;
mod editor;
mod history;
mod inline;
mod selection;
mod text;

pub use buffer::Buffer;
pub use command::Command;
pub use editor::Editor;
pub use history::TYPING_GROUP_MS;
pub use selection::{Selection, Selections};
pub use text::{is_word_char, word_range};
