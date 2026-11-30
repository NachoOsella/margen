use std::collections::BTreeSet;

use crate::Buffer;
use crate::change::{Bias, ChangeSet, Plan, Transaction};
use crate::command::{self, Command};
use crate::history::{EditKind, History};
use crate::search::{self, SearchError, SearchMatch, SearchOptions};
use crate::selection::{Selection, Selections};

/// A Markdown note being edited: text, selections and undo history.
///
/// ```
/// use core_editor::{Command, Editor};
///
/// let mut editor = Editor::new("- uno");
/// editor.set_caret(5);
/// editor.apply(Command::Enter, 0);
/// assert_eq!(editor.text(), "- uno\n- ");
/// editor.apply(Command::InsertText("dos".into()), 600);
/// assert_eq!(editor.text(), "- uno\n- dos");
/// editor.undo();
/// assert_eq!(editor.text(), "- uno\n- ");
/// ```
pub struct Editor {
    buffer: Buffer,
    selections: Selections,
    history: History,
}

impl Editor {
    pub fn new(source: &str) -> Self {
        Self {
            buffer: Buffer::new(source),
            selections: Selections::caret(0),
            history: History::default(),
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub fn text(&self) -> String {
        self.buffer.text()
    }

    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    /// Replaces the selections, clamping every position to the buffer and merging overlaps.
    pub fn set_selections(&mut self, selections: Selections) {
        let len = self.buffer.len_chars();
        let items = selections
            .iter()
            .map(|selection| Selection::new(selection.anchor.min(len), selection.head.min(len)))
            .collect();
        self.selections = Selections::with_primary(items, selections.primary_index());
    }

    pub fn set_caret(&mut self, pos: usize) {
        self.set_selections(Selections::caret(pos));
    }

    /// Lines that hold a caret, which the live preview shows as source instead of decorating.
    pub fn active_lines(&self) -> BTreeSet<usize> {
        self.selections
            .iter()
            .map(|selection| self.buffer.char_to_line(selection.head))
            .collect()
    }

    /// Runs a command atomically. `now_ms` is the caller's monotonic clock in milliseconds; it
    /// groups consecutive typing into one undo step. Returns whether the document changed; a
    /// command that has nothing to do returns `false` and leaves the undo history alone.
    pub fn apply(&mut self, command: Command, now_ms: u64) -> bool {
        let kind = match &command {
            Command::InsertText(_) => EditKind::TypingInsert,
            Command::DeleteBackward | Command::DeleteForward => EditKind::TypingDelete,
            Command::Undo => return self.undo(),
            Command::Redo => return self.redo(),
            _ => EditKind::Other,
        };
        let Some(outcome) = command::run(&mut self.buffer, &self.selections, command) else {
            return false;
        };
        let transaction = Transaction {
            changes: outcome.changes,
            before: self.selections.clone(),
            after: outcome.after,
        };
        self.selections = transaction.after.clone();
        self.history.record(transaction, kind, now_ms);
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(group) = self.history.undo() else {
            return false;
        };
        for transaction in group.iter().rev() {
            transaction.revert(&mut self.buffer);
        }
        self.selections = group
            .first()
            .expect("a history group holds at least one transaction")
            .before
            .clone();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(group) = self.history.redo() else {
            return false;
        };
        for transaction in &group {
            transaction.reapply(&mut self.buffer);
        }
        self.selections = group
            .last()
            .expect("a history group holds at least one transaction")
            .after
            .clone();
        true
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn find_all(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchMatch>, SearchError> {
        search::find_all(&self.buffer, query, options)
    }

    /// Replaces every match as one undo step and returns how many replacements were made.
    pub fn replace_all(
        &mut self,
        query: &str,
        replacement: &str,
        options: SearchOptions,
        now_ms: u64,
    ) -> Result<usize, SearchError> {
        let replacements = search::replacements(&self.buffer, query, replacement, options)?;
        if replacements.is_empty() {
            return Ok(0);
        }
        let mut changes = ChangeSet::default();
        for (range, text) in &replacements {
            changes.replace(range.clone(), text);
        }
        let plans: Vec<(Plan, Plan)> = self
            .selections
            .iter()
            .map(|selection| {
                (
                    Plan::At(selection.anchor, Bias::After),
                    Plan::At(selection.head, Bias::After),
                )
            })
            .collect();
        let Some(outcome) = command::finish(
            &mut self.buffer,
            changes,
            &plans,
            self.selections.primary_index(),
        ) else {
            return Ok(0);
        };
        let transaction = Transaction {
            changes: outcome.changes,
            before: self.selections.clone(),
            after: outcome.after,
        };
        let count = replacements.len();
        self.selections = transaction.after.clone();
        self.history.record(transaction, EditKind::Other, now_ms);
        Ok(count)
    }
}
