use std::ops::Range;

use crate::block;
use crate::buffer::Buffer;
use crate::change::{Bias, Change, ChangeSet, Plan};
use crate::inline;
use crate::selection::{Selection, Selections};
use crate::text::{word_end_after, word_start_before};

/// An editing command. The editor applies it to every selection at once where that makes sense.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Inserts text at each selection, replacing it when it is not empty.
    InsertText(String),
    /// Deletes the character before each caret, or the selection.
    DeleteBackward,
    /// Deletes the character after each caret, or the selection.
    DeleteForward,
    /// Deletes the word before each caret, or the selection.
    DeleteWordBackward,
    /// Deletes the word after each caret, or the selection.
    DeleteWordForward,
    /// Inserts a newline and continues a list, task, quote or callout prefix.
    Enter,
    /// Adds two spaces to the start of every non-empty touched line.
    Indent,
    /// Removes a leading tab or up to two leading spaces from the touched lines.
    Outdent,
    ToggleBold,
    ToggleItalic,
    ToggleStrike,
    ToggleInlineCode,
    ToggleHighlight,
    /// Sets the heading level of the touched lines; `0` removes the heading.
    SetHeading(u8),
    /// Adds, removes or flips the task checkbox on the touched lines. A line that is not a list
    /// item becomes `- [ ] ...` after its indentation.
    ToggleTask,
    /// Wraps each selection in `[[...]]`; with no selection it inserts `[[]]` and puts the caret
    /// between the brackets. With a selection the selection stays on the target text.
    InsertLink,
    /// Moves the touched lines above the previous line.
    MoveLineUp,
    /// Moves the touched lines below the next line.
    MoveLineDown,
    /// Copies the touched lines below themselves and moves the carets to the copy.
    DuplicateLine,
    /// Undoes the last group. [`crate::Editor::undo`] does the same without a command.
    Undo,
    /// Redoes the last undone group. [`crate::Editor::redo`] does the same without a command.
    Redo,
}

/// The buffer changes and new selections a command produced.
pub(crate) struct Outcome {
    pub changes: Vec<Change>,
    pub after: Selections,
}

pub(crate) fn run(
    buffer: &mut Buffer,
    selections: &Selections,
    command: Command,
) -> Option<Outcome> {
    match command {
        Command::InsertText(text) => insert_text(buffer, selections, &text),
        Command::DeleteBackward => delete(buffer, selections, Delete::Backward),
        Command::DeleteForward => delete(buffer, selections, Delete::Forward),
        Command::DeleteWordBackward => delete(buffer, selections, Delete::WordBackward),
        Command::DeleteWordForward => delete(buffer, selections, Delete::WordForward),
        Command::Enter => block::enter(buffer, selections),
        Command::Indent => block::indent(buffer, selections, false),
        Command::Outdent => block::indent(buffer, selections, true),
        Command::ToggleBold => inline::toggle(buffer, selections, inline::Style::Bold),
        Command::ToggleItalic => inline::toggle(buffer, selections, inline::Style::Italic),
        Command::ToggleStrike => inline::toggle(buffer, selections, inline::Style::Strike),
        Command::ToggleInlineCode => inline::toggle(buffer, selections, inline::Style::Code),
        Command::ToggleHighlight => inline::toggle(buffer, selections, inline::Style::Highlight),
        Command::SetHeading(level) => block::set_heading(buffer, selections, level),
        Command::ToggleTask => block::toggle_task(buffer, selections),
        Command::InsertLink => inline::insert_link(buffer, selections),
        Command::MoveLineUp => block::move_lines(buffer, selections, true),
        Command::MoveLineDown => block::move_lines(buffer, selections, false),
        Command::DuplicateLine => block::duplicate_lines(buffer, selections),
        Command::Undo | Command::Redo => None,
    }
}

/// Applies a command's changes and resolves every caret plan through them.
pub(crate) fn finish(
    buffer: &mut Buffer,
    changes: ChangeSet,
    plans: &[(Plan, Plan)],
    primary: usize,
) -> Option<Outcome> {
    if changes.is_empty() {
        return None;
    }
    let mapping = changes.apply(buffer);
    let items = plans
        .iter()
        .map(|(anchor, head)| Selection::new(anchor.resolve(&mapping), head.resolve(&mapping)))
        .collect();
    Some(Outcome {
        changes: mapping.into_changes(),
        after: Selections::with_primary(items, primary),
    })
}

fn insert_text(buffer: &mut Buffer, selections: &Selections, text: &str) -> Option<Outcome> {
    if text.is_empty() {
        return None;
    }
    let len = text.chars().count();
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for selection in selections.iter() {
        changes.replace(selection.range(), text);
        let caret = Plan::Inside(selection.start(), len);
        plans.push((caret, caret));
    }
    finish(buffer, changes, &plans, selections.primary_index())
}

#[derive(Clone, Copy)]
enum Delete {
    Backward,
    Forward,
    WordBackward,
    WordForward,
}

fn delete(buffer: &mut Buffer, selections: &Selections, kind: Delete) -> Option<Outcome> {
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for selection in selections.iter() {
        let range = if !selection.is_empty() {
            selection.range()
        } else {
            match kind {
                Delete::Backward => char_before(buffer, selection.head),
                Delete::Forward => char_after(buffer, selection.head),
                Delete::WordBackward => word_start_before(buffer, selection.head)..selection.head,
                Delete::WordForward => selection.head..word_end_after(buffer, selection.head),
            }
        };
        if !range.is_empty() {
            changes.replace(range.clone(), "");
        }
        let caret = Plan::At(range.start, Bias::Start);
        plans.push((caret, caret));
    }
    finish(buffer, changes, &plans, selections.primary_index())
}

/// Byte-safe deletion of one character before `pos`. Joins `\r\n` as one unit.
fn char_before(buffer: &Buffer, pos: usize) -> Range<usize> {
    if pos == 0 || buffer.is_empty() {
        return pos..pos;
    }
    let mut start = pos - 1;
    if buffer.char_at(start) == Some('\n') && start > 0 && buffer.char_at(start - 1) == Some('\r') {
        start -= 1;
    }
    start..pos
}

/// Byte-safe deletion of one character after `pos`. Treats `\r\n` as one unit.
fn char_after(buffer: &Buffer, pos: usize) -> Range<usize> {
    if pos >= buffer.len_chars() {
        return pos..pos;
    }
    let mut end = pos + 1;
    if buffer.char_at(pos) == Some('\r') && buffer.char_at(end) == Some('\n') {
        end += 1;
    }
    pos..end
}
