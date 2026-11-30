//! The cards a note contains.

use std::ops::Range;

use core_vault::VaultPath;

/// The syntax a card came from. It mirrors the formats the study guide lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardKind {
    /// `Question :: Answer` on one line.
    Line,
    /// One direction of `Answer ::: Question`, which produces two cards.
    Reversed,
    /// Question lines, a line with `?`, then the answer up to the next blank line.
    Multiline,
    /// An `==answer==` blank. A line with several blanks produces one card per blank.
    Cloze,
    /// A heading in a note tagged `#flashcards`, whose section is the answer.
    Heading,
}

/// One reviewable card, with the Markdown its note holds.
///
/// The front and back keep Markdown as written, so code, links and formulas in a card render the
/// same way they do in the note. Only the syntax markers are removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The block id written on the card's last line, without `^`. `None` until
    /// [`insert_missing_ids`](crate::insert_missing_ids) appends one.
    pub id: Option<String>,
    /// Vault-relative path of the note the card lives in.
    pub note: VaultPath,
    pub kind: CardKind,
    /// The Markdown shown before the answer is revealed.
    pub front: String,
    /// The Markdown shown as the answer.
    pub back: String,
    /// Zero-based range of the lines the card covers: the question and answer lines of a multiline
    /// card, the heading and its section of a heading card, one line for the other kinds.
    pub lines: Range<usize>,
    /// Zero-based index of the blank a cloze card hides, among the blanks on its line.
    pub cloze: Option<usize>,
    /// `true` for the card that asks the second side of a `:::` line.
    pub reversed: bool,
}

impl Card {
    /// Identity of the review history, or `None` while the card has no id.
    ///
    /// Cards that share a line share its id, so the key adds what tells them apart:
    /// `c-3f9a` for a plain card, `c-3f9a#1` for the second blank of a cloze line, and
    /// `c-3f9a#rev` for the back-to-front direction of a reversed card. Editing a card's text keeps
    /// the id and therefore the key.
    ///
    /// A blank is identified by its position on the line, so adding a blank before an existing one
    /// moves the later keys and their history. Line, multiline, heading and reversed cards do not
    /// have that limit: their identity only depends on the block id.
    pub fn key(&self) -> Option<String> {
        let id = self.id.as_ref()?;
        let mut key = id.clone();
        if let Some(index) = self.cloze {
            key.push_str(&format!("#{index}"));
        }
        if self.reversed {
            key.push_str("#rev");
        }
        Some(key)
    }
}
