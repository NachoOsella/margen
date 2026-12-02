//! Markdown editing for Margen: a rope buffer, multiple selections, undoable commands and the
//! line decorations the live preview needs.
//!
//! The crate keeps Rune out and builds for `wasm32-unknown-unknown`. It owns no files and no
//! clock: the caller passes text in, applies [`Command`]s with a monotonic millisecond clock, and
//! draws the result.
//!
//! ```
//! use core_editor::{Command, Decorator, Editor};
//!
//! let mut editor = Editor::new("# Título\n\nTexto con **énfasis**.\n");
//! editor.set_caret(editor.buffer().len_chars());
//! editor.apply(Command::InsertText("\n- [ ] tarea".into()), 0);
//!
//! let active = editor.active_lines();
//! let mut decorator = Decorator::new();
//! let lines = decorator.decorate(editor.buffer(), &active);
//! assert_eq!(lines[0].spans[0].syntax, core_editor::Syntax::Heading(1));
//! assert_eq!(lines[0].conceal, [0..2]);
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
//! - [`Decorator`]: per-line style spans and Markdown marker ranges to conceal, except on the
//!   lines that hold a caret. [`Editor::take_edit`] tells it which lines an edit touched.
//! - Find and replace: [`find_all`] and [`Editor::replace_all`].
//! - Folding: [`compute_fold_ranges`] for headings, lists and blockquotes, and [`FoldState`] for
//!   the collapsed ones.
//!
//! Every position and range this crate accepts or reports is a UTF-8 byte offset, the unit Rune
//! uses for carets. Byte offsets are clamped to character boundaries.

mod block;
mod buffer;
mod change;
mod command;
mod decorate;
mod editor;
mod fold;
mod history;
mod inline;
mod search;
mod selection;
mod text;

pub use buffer::Buffer;
pub use change::{EditSpan, MarkerEdit};
pub use command::Command;
pub use decorate::{Decorator, LineDecoration, StyledSpan, Syntax};
pub use editor::Editor;
pub use fold::{FoldKind, FoldRange, FoldState, compute_fold_ranges};
pub use history::TYPING_GROUP_MS;
pub use search::{SearchError, SearchMatch, SearchMode, SearchOptions, find_all};
pub use selection::{Selection, Selections};
pub use text::{is_word_char, word_range};
