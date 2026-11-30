//! Flashcards written in Markdown: find the cards a note holds and give each one a stable id.
//!
//! The syntax matches Obsidian's Spaced Repetition plugin:
//!
//! - `Question :: Answer` on one line.
//! - `Answer ::: Question`, which produces two cards, one in each direction.
//! - Question lines, a line holding only `?`, and the answer up to the next blank line.
//! - `The TCP handshake has ==3== steps`, one card per blank on the line.
//! - A note tagged `#flashcards`, where each heading is a question and its section the answer.
//!   Only heading cards are read from such a note, and a heading without content is not a card.
//!
//! ```
//! use core_study::{CardKind, extract};
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Locks.md").expect("a valid note path");
//! let cards = extract("What is a mutex? :: A mutual exclusion lock\n", &note);
//!
//! assert_eq!(cards.len(), 1);
//! assert_eq!(cards[0].kind, CardKind::Line);
//! assert_eq!(cards[0].front, "What is a mutex?");
//! ```
//!
//! Cards live in the note, so a card line gets a block id such as `^c-3f9a` and the review history
//! can key on it. [`insert_missing_ids`] writes the ids a note lacks without touching anything
//! else, which keeps the id when the card text changes.
//!
//! ```
//! use std::collections::HashSet;
//!
//! use core_study::insert_missing_ids;
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Locks.md").expect("a valid note path");
//! let mut used = HashSet::new();
//! let source = insert_missing_ids("Mutex :: A mutual exclusion lock\n", &note, &mut used);
//!
//! assert!(source.starts_with("Mutex :: A mutual exclusion lock ^c-"));
//! assert_eq!(insert_missing_ids(&source, &note, &mut used), source);
//! ```
//!
//! Code blocks, inline code, formulas, tables and frontmatter never produce cards, and the parser
//! in `core-markdown` decides where they start and end. A card's front and back keep the Markdown of
//! the note, so code, links and formulas render as they do in the editor. The crate does not depend
//! on Rune and builds for `wasm32-unknown-unknown`. Scheduling cards, review logs and exam plans are
//! not part of it yet.

mod card;
mod id;
mod line;
mod markup;
mod scan;

pub use card::{Card, CardKind};

use std::collections::HashSet;

use core_vault::VaultPath;

/// The cards in `source`, in document order.
///
/// A card without an id yet reports `id: None`. Run [`insert_missing_ids`] and extract again to
/// give every card the identity its review history needs.
pub fn extract(source: &str, note: &VaultPath) -> Vec<Card> {
    scan::scan(source, note)
        .into_iter()
        .flat_map(|block| block.cards)
        .collect()
}

/// `source` with an id appended to every card line that lacks one, and no other byte changed.
///
/// The id goes at the end of the line that marks the card: the card's own line, the `?` of a
/// multiline card, or the heading of a heading card. Never on an answer line, which can be a code
/// fence an id would break. Existing ids are kept wherever they are, so editing a card never resets
/// its history, and a note whose cards all have ids is returned unchanged.
///
/// Ids are derived from the note path and the card text and avoid every id in `used`, which is the
/// set of ids the vault already uses. The call adds the ids it writes and the ones it finds to
/// `used`; pass the same set to every note of a vault so two notes never share an id.
///
/// # Example
///
/// ```
/// use std::collections::HashSet;
///
/// use core_study::insert_missing_ids;
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Notes/Locks.md").expect("a valid note path");
/// let mut used = HashSet::new();
/// let source = insert_missing_ids("Mutex :: A lock\n", &note, &mut used);
///
/// assert_eq!(used.len(), 1);
/// assert!(source.starts_with("Mutex :: A lock ^c-"));
/// ```
pub fn insert_missing_ids(source: &str, note: &VaultPath, used: &mut HashSet<String>) -> String {
    let mut edits = Vec::new();
    for block in scan::scan(source, note) {
        match block.id {
            Some(id) => {
                used.insert(id);
            }
            None => {
                let id = id::generate(&block.seed, used);
                used.insert(id.clone());
                edits.push((block.insert_at, format!(" ^{id}")));
            }
        }
    }
    let mut edited = source.to_string();
    edits.sort_by_key(|(offset, _)| *offset);
    for (offset, text) in edits.into_iter().rev() {
        edited.insert_str(offset, &text);
    }
    edited
}
