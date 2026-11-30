//! Flashcards written in Markdown: find the cards a note holds and give each one a stable id.
//!
//! Card detection matches Obsidian's Spaced Repetition plugin: a note holds cards only when it is
//! tagged `#flashcards` or a nested tag such as `#flashcards/biology`. The formats are:
//!
//! - `Question :: Answer` on one line.
//! - `Answer ::: Question`, which produces two cards, one in each direction.
//! - Question lines, a line holding only `?`, and the answer up to the next blank line. A reversed
//!   multiline card (`??`) is not supported.
//! - `The TCP handshake has ==3== steps`, one card per blank on the line.
//! - Heading cards, a Margen extension behind `#flashcards/headings`: each heading is a question
//!   and its section the answer. They add to the explicit cards instead of replacing them.
//!
//! ```
//! use core_study::{CardKind, extract};
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Locks.md").expect("a valid note path");
//! let source = "#flashcards\n\nWhat is a mutex? :: A mutual exclusion lock\n";
//! let cards = extract(source, &note);
//!
//! assert_eq!(cards.len(), 1);
//! assert_eq!(cards[0].kind, CardKind::Line);
//! assert_eq!(cards[0].front, "What is a mutex?");
//! ```
//!
//! Cards live in the note, so a card gets a block id such as `^c-3f9a` and the review history can
//! key on it. [`insert_missing_ids`] writes the ids a note lacks without touching anything else,
//! which keeps the id when the card text changes.
//!
//! ```
//! use std::collections::HashSet;
//!
//! use core_study::insert_missing_ids;
//! use core_vault::VaultPath;
//!
//! let note = VaultPath::new("Notes/Locks.md").expect("a valid note path");
//! let mut used = HashSet::new();
//! let update = insert_missing_ids("#flashcards\n\nMutex :: A mutual exclusion lock\n", &note, &mut used);
//!
//! assert!(update.source.contains("Mutex :: A mutual exclusion lock ^c-"));
//! assert!(update.duplicates.is_empty());
//! ```
//!
//! Code blocks, inline code, formulas, tables and frontmatter never produce cards, and the parser
//! in `core-markdown` reports where they are. A card's front and back keep the Markdown of the
//! note, so code, links and formulas render as they do in the editor. The crate does not depend on
//! Rune and builds for `wasm32-unknown-unknown`. Scheduling cards, review logs and exam plans are
//! not part of it yet.

mod blocks;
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
        .blocks
        .into_iter()
        .flat_map(|block| block.cards)
        .collect()
}

/// The result of [`insert_missing_ids`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdUpdate {
    /// The note, with an id on every card and no other byte changed.
    pub source: String,
    /// Ids that more than one card claims: written on several lines of this note, or already in
    /// the caller's set. They are reported and never shared: the first card keeps the id and the
    /// duplicate is left out of the extraction until the note is fixed.
    pub duplicates: Vec<String>,
}

/// `source` with an id written on every card that lacks one, and no other byte changed.
///
/// The id goes where the note can hold one safely: at the end of the card's line, or on a line of
/// its own when the line ends in a hard break or is a heading, when a multiline answer ends in a
/// code fence, table or list, and always for heading cards. After an answer that ends in one of
/// those blocks the id line follows a blank line, because a table row or a list item would absorb
/// it. The `?` of a multiline card is a marker and never carries an id, and no id is written inside
/// code or a formula.
///
/// Ids already on the note are kept wherever a card can read them, so editing a card never resets
/// its history. Ids are read only from text the parse does not report as code, a formula or
/// frontmatter, and a card whose lines cross a code span that wraps lines is left out rather than
/// risk an id inside the code. All existing ids are reserved before any new id is chosen, together
/// with the ids in `used`, which holds the ids of the rest of the vault; pass the same set to every
/// note so two notes never share an id. A note whose cards all have ids is returned unchanged.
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
/// let update = insert_missing_ids("#flashcards\n\nMutex :: A lock\n", &note, &mut used);
///
/// assert_eq!(used.len(), 1);
/// assert!(update.source.contains("Mutex :: A lock ^c-"));
/// assert!(update.duplicates.is_empty());
/// ```
pub fn insert_missing_ids(source: &str, note: &VaultPath, used: &mut HashSet<String>) -> IdUpdate {
    let scan = scan::scan(source, note);
    let mut duplicates: Vec<String> = scan.duplicates.clone();
    let mut seen: HashSet<&str> = HashSet::new();
    for id in &scan.ids {
        let repeated = used.contains(id.as_str()) || !seen.insert(id.as_str());
        if repeated && !duplicates.contains(id) {
            duplicates.push(id.clone());
        }
    }
    for id in &scan.ids {
        used.insert(id.clone());
    }

    let mut edits = Vec::new();
    for block in scan.blocks {
        match block.id {
            Some(id) => {
                used.insert(id);
            }
            None => {
                let id = id::generate(&block.seed, used);
                used.insert(id.clone());
                edits.push((block.insert, id));
            }
        }
    }
    let mut edited = source.to_string();
    edits.sort_by_key(|(insert, _)| insert.offset);
    for (insert, id) in edits.into_iter().rev() {
        edited.insert_str(
            insert.offset,
            &format!("{}^{id}{}", insert.before, insert.after),
        );
    }
    IdUpdate {
        source: edited,
        duplicates,
    }
}
