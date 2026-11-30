use std::ops::Range;

use crate::Buffer;

/// The lines an edit touched, in the text after the edit.
///
/// Decorators use it to reuse the cache above and below an edit instead of hashing the whole
/// note. `line_delta` is the new line count minus the old one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditSpan {
    pub first_line: usize,
    pub last_line: usize,
    pub line_delta: isize,
}

impl EditSpan {
    /// A span that covers every line, for callers that cannot describe a smaller edit.
    pub fn whole(line_count: usize) -> Self {
        Self {
            first_line: 0,
            last_line: line_count.saturating_sub(1),
            line_delta: 0,
        }
    }
}

/// A marker-only edit hint for decorators: the edit shuffled ordered list numbers and inserted
/// item lines, and the rest of each list line is untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerEdit {
    /// First line of the relabelled run in the new buffer.
    pub first_line: usize,
    /// Last line of the relabelled run in the new buffer.
    pub last_line: usize,
    /// New-buffer line indices of inserted item lines, ascending.
    pub inserted: Vec<usize>,
    /// New-buffer line indices of existing lines whose body text changed.
    pub changed: Vec<usize>,
    /// `(line, new marker token end)` for lines whose ordered marker changed width.
    pub widened: Vec<(usize, usize)>,
}

/// One replacement in a transaction, in the coordinates of the text before the transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub range: Range<usize>,
    pub removed: String,
    pub inserted: String,
    /// Selections whose edits this change belongs to. Empty means every selection depends on it.
    pub owners: Vec<usize>,
}

impl Change {
    fn inserted_len(&self) -> usize {
        self.inserted.len()
    }
}

/// Where a caret should land relative to the text inserted at its own offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bias {
    /// Before the text inserted at the position.
    Start,
    /// After the text inserted at the position.
    After,
}

/// How a caret follows a transaction. Positions are in pre-transaction byte coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Map the position through the changes; a caret at an insertion picks a side.
    At(usize, Bias),
    /// Put the caret `offset` bytes into the text inserted at `pos`.
    Inside(usize, usize),
}

impl Plan {
    pub(crate) fn resolve(self, mapping: &Mapping) -> usize {
        match self {
            Plan::At(pos, bias) => mapping.map(pos, bias),
            Plan::Inside(pos, offset) => mapping.map(pos, Bias::Start) + offset,
        }
    }
}

/// Changes gathered by a command, before they touch the buffer.
/// Changes above this count are applied by rebuilding the text once instead of one rope edit at a
/// time.
const BULK_THRESHOLD: usize = 64;

#[derive(Default)]
pub(crate) struct ChangeSet {
    changes: Vec<Change>,
}

impl ChangeSet {
    /// An edit shared by every selection, such as a line-level renumber or indent.
    pub fn insert(&mut self, at: usize, text: &str) {
        self.replace(at..at, text);
    }

