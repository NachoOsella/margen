//! Persistence for approved AI flashcards: the vault-wide `AI Flashcards.md`, or the note each
//! card came from.

#![cfg_attr(
    not(test),
    allow(dead_code, reason = "helpers shared with the panel (Wave 2B)")
)]

use std::collections::BTreeMap;
use std::fmt::Write;

use core_vault::{Storage, VaultError, VaultPath};
use core_workspace::{Workspace, note_link};

use super::shell::appended_block;
use super::strings::Label;
use crate::State;

pub(crate) const PATH: &str = "AI Flashcards.md";
const MARKER: &str = "<!-- margen:ai-flashcards -->";
const TAG: &str = "#flashcards";

pub(crate) type CardSections = BTreeMap<VaultPath, Vec<String>>;

pub enum SaveError {
    Occupied,
    Storage(String),
}

impl SaveError {
    pub fn message(self) -> String {
        match self {
            Self::Occupied => Label::CardsFileTaken.text().to_owned(),
            Self::Storage(message) => message,
        }
    }
}

pub(crate) async fn append(
    workspace: &mut Workspace<impl Storage>,
    sections: CardSections,
) -> Result<VaultPath, SaveError> {
    let path = VaultPath::new(PATH).expect("valid central flashcards path");
    let previous = match workspace.storage().read_to_string(&path).await {
        Ok(source) if source.lines().any(|line| line == MARKER) => Some(source),
        Ok(_) => return Err(SaveError::Occupied),
        Err(VaultError::NotFound { .. }) => None,
        Err(error) => return Err(SaveError::Storage(error.to_string())),
    };
    let initial = format!("{TAG}\n\n{MARKER}\n");
    let mut updated = previous.clone().unwrap_or(initial);
    for (source, cards) in sections {
        let link = note_link(workspace.index(), &path, &source);
        let mut section = format!("## {link}\n");
        for card in cards {
            write!(section, "\n{card}\n").expect("writing to a String never fails");
        }
        updated.push_str(&appended_block(&updated, &section));
    }
    workspace
        .write_note_if(&path, previous.as_deref(), &updated)
        .await
        .map_err(|error| SaveError::Storage(error.to_string()))?;
    Ok(path)
}

/// Appends `cards` to a note on disk if it still holds what was read, for the
/// [`FlashcardTarget::CurrentNote`](core_config::FlashcardTarget) destination.
pub(crate) async fn append_to_note_file(
    workspace: &mut Workspace<impl Storage>,
    path: &VaultPath,
    cards: &[String],
) -> Result<(), String> {
    let previous = workspace
        .storage()
        .read_to_string(path)
        .await
        .map_err(|error| error.to_string())?;
    let updated = append_cards_to_note(&previous, cards);
    workspace
        .write_note_if(path, Some(&previous), &updated)
        .await
        .map_err(|error| error.to_string())
}

/// Whether the note is already a flashcard deck: tagged `#flashcards` or a nested tag, in the
/// body or the frontmatter.
pub fn has_flashcards_tag(source: &str) -> bool {
    let note = core_index::Note::build(
        VaultPath::new("Note.md").expect("fixed relative Markdown path"),
        source,
    );
    note.tags.iter().any(|tag| {
        let tag = core_index::canonical_tag(tag.trim_start_matches('#'));
        tag == "flashcards" || tag.starts_with("flashcards/")
    })
}

/// The block to append after `existing` (body or whole note) so it holds `cards`: one blank line,
/// `#flashcards` when the note lacks the tag, then each card separated by a blank line. Existing
/// text, frontmatter included, is never touched.
pub fn cards_block(existing: &str, cards: &[String]) -> String {
    let cards: Vec<&str> = cards
        .iter()
        .map(|card| card.trim_matches('\n'))
        .filter(|card| !card.trim().is_empty())
        .collect();
    if cards.is_empty() {
        return String::new();
    }
    let mut block = String::new();
    if !has_flashcards_tag(existing) {
        block.push_str(TAG);
        block.push_str("\n\n");
    }
    block.push_str(&cards.join("\n\n"));
    appended_block(existing, &block)
}

/// `existing` with the validated card Markdown blocks appended, adding `#flashcards` when the note
/// is not a deck yet.
pub fn append_cards_to_note(existing: &str, cards: &[String]) -> String {
    let mut updated = existing.to_owned();
    updated.push_str(&cards_block(existing, cards));
    updated
}

impl State {
    /// Saves the selected proposals where `[ai].flashcard_target` says. Kept for the panel's
    /// Save button.
    pub(super) fn ai_save_selected_cards(&mut self) {
        self.ai_save_proposals();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards() -> Vec<String> {
        vec![
            "Mutex :: A lock".to_owned(),
            "What is TCP?\n?\nA protocol\n".to_owned(),
        ]
    }

    #[test]
    fn appending_tags_a_note_without_the_flashcards_tag() {
        let updated = append_cards_to_note("# Net\n\nBody.", &cards());
        assert_eq!(
            updated,
            "# Net\n\nBody.\n\n#flashcards\n\nMutex :: A lock\n\nWhat is TCP?\n?\nA protocol\n"
        );
        let path = VaultPath::new("Net.md").unwrap();
        assert_eq!(core_study::extract(&updated, &path).len(), 2);
    }

    #[test]
    fn appending_keeps_an_existing_tag_and_the_frontmatter() {
        let with_tag = "#flashcards\n\nOld :: Card\n";
        let updated = append_cards_to_note(with_tag, &cards());
        assert!(updated.starts_with(with_tag));
        assert_eq!(updated.matches("#flashcards").count(), 1);
        let path = VaultPath::new("Deck.md").unwrap();
        assert_eq!(core_study::extract(&updated, &path).len(), 3);

        let frontmatter = "---\ntags: [flashcards/net]\ntitle: Net\n---\n\nBody\n";
        let updated = append_cards_to_note(frontmatter, &cards());
        assert!(updated.starts_with(frontmatter), "frontmatter untouched");
        assert!(!updated.contains("#flashcards"), "the YAML tag counts");

        let untagged_frontmatter = "---\ntitle: Net\n---\nBody";
        let updated = append_cards_to_note(untagged_frontmatter, &cards());
        assert!(updated.starts_with(untagged_frontmatter));
        assert!(updated.contains("\n\n#flashcards\n\nMutex :: A lock"));
        let path = VaultPath::new("Net.md").unwrap();
        assert_eq!(core_study::extract(&updated, &path).len(), 2);
    }

    #[test]
    fn appending_nothing_changes_nothing() {
        assert_eq!(append_cards_to_note("Body", &[]), "Body");
        assert_eq!(
            append_cards_to_note("", &["Q :: A".into()]),
            "#flashcards\n\nQ :: A\n"
        );
    }
}
