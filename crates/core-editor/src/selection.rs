use std::ops::Range;

/// A cursor or a range between an anchor and a head.
///
/// `head` is where the caret is; `anchor` is the end that stays put while the selection grows.
/// Both are UTF-8 byte offsets. An empty selection is a caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Lower byte offset of the selection, whichever end the head is.
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// Higher byte offset of the selection.
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    /// Whether the head is before the anchor.
    pub fn reversed(&self) -> bool {
        self.head < self.anchor
    }
}

/// The selections of one editor, in document order, one of them primary.
///
/// Selections are sorted and merged so no two ranges overlap and no two carets sit on the same
/// byte offset. The primary selection follows the cursor the view reports; it is the one commands
/// that only need one position (find, scroll into view) should use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selections {
    items: Vec<Selection>,
    primary: usize,
}

impl Selections {
    /// A single caret at `pos`.
    pub fn caret(pos: usize) -> Self {
        Self::new(vec![Selection::caret(pos)])
    }

    /// Selections in the given order; the first one becomes primary. Panics when empty.
    pub fn new(items: Vec<Selection>) -> Self {
        Self::tagged(
            items
                .into_iter()
                .map(|selection| (selection, false))
                .collect(),
            None,
        )
    }

    /// Selections in the given order with `primary` as the primary index. Panics when empty.
    pub fn with_primary(items: Vec<Selection>, primary: usize) -> Self {
        assert!(
            primary < items.len(),
            "primary selection {primary} is out of range"
        );
        let primary = Some(primary);
        Self::tagged(
            items
                .into_iter()
                .enumerate()
                .map(|(index, selection)| (selection, primary == Some(index)))
                .collect(),
            primary,
        )
    }

    fn tagged(mut tagged: Vec<(Selection, bool)>, mut primary: Option<usize>) -> Self {
        assert!(!tagged.is_empty(), "an editor needs at least one selection");
        if primary.is_none() {
            primary = Some(0);
        }
        let primary_tagged = primary.unwrap_or(0);
        tagged[primary_tagged].1 = true;

        tagged.sort_by_key(|(selection, _)| (selection.start(), selection.end()));
        let mut items: Vec<Selection> = Vec::with_capacity(tagged.len());
        let mut primary_index = 0;
        for (selection, is_primary) in tagged {
            if let Some(last) = items.last_mut() {
                let touching = selection.start() <= last.end();
                if touching {
                    last.anchor = last.start().min(selection.start());
                    last.head = last.end().max(selection.end());
                    if is_primary {
                        primary_index = items.len() - 1;
                    }
                    continue;
                }
            }
            if is_primary {
                primary_index = items.len();
            }
            items.push(selection);
        }
        Self {
            items,
            primary: primary_index,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn primary(&self) -> &Selection {
        &self.items[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    pub fn get(&self, index: usize) -> Option<&Selection> {
        self.items.get(index)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Selection> {
        self.items.iter()
    }

    pub fn to_vec(&self) -> Vec<Selection> {
        self.items.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection, Selections};

    #[test]
    fn reversed_selection_reports_its_sorted_range() {
        let selection = Selection::new(9, 4);
        assert_eq!(selection.start(), 4);
        assert_eq!(selection.end(), 9);
        assert!(selection.reversed());
        assert_eq!(selection.range(), 4..9);
    }

    #[test]
    fn selections_sort_and_merge_overlaps() {
        let selections = Selections::new(vec![
            Selection::new(5, 8),
            Selection::caret(1),
            Selection::new(7, 10),
        ]);
        assert_eq!(
            selections.to_vec(),
            vec![Selection::caret(1), Selection::new(5, 10)]
        );
    }

    #[test]
    fn touching_selections_merge_without_duplicating_a_edit() {
        let selections = Selections::new(vec![Selection::caret(4), Selection::caret(7)]);
        assert_eq!(selections.len(), 2);
        let touching = Selections::new(vec![Selection::new(0, 4), Selection::caret(4)]);
        assert_eq!(touching.to_vec(), vec![Selection::new(0, 4)]);
    }

    #[test]
    fn primary_follows_its_selection_through_sorting_and_merging() {
        let selections = Selections::with_primary(
            vec![
                Selection::new(9, 12),
                Selection::caret(1),
                Selection::new(11, 14),
            ],
            0,
        );
        assert_eq!(selections.primary_index(), 1);
        assert_eq!(*selections.primary(), Selection::new(9, 14));

        let selections = Selections::with_primary(
            vec![
                Selection::caret(9),
                Selection::caret(1),
                Selection::caret(5),
            ],
            1,
        );
        assert_eq!(*selections.primary(), Selection::caret(1));
    }
}