    /// An edit shared by every selection, such as a line-level renumber or indent.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        self.push(range, text.to_string(), Vec::new());
    }

    /// A shared edit that already owns its text, avoiding a second copy for bulk renumbering.
    pub fn replace_owned(&mut self, range: Range<usize>, text: String) {
        self.push(range, text, Vec::new());
    }

    /// An edit produced for one selection. If conflict resolution drops it, its caret plan is
    /// dropped too instead of mapping through an unrelated edit.
    pub fn insert_for(&mut self, owner: usize, at: usize, text: &str) {
        self.replace_for(owner, at..at, text);
    }

    /// An edit produced for one selection.
    pub fn replace_for(&mut self, owner: usize, range: Range<usize>, text: &str) {
        self.push(range, text.to_string(), vec![owner]);
    }

    fn push(&mut self, range: Range<usize>, text: String, owners: Vec<usize>) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        self.changes.push(Change {
            range,
            removed: String::new(),
            inserted: text,
            owners,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Whether any gathered edit overlaps `range`.
    pub fn has_edit_in(&self, range: &Range<usize>) -> bool {
        self.changes
            .iter()
            .any(|change| change.range.start < range.end && change.range.end > range.start)
    }

    /// Applies every change, highest offset first, and returns how the old text maps to the new.
    pub fn apply(mut self, buffer: &mut Buffer) -> Mapping {
        if !self.changes.windows(2).all(|pair| {
            pair[0].range.start < pair[1].range.start
                || (pair[0].range.start == pair[1].range.start
                    && pair[0].range.end <= pair[1].range.end)
        }) {
            self.changes
                .sort_by_key(|change| (change.range.start, change.range.end));
        }
        let mut seen = Vec::new();
        for change in &self.changes {
            mark_owners(&mut seen, &change.owners);
        }
        self.changes = resolve(std::mem::take(&mut self.changes));
        let mut survived = Vec::new();
        for change in &self.changes {
            mark_owners(&mut survived, &change.owners);
        }
        debug_assert!(
            self.changes
                .windows(2)
                .all(|pair| pair[0].range.end <= pair[1].range.start),
            "changes overlap after resolving them: {:?}",
            self.changes
        );
        if self.changes.len() > BULK_THRESHOLD {
            return self.apply_bulk(buffer, seen, survived);
        }
        for change in self.changes.iter_mut().rev() {
            change.removed = buffer.replace(change.range.clone(), &change.inserted);
        }
        Mapping {
            changes: self.changes,
            seen,
            survived,
        }
    }

    /// Rebuilds the text once for commands that produce thousands of edits, such as replace-all.
    ///
    /// Per-change rope edits dominate the runtime at that size; one pass over the text is linear
    /// and still fills every change's removed text so undo stays exact.
    fn apply_bulk(mut self, buffer: &mut Buffer, seen: Vec<bool>, survived: Vec<bool>) -> Mapping {
        let old = buffer.text();
        let mut new_text = String::with_capacity(old.len());
        let mut cursor = 0;
        for change in &mut self.changes {
            new_text.push_str(&old[cursor..change.range.start]);
            change.removed = old[change.range.start..change.range.end].to_string();
            new_text.push_str(&change.inserted);
            cursor = change.range.end;
        }
        new_text.push_str(&old[cursor..]);
        buffer.replace(0..old.len(), &new_text);
        Mapping {
            changes: self.changes,
            seen,
            survived,
        }
    }
}

/// Keeps at most one edit per range.
///
/// Multi-caret commands can produce overlapping edits, for example word-backspace with carets in
/// the same word. Overlapping deletions are unioned into one range; any other overlap keeps the
/// edit that starts first, because applying both would be ambiguous. This runs in release too, so
/// a command can never panic or delete the wrong text because two edits collided.
fn resolve(changes: Vec<Change>) -> Vec<Change> {
    let mut resolved: Vec<Change> = Vec::with_capacity(changes.len());
    for change in changes {
        let Some(last) = resolved.last_mut() else {
            resolved.push(change);
            continue;
        };
        if last.range == change.range {
            if last.inserted == change.inserted {
                merge_owners(last, &change);
            }
            // Otherwise two edits replace the same text differently: keep the first and drop the
            // conflicting one, so its owners do not count as surviving.
            continue;
        }
        if change.range.start < last.range.end {
            if last.inserted.is_empty() && change.inserted.is_empty() {
                last.range.end = last.range.end.max(change.range.end);
                merge_owners(last, &change);
            }
            continue;
        }
        resolved.push(change);
    }
    resolved
}

fn merge_owners(last: &mut Change, change: &Change) {
    for &owner in &change.owners {
        if !last.owners.contains(&owner) {
            last.owners.push(owner);
        }
    }
}

fn mark_owners(flags: &mut Vec<bool>, owners: &[usize]) {
    for &owner in owners {
        if flags.len() <= owner {
            flags.resize(owner + 1, false);
        }
        flags[owner] = true;
    }
}

/// The changes of an applied transaction, with their removed text filled in.
#[derive(Clone, Debug)]
pub(crate) struct Mapping {
    changes: Vec<Change>,
    seen: Vec<bool>,
    survived: Vec<bool>,
}

impl Mapping {
    /// Which selection's caret plans still make sense after conflict resolution.
    ///
    /// A selection with no edit (for example one caret with nothing to delete) keeps its plan. A
    /// selection whose only edits were dropped by a conflict loses it.
    pub fn surviving(&self, count: usize) -> Vec<bool> {
        (0..count)
            .map(|index| {
                let seen = self.seen.get(index).copied().unwrap_or(false);
                let survived = self.survived.get(index).copied().unwrap_or(false);
                !seen || survived
            })
            .collect()
    }

    pub fn map(&self, pos: usize, bias: Bias) -> usize {
        let mut shift: isize = 0;
        for change in &self.changes {
            let start = change.range.start;
            let end = change.range.end;
            let inserted = change.inserted_len() as isize;
            if pos < start {
                break;
            }
            if start == end {
                if pos == start {
                    return (start as isize + shift + if bias == Bias::After { inserted } else { 0 })
                        as usize;
                }
                shift += inserted;
                continue;
            }
            if pos >= end {
                shift += inserted - (end - start) as isize;
                continue;
            }
            // Inside the replaced range: collapse to its start or past its new text.
            return (start as isize + shift + if bias == Bias::After { inserted } else { 0 })
                as usize;
        }
        (pos as isize + shift) as usize
    }

    pub fn into_changes(self) -> Vec<Change> {
        self.changes
    }
}

/// One undoable step. A group can hold several transactions when consecutive typing is coalesced.
#[derive(Clone, Debug)]
pub(crate) struct Transaction {
    pub changes: Vec<Change>,
    pub before: crate::Selections,
    pub after: crate::Selections,
    /// Lines the transaction touched after it ran. Undo and redo widen this by their line delta.
    pub span: EditSpan,
}

impl Transaction {
    pub fn revert(&self, buffer: &mut Buffer) {
        // Ascending: once the changes below are back to their original length, each change's
        // inserted text sits at its original start again.
        for change in &self.changes {
            buffer.replace(
                change.range.start..change.range.start + change.inserted_len(),
                &change.removed,
            );
        }
    }

    pub fn reapply(&self, buffer: &mut Buffer) {
        for change in self.changes.iter().rev() {
            buffer.replace(change.range.clone(), &change.inserted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Bias, ChangeSet, Plan};
    use crate::Buffer;

    #[test]
    fn mapping_accounts_for_insertions_before_and_after() {
        let mut buffer = Buffer::new("abcdef");
        let mut changes = ChangeSet::default();
        changes.insert(2, "XY");
        changes.replace(4..5, "");
        let mapping = changes.apply(&mut buffer);
        assert_eq!(buffer.text(), "abXYcdf");
        assert_eq!(mapping.map(0, Bias::After), 0);
        assert_eq!(mapping.map(2, Bias::Start), 2);
        assert_eq!(mapping.map(2, Bias::After), 4);
        assert_eq!(mapping.map(3, Bias::After), 5);
        assert_eq!(mapping.map(4, Bias::After), 6);
        assert_eq!(mapping.map(5, Bias::After), 6);
        assert_eq!(mapping.map(6, Bias::After), 7);
        assert_eq!(Plan::Inside(2, 1).resolve(&mapping), 3);
    }

    #[test]
    fn identical_changes_are_kept_once() {
        let mut buffer = Buffer::new("abc");
        let mut changes = ChangeSet::default();
        changes.replace(0..3, "");
        changes.replace(0..3, "");
        assert_eq!(changes.apply(&mut buffer).into_changes().len(), 1);
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn overlapping_deletes_are_unioned_without_panicking() {
        let mut buffer = Buffer::new("hello");
        let mut changes = ChangeSet::default();
        changes.replace(0..2, "");
        changes.replace(0..4, "");
        let mapping = changes.apply(&mut buffer);
        assert_eq!(buffer.text(), "o");
        assert_eq!(mapping.into_changes().len(), 1);
    }

    #[test]
    fn conflicting_edits_keep_the_one_that_starts_first() {
        let mut buffer = Buffer::new("hello");
        let mut changes = ChangeSet::default();
        changes.replace(0..2, "");
        changes.replace(1..4, "X");
        changes.apply(&mut buffer);
        assert_eq!(buffer.text(), "llo");
    }

    #[test]
    fn multibyte_replacement_uses_byte_ranges() {
        let mut buffer = Buffer::new("añb");
        let mut changes = ChangeSet::default();
        changes.replace(1..3, "n");
        changes.apply(&mut buffer);
        assert_eq!(buffer.text(), "anb");
    }
}
