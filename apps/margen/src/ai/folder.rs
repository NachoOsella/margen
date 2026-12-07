//! Folder flashcard context derived from the vault snapshot at confirmation time.
//!
//! A request covers a folder, the whole vault (`""`) or every note carrying a `#tag`. The panel's
//! folder field accepts the same three forms; [`filter_folders`] feeds its autocomplete.

#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the folder picker is drawn by the panel (Wave 2B)"
    )
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use core_ai::DEFAULT_CONTEXT_BUDGET;
use core_config::Language;
use core_index::{Index, Note};
use core_vault::VaultPath;
use rune::{TextEdit, Tx};

use super::AiEffect;
use super::mentions::{fuzzy_score, notes_with_tag};
use super::shell::Notice;
use super::strings::Label;
use crate::State;

/// The most folder or tag suggestions the picker shows.
pub const MAX_FOLDER_SUGGESTIONS: usize = 8;

pub(crate) struct FolderDraft {
    pub path: TextEdit,
    pub instructions: TextEdit,
}

impl FolderDraft {
    pub fn focus_key(&self) -> &'static str {
        if self.path.text.is_empty() {
            "ai:folder-path"
        } else {
            "ai:folder-instructions"
        }
    }
}

/// Which notes a folder request reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderScope {
    /// Every note in the vault.
    Root,
    /// Notes under a folder, nested folders included.
    Folder(VaultPath),
    /// Notes carrying a tag (without `#`) or a tag nested under it.
    Tag(String),
}

impl FolderScope {
    /// Reads the folder field: empty or `/` for the vault, `#tag` for a tag, otherwise a folder.
    /// `is_folder` confirms the folder exists. Returns `None` for an unknown folder or a tag no
    /// note carries.
    pub fn parse(input: &str, index: &Index, is_folder: impl Fn(&str) -> bool) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() || trimmed == "/" {
            return Some(Self::Root);
        }
        if let Some(tag) = trimmed.strip_prefix('#') {
            let tag = tag.trim();
            return (!notes_with_tag(index, tag).is_empty()).then(|| Self::Tag(tag.to_owned()));
        }
        [input, trimmed, trimmed.trim_matches('/')]
            .into_iter()
            .filter_map(|text| VaultPath::new(text).ok())
            .find(|folder| is_folder(folder.as_str()))
            .map(Self::Folder)
    }

    /// The label for progress and audit: `/`, `Folder/` or `#tag`.
    pub fn label(&self) -> String {
        match self {
            Self::Root => "/".to_owned(),
            Self::Folder(folder) => format!("{folder}/"),
            Self::Tag(tag) => format!("#{tag}"),
        }
    }

    pub fn includes_path(&self, path: &str, index: &Index) -> bool {
        if path == super::cards::PATH {
            // Never make cards from the cards the assistant already saved.
            return false;
        }
        match self {
            Self::Root => true,
            Self::Folder(folder) => under_folder(path, folder),
            Self::Tag(tag) => VaultPath::new(path)
                .ok()
                .and_then(|path| index.note(&path).cloned())
                .is_some_and(|note| has_tag(&note, tag)),
        }
    }
}

fn has_tag(note: &Note, tag: &str) -> bool {
    let wanted = core_index::canonical_tag(tag.trim_start_matches('#'));
    let nested = format!("{wanted}/");
    note.tags.iter().any(|tag| {
        let tag = core_index::canonical_tag(tag.trim_start_matches('#'));
        tag == wanted || tag.starts_with(&nested)
    })
}

pub struct FolderRequest {
    pub vault_root: PathBuf,
    pub scope: FolderScope,
    pub model: String,
    pub language: Language,
    pub instructions: String,
    pub index: Arc<Index>,
    pub dirty: HashMap<String, String>,
}

fn under_folder(path: &str, folder: &VaultPath) -> bool {
    path.strip_prefix(folder.as_str())
        .is_some_and(|rest| rest.starts_with('/'))
}

