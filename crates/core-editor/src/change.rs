use std::ops::Range;

use crate::Buffer;

/// One replacement in a transaction, in the coordinates of the text before the transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub range: Range<usize>,
    pub removed: String,
    pub inserted: String,
}

impl Change {
    fn inserted_len(&self) -> usize {
        self.inserted.chars().count()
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

/// How a caret follows a transaction. Positions are in pre-transaction coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Map the position through the changes; a caret at an insertion picks a side.
    At(usize, Bias),
    /// Put the caret `offset` characters into the text inserted at `pos`.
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
#[derive(Default)]
pub(crate) struct ChangeSet {
    changes: Vec<Change>,
}

impl ChangeSet {
    pub fn insert(&mut self, at: usize, text: &str) {
        self.replace(at..at, text);
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        let duplicate = self
            .changes
            .iter()
            .any(|change| change.range == range && change.inserted == text);
        if duplicate {
            return;
        }
        self.changes.push(Change {
            range,
            removed: String::new(),
            inserted: text.to_string(),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Applies every change, highest offset first, and returns how the old text maps to the new.
    pub fn apply(mut self, buffer: &mut Buffer) -> Mapping {
        self.changes
            .sort_by_key(|change| (change.range.start, change.range.end));
        self.changes
            .dedup_by(|a, b| a.range == b.range && a.inserted == b.inserted);
        debug_assert!(
            self.changes
                .windows(2)
                .all(|pair| pair[0].range.end <= pair[1].range.start),
            "command changes overlap: {:?}",
            self.changes
        );
        for change in self.changes.iter_mut().rev() {
            change.removed = buffer.replace(change.range.clone(), &change.inserted);
        }
        Mapping {
            changes: self.changes,
        }
    }
}

/// The changes of an applied transaction, with their removed text filled in.
#[derive(Clone, Debug)]
pub(crate) struct Mapping {
    changes: Vec<Change>,
}

impl Mapping {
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
}
