use crate::block;
use crate::buffer::Buffer;
use crate::change::{Bias, Change, ChangeSet, Plan};
use crate::inline;
use crate::selection::{Selection, Selections};
use crate::text::{grapheme_after, grapheme_before, word_end_after, word_start_before};

/// An editing command. The editor applies it to every selection at once where that makes sense.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Inserts text at each selection, replacing it when it is not empty. Consecutive typing is
    /// grouped into one undo step.
    InsertText(String),
    /// Inserts clipboard text as its own undo step, replacing the selection.
    Paste(String),
    /// Deletes the grapheme before each caret, or the selection.
    DeleteBackward,
    /// Deletes the grapheme after each caret, or the selection.
    DeleteForward,
    /// Deletes the word before each caret, or the selection.
    DeleteWordBackward,
    /// Deletes the word after each caret, or the selection.
    DeleteWordForward,
    /// Inserts a newline and continues a list, task or quote prefix.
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
    /// Set by Enter when the edit only relabelled an ordered list and inserted item lines.
    pub marker: Option<crate::change::MarkerEdit>,
}

pub(crate) fn run(
    buffer: &mut Buffer,
    selections: &Selections,
    command: Command,
) -> Option<Outcome> {
    match command {
        Command::InsertText(text) | Command::Paste(text) => insert_text(buffer, selections, &text),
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
    let surviving = mapping.surviving(plans.len());
    let mut items = Vec::with_capacity(plans.len());
    let mut new_primary = None;
    for (index, (anchor, head)) in plans.iter().enumerate() {
        if !surviving.get(index).copied().unwrap_or(true) {
            continue;
        }
        if index == primary {
            new_primary = Some(items.len());
        }
        items.push(Selection::new(
            anchor.resolve(&mapping),
            head.resolve(&mapping),
        ));
    }
    if items.is_empty() {
        items.push(Selection::caret(0));
        new_primary = Some(0);
    }
    Some(Outcome {
        changes: mapping.into_changes(),
        after: Selections::with_primary(items, new_primary.unwrap_or(0)),
        marker: None,
    })
}

fn insert_text(buffer: &mut Buffer, selections: &Selections, text: &str) -> Option<Outcome> {
    if text.is_empty() {
        return None;
    }
    let len = text.len();
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for (owner, selection) in selections.iter().enumerate() {
        changes.replace_for(owner, selection.range(), text);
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
    for (owner, selection) in selections.iter().enumerate() {
        let range = if !selection.is_empty() {
            selection.range()
        } else {
            match kind {
                Delete::Backward => grapheme_before(buffer, selection.head)
                    .map(|g| g.start..selection.head)
                    .unwrap_or(selection.head..selection.head),
                Delete::Forward => grapheme_after(buffer, selection.head)
                    .map(|g| selection.head..g.end)
                    .unwrap_or(selection.head..selection.head),
                Delete::WordBackward => word_start_before(buffer, selection.head)..selection.head,
                Delete::WordForward => selection.head..word_end_after(buffer, selection.head),
            }
        };
        if !range.is_empty() {
            changes.replace_for(owner, range.clone(), "");
        }
        let caret = Plan::At(range.start, Bias::Start);
        plans.push((caret, caret));
    }
    finish(buffer, changes, &plans, selections.primary_index())
}