impl FolderRequest {
    fn included(&self) -> impl Iterator<Item = &Note> + '_ {
        self.index.notes().filter(|note| match &self.scope {
            FolderScope::Tag(tag) => note.path.as_str() != super::cards::PATH && has_tag(note, tag),
            scope => scope.includes_path(note.path.as_str(), &self.index),
        })
    }

    /// The live source of every included note: the unsaved buffer when there is one.
    pub fn notes(&self) -> Vec<(VaultPath, String)> {
        self.included()
            .map(|note| {
                let source = self
                    .dirty
                    .get(note.path.as_str())
                    .cloned()
                    .unwrap_or_else(|| note.source().to_owned());
                (note.path.clone(), source)
            })
            .collect()
    }

    // Each batch uses one note, so the app knows the source without asking the model to name it.
    pub fn batches(&self) -> impl Iterator<Item = (&VaultPath, String)> + '_ {
        self.included().flat_map(|note| {
            let mut remaining = self
                .dirty
                .get(note.path.as_str())
                .map_or_else(|| note.source(), String::as_str);
            let label: String = note
                .path
                .as_str()
                .chars()
                .take(DEFAULT_CONTEXT_BUDGET / 2)
                .collect();
            let header = format!("Note: {label}\n\n");
            let budget = DEFAULT_CONTEXT_BUDGET - header.chars().count();
            std::iter::from_fn(move || {
                if remaining.trim().is_empty() {
                    return None;
                }
                let end =
                    remaining
                        .char_indices()
                        .nth(budget)
                        .map_or(remaining.len(), |(end, _)| {
                            remaining[..end]
                                .rfind('\n')
                                .map(|newline| newline + 1)
                                .filter(|&newline| newline >= end / 2)
                                .unwrap_or(end)
                        });
                let (chunk, rest) = remaining.split_at(end);
                remaining = rest;
                Some((&note.path, format!("{header}{chunk}")))
            })
        })
    }
}

/// `""` for the vault root, then every folder that holds a note, sorted.
pub fn available_folders(index: &Index) -> Vec<String> {
    let mut folders = BTreeSet::new();
    for path in index.paths() {
        let mut folder = path.as_str();
        while let Some((parent, _)) = folder.rsplit_once('/') {
            if !folders.insert(parent.to_owned()) {
                break;
            }
            folder = parent;
        }
    }
    std::iter::once(String::new()).chain(folders).collect()
}

