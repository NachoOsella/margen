use std::collections::BTreeSet;

use crate::Buffer;
use crate::change::{Bias, Change, ChangeSet, EditSpan, Plan, Transaction};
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
    pending_edit: Option<EditSpan>,
    pending_marker: Option<crate::change::MarkerEdit>,
}

impl Editor {
    pub fn new(source: &str) -> Self {
        Self {
            buffer: Buffer::new(source),
            selections: Selections::caret(0),
            history: History::default(),
            pending_edit: None,
            pending_marker: None,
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
    ///
    /// A selection change starts a new undo group, so typing after a click or a caret move is its
    /// own step.
    pub fn set_selections(&mut self, selections: Selections) {
        let len = self.buffer.len_bytes();
        let items = selections
            .iter()
            .map(|selection| {
                Selection::new(
                    self.buffer.clamp_boundary(selection.anchor.min(len)),
                    self.buffer.clamp_boundary(selection.head.min(len)),
                )
            })
            .collect();
        self.selections = Selections::with_primary(items, selections.primary_index());
        self.history.break_group();
    }

    pub fn set_caret(&mut self, pos: usize) {
        self.set_selections(Selections::caret(pos));
    }

    /// Lines that hold a caret, which the live preview shows as source instead of decorating.
    pub fn active_lines(&self) -> BTreeSet<usize> {
        self.selections
            .iter()
            .map(|selection| self.buffer.byte_to_line(selection.head))
            .collect()
    }

    /// Runs a command atomically. `now_ms` is the caller's monotonic clock in milliseconds; it
    /// groups consecutive typing into one undo step. Returns whether the document changed; a
    /// command that has nothing to do returns `false` and leaves the undo history alone.
    pub fn apply(&mut self, command: Command, now_ms: u64) -> bool {
        let kind = match &command {
            Command::InsertText(_) => EditKind::TypingInsert,
            Command::DeleteBackward | Command::DeleteForward => EditKind::TypingDelete,
            Command::Paste(_) => EditKind::Other,
            Command::Undo => return self.undo(),
            Command::Redo => return self.redo(),
            _ => EditKind::Other,
        };
        let old_lines = self.buffer.line_count();
        let had_pending = self.pending_edit.is_some();
        let Some(outcome) = command::run(&mut self.buffer, &self.selections, command) else {
            return false;
        };
        self.pending_marker = if had_pending { None } else { outcome.marker };
        let span = span_of(&self.buffer, &outcome.changes, old_lines);
        let transaction = Transaction {
            changes: outcome.changes,
            before: self.selections.clone(),
            after: outcome.after,
            span,
        };
        self.selections = transaction.after.clone();
        self.record_edit(span);
        self.history.record(transaction, kind, now_ms);
        true
    }

    pub fn undo(&mut self) -> bool {
        self.pending_marker = None;
        let Some(group) = self.history.undo() else {
            return false;
        };
        let old_lines = self.buffer.line_count();
        for transaction in group.iter().rev() {
            transaction.revert(&mut self.buffer);
        }
        self.selections = group
            .first()
            .expect("a history group holds at least one transaction")
            .before
            .clone();
        let line_delta = self.buffer.line_count() as isize - old_lines as isize;
        let span = span_of_group(&self.buffer, &group, line_delta);
        self.record_edit(span);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.pending_marker = None;
        let Some(group) = self.history.redo() else {
            return false;
        };
        let old_lines = self.buffer.line_count();
        for transaction in &group {
            transaction.reapply(&mut self.buffer);
        }
        self.selections = group
            .last()
            .expect("a history group holds at least one transaction")
            .after
            .clone();
        let line_delta = self.buffer.line_count() as isize - old_lines as isize;
        let span = span_of_group(&self.buffer, &group, line_delta);
        self.record_edit(span);
        true
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Takes the span changed since the last call, for decorators that mirror the text.
    ///
    /// Combining several commands before taking the span widens it to the whole document, which
    /// is correct but rescans more; taking it after each command keeps the invalidation small.
    pub fn take_edit(&mut self) -> Option<EditSpan> {
        self.pending_edit.take()
    }

    /// Takes the marker-only hint from the last Enter, when the edit only relabelled one ordered
    /// list and inserted item lines.
    pub fn take_marker_edit(&mut self) -> Option<crate::change::MarkerEdit> {
        self.pending_marker.take()
    }

    fn record_edit(&mut self, span: EditSpan) {
        self.pending_edit = Some(match self.pending_edit.take() {
            None => span,
            Some(previous) => EditSpan {
                first_line: 0,
                last_line: self.buffer.line_count().saturating_sub(1),
                line_delta: previous.line_delta + span.line_delta,
            },
        });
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
        self.pending_marker = None;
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
        let old_lines = self.buffer.line_count();
        let Some(outcome) = command::finish(
            &mut self.buffer,
            changes,
            &plans,
            self.selections.primary_index(),
        ) else {
            return Ok(0);
        };
        let span = span_of(&self.buffer, &outcome.changes, old_lines);
        let transaction = Transaction {
            changes: outcome.changes,
            before: self.selections.clone(),
            after: outcome.after,
            span,
        };
        let count = replacements.len();
        self.selections = transaction.after.clone();
        self.record_edit(span);
        self.history.record(transaction, EditKind::Other, now_ms);
        Ok(count)
    }
}

/// Lines touched by the inserted text of a transaction, in the buffer after it ran.
fn span_of(buffer: &Buffer, changes: &[Change], old_line_count: usize) -> EditSpan {
    let mut shift: isize = 0;
    let mut first: Option<usize> = None;
    let mut last = 0;
    for change in changes {
        let start = (change.range.start as isize + shift).max(0) as usize;
        let end = start + change.inserted.len();
        first = Some(first.map_or(start, |first| first.min(start)));
        last = last.max(end);
        shift += change.inserted.len() as isize - (change.range.end - change.range.start) as isize;
    }
    let first = first.unwrap_or(0).min(buffer.len_bytes());
    let last = last.min(buffer.len_bytes());
    EditSpan {
        first_line: buffer.byte_to_line(first),
        last_line: buffer.byte_to_line(last),
        line_delta: buffer.line_count() as isize - old_line_count as isize,
    }
}

/// Span for undo or redo, from the per-transaction spans recorded when they were applied.
///
/// The line indices of a transaction's span are in the state after that transaction; the final
/// buffer may differ by the group's total line delta. Widening the union by that delta covers
/// inserted or removed lines without scanning or hashing the whole note.
fn span_of_group(buffer: &Buffer, group: &[Transaction], line_delta: isize) -> EditSpan {
    if group.is_empty() {
        return EditSpan::whole(buffer.line_count());
    }
    let first = group
        .iter()
        .map(|transaction| transaction.span.first_line)
        .min()
        .unwrap_or(0);
    let last = group
        .iter()
        .map(|transaction| transaction.span.last_line)
        .max()
        .unwrap_or(0);
    let spread = line_delta.unsigned_abs();
    EditSpan {
        first_line: first.saturating_sub(spread),
        last_line: last
            .saturating_add(spread)
            .min(buffer.line_count().saturating_sub(1)),
        line_delta,
    }
}