/// Folder suggestions for the picker, best first. A query starting with `#` suggests tags
/// (`#tag`) instead. The vault root (`""`) leads an empty query.
pub fn filter_folders(index: &Index, query: &str) -> Vec<String> {
    let query = query.trim();
    if let Some(tag) = query.strip_prefix('#') {
        let tag = tag.to_lowercase();
        let mut ranked: Vec<(u32, usize, String)> = index
            .tags()
            .into_iter()
            .filter_map(|found| {
                fuzzy_score(&found.tag, &tag).map(|score| (score, found.count, found.tag))
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        return ranked
            .into_iter()
            .take(MAX_FOLDER_SUGGESTIONS)
            .map(|(_, _, tag)| format!("#{tag}"))
            .collect();
    }
    let query = query.trim_matches('/').to_lowercase();
    let mut ranked: Vec<(u32, String)> = available_folders(index)
        .into_iter()
        .filter_map(|folder| {
            if folder.is_empty() {
                return query.is_empty().then_some((u32::MAX, folder));
            }
            fuzzy_score(&folder, &query).map(|score| (score, folder))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked
        .into_iter()
        .take(MAX_FOLDER_SUGGESTIONS)
        .map(|(_, folder)| folder)
        .collect()
}

/// The flashcards already in each note, as their Markdown lines, keyed by note path. Notes
/// without cards are left out. The worker uses this to drop duplicate suggestions.
pub fn existing_cards_by_note(notes: &[(VaultPath, String)]) -> BTreeMap<String, Vec<String>> {
    let mut by_note = BTreeMap::new();
    for (path, source) in notes {
        let cards = existing_cards(path, source);
        if !cards.is_empty() {
            by_note.insert(path.as_str().to_owned(), cards);
        }
    }
    by_note
}

/// The Markdown of each card in one note, without block ids. Reversed and multi-blank cards
/// that share lines are listed once.
pub fn existing_cards(path: &VaultPath, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut seen = BTreeSet::new();
    let mut cards = Vec::new();
    for card in core_study::extract(source, path) {
        if !seen.insert((card.lines.start, card.lines.end)) {
            continue;
        }
        let Some(block) = lines.get(card.lines.clone()) else {
            continue;
        };
        let text = block
            .iter()
            .map(|line| strip_block_id(line))
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim().to_owned();
        if !text.is_empty() {
            cards.push(text);
        }
    }
    cards
}

/// `line` without a trailing ` ^block-id`.
fn strip_block_id(line: &str) -> &str {
    let trimmed = line.trim_end();
    match trimmed.rsplit_once(" ^") {
        Some((before, id))
            if !id.is_empty()
                && id
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') =>
        {
            before.trim_end()
        }
        _ => trimmed,
    }
}

impl State {
    pub(crate) fn ai_open_folder_cards(&mut self, folder: &str, tx: &mut Tx) {
        if !self.ai.ui.is_busy() && !self.ai.saving_cards {
            self.ai.folder_draft = Some(FolderDraft {
                path: TextEdit::new(folder.to_owned()),
                instructions: TextEdit::default(),
            });
            self.ai.notice = None;
            self.ai.ui.request_phase = super::RequestPhase::Idle;
            self.ai.ui.folder_progress = None;
            self.ai.ui.folder_failures.clear();
            self.ai.ui.folder_skipped_cards = 0;
        }
        self.open_ai_panel(tx);
    }

    pub(crate) fn ai_generate_folder_cards(&mut self) {
        if !self.ai_ready() || self.ai.ui.is_busy() || self.ai.saving_cards || self.loading {
            return;
        }
        let Some(draft) = &self.ai.folder_draft else {
            return;
        };
        let input = draft.path.text.clone();
        let Some(scope) = FolderScope::parse(&input, &self.index, |path| self.is_folder(path))
        else {
            self.ai.notice = Some(Notice::Error(Label::FolderNotFound.text().to_owned()));
            return;
        };
        let instructions = draft.instructions.text.trim().to_owned();
        let Some(model) = self.ai_model() else {
            return;
        };
        // Prefer the active editor if two panes have unsaved versions of the same note.
        let dirty = self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .map(|tab| &tab.editor)
            .chain(self.active_editor())
            .filter(|editor| {
                editor.dirty
                    && !editor.path.is_empty()
                    && scope.includes_path(&editor.path, &self.index)
            })
            .map(|editor| (editor.path.clone(), editor.source()))
            .collect();
        let input = FolderRequest {
            vault_root: self.vault_root().to_owned(),
            scope,
            model,
            language: self.ai_language(),
            instructions,
            index: Arc::clone(&self.index),
            dirty,
        };
        self.ai.notice = None;
        self.ai.ui.folder_progress = None;
        self.ai.ui.folder_failures.clear();
        self.ai.ui.folder_skipped_cards = 0;
        self.ai_dispatch(AiEffect::SuggestFolderFlashcards(input));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_of(notes: &[(&str, &str)]) -> Index {
        let mut index = Index::default();
        for (path, source) in notes {
            index.upsert(VaultPath::new(path).unwrap(), source);
        }
        index
    }

    fn request(index: Index, scope: FolderScope, dirty: HashMap<String, String>) -> FolderRequest {
        FolderRequest {
            vault_root: PathBuf::new(),
            scope,
            model: String::new(),
            language: Language::Es,
            instructions: String::new(),
            index: Arc::new(index),
            dirty,
        }
    }

    #[test]
    fn batches_keep_each_source_and_cover_the_folder_using_live_edits() {
        let long = format!(
            "{}\nEnd of long note",
            "á".repeat(DEFAULT_CONTEXT_BUDGET * 2)
        );
        let index = index_of(&[
            ("Bio/A.md", "Old text"),
            ("Bio/Unit/B.md", &long),
            ("Bio/Unit/C.md", "Nested text"),
            ("Biology/Outside.md", "Outside text"),
            ("Private.md", "Private text"),
        ]);
        let request = request(
            index,
            FolderScope::Folder(VaultPath::new("Bio").unwrap()),
            HashMap::from([("Bio/A.md".into(), "Live text".into())]),
        );
        let batches: Vec<_> = request.batches().collect();
        assert!(
            batches
                .iter()
                .all(|(_, batch)| batch.chars().count() <= DEFAULT_CONTEXT_BUDGET)
        );
        let sent = |path: &str| {
            batches
                .iter()
                .filter(|(source, _)| source.as_str() == path)
                .map(|(_, batch)| batch.as_str())
                .collect::<String>()
        };
        assert_eq!(
            sent("Bio/Unit/B.md").matches('á').count(),
            DEFAULT_CONTEXT_BUDGET * 2
        );
        assert!(sent("Bio/Unit/B.md").contains("End of long note"));
        assert!(sent("Bio/A.md").contains("Live text"));
        assert!(!sent("Bio/A.md").contains("Old text"));
        assert!(sent("Bio/Unit/C.md").contains("Nested text"));
        assert!(sent("Biology/Outside.md").is_empty());
        assert!(sent("Private.md").is_empty());
    }

    #[test]
    fn the_root_covers_the_vault_and_a_tag_covers_tagged_notes() {
        let index = index_of(&[
            ("Bio/A.md", "#bio\n\nA"),
            ("Bio/B.md", "#bio/cells\n\nB"),
            ("Root.md", "Root"),
            (super::super::cards::PATH, "#flashcards\n\nQ :: A"),
        ]);
        let is_folder = |path: &str| path == "Bio";
        assert_eq!(
            FolderScope::parse("", &index, is_folder),
            Some(FolderScope::Root)
        );
        assert_eq!(
            FolderScope::parse(" / ", &index, is_folder),
            Some(FolderScope::Root)
        );
        assert_eq!(
            FolderScope::parse("#bio", &index, is_folder),
            Some(FolderScope::Tag("bio".into()))
        );
        assert_eq!(FolderScope::parse("#nothing", &index, is_folder), None);
        assert_eq!(FolderScope::parse("Missing", &index, is_folder), None);
        assert_eq!(
            FolderScope::parse("Bio/", &index, is_folder),
            Some(FolderScope::Folder(VaultPath::new("Bio").unwrap()))
        );

        let root = request(index.clone(), FolderScope::Root, HashMap::new());
        let paths: Vec<String> = root
            .notes()
            .into_iter()
            .map(|(path, _)| path.as_str().to_owned())
            .collect();
        assert_eq!(paths, ["Bio/A.md", "Bio/B.md", "Root.md"]);

        let tagged = request(index, FolderScope::Tag("bio".into()), HashMap::new());
        let paths: Vec<String> = tagged
            .batches()
            .map(|(path, _)| path.as_str().to_owned())
            .collect();
        assert_eq!(paths, ["Bio/A.md", "Bio/B.md"]);
    }

    #[test]
    fn the_picker_lists_the_root_folders_and_tags() {
        let index = index_of(&[
            ("Bio/Unit/A.md", "#biologia\n\nA"),
            ("History/B.md", "B"),
            ("C.md", "C"),
        ]);
        assert_eq!(
            available_folders(&index),
            ["", "Bio", "Bio/Unit", "History"]
        );
        assert_eq!(filter_folders(&index, "")[0], "");
        assert_eq!(filter_folders(&index, "uni"), ["Bio/Unit"]);
        assert_eq!(filter_folders(&index, "hist/"), ["History"]);
        assert_eq!(filter_folders(&index, "#bio"), ["#biologia"]);
    }

    #[test]
    fn existing_cards_are_listed_per_note_without_ids() {
        let notes = vec![
            (
                VaultPath::new("A.md").unwrap(),
                "#flashcards\n\nMutex :: A lock ^abc123\n\nWhat is TCP?\n?\nA protocol\n\nNotes stay as ==Markdown== files\n".to_owned(),
            ),
            (VaultPath::new("B.md").unwrap(), "No cards here".to_owned()),
        ];
        let cards = existing_cards_by_note(&notes);
        assert_eq!(cards.len(), 1);
        assert_eq!(
            cards["A.md"],
            [
                "Mutex :: A lock",
                "What is TCP?\n?\nA protocol",
                "Notes stay as ==Markdown== files"
            ]
        );
    }
}
