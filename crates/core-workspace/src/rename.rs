//! User renames and moves, with inbound link rewriting.

use std::collections::BTreeMap;

use core_index::LinkOccurrence;
use core_vault::{Storage, VaultError, VaultPath};

use crate::error::Result;
use crate::links::{target_for, target_range};
use crate::workspace::{Workspace, rebase};

/// What [`Workspace::rename`] changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameReport {
    /// Every file and folder the move covered, in the order of their paths before the move.
    pub moved: Vec<(VaultPath, VaultPath)>,
    /// Notes whose inbound links were rewritten, in path order after the move.
    pub rewritten: Vec<VaultPath>,
}

impl<S: Storage> Workspace<S> {
    /// Moves a note or folder and rewrites the links that point at the notes it moves.
    ///
    /// Link targets are rewritten through the source spans in
    /// [`core_index::Index::inbound_occurrences`]: only the target text changes, so headings, aliases and
    /// the rest of the line stay as written. A name stays a name while it is unambiguous from
    /// the linking note; otherwise the shortest path that resolves is used. A target written with
    /// a slash keeps a slash-qualified form unless the note moves to the vault root, where only
    /// the file name can name it. A written `.md` suffix is kept.
    ///
    /// Each note is written with [`Storage::write_atomic`]; the move is not a transaction across
    /// files. The index follows the move, so callers can query it right after.
    ///
    /// # Errors
    ///
    /// Fails when `from` does not exist, `to` already exists, `to` lies inside `from`, a file
    /// changes between Markdown and another extension, or the storage refuses a rename or write.
    pub async fn rename(&mut self, from: &VaultPath, to: &VaultPath) -> Result<RenameReport> {
        if from == to {
            return Ok(RenameReport::default());
        }
        let kind = self.entries.get(from).copied();
        if kind.is_none() && !self.index.contains(from) {
            return Err(VaultError::NotFound { path: from.clone() }.into());
        }
        if self.entries.contains_key(to) || self.index.contains(to) {
            return Err(VaultError::AlreadyExists { path: to.clone() }.into());
        }
        if rebase(to, from, from).is_some() {
            return Err(VaultError::InvalidPath {
                path: to.as_str().to_owned(),
                reason: "an entry cannot move inside itself",
            }
            .into());
        }
        if kind == Some(false) && from.is_markdown() != to.is_markdown() {
            return Err(VaultError::InvalidPath {
                path: to.as_str().to_owned(),
                reason: "renaming cannot change whether a file is a Markdown note",
            }
            .into());
        }

        if let Some(parent) = to.parent() {
            let parent = VaultPath::new(parent).expect("a parent of a vault path is valid");
            self.check_folder(Some(&parent))?;
            self.storage.create_dir(&parent).await?;
            self.insert_path(&parent, true);
        }

        let moved = self.moved_entries(from, to);
        let mapping: BTreeMap<VaultPath, VaultPath> = moved
            .iter()
            .map(|(old, new, _)| (old.clone(), new.clone()))
            .collect();

        // Collected before the index learns the new paths; spans still point into these sources.
        let mut inbound: BTreeMap<VaultPath, Vec<(VaultPath, LinkOccurrence)>> = BTreeMap::new();
        for (old, _, is_dir) in &moved {
            if *is_dir || !self.index.contains(old) {
                continue;
            }
            for (source, occurrence) in self.index.inbound_occurrences(old) {
                inbound
                    .entry(source)
                    .or_default()
                    .push((old.clone(), occurrence));
            }
        }

        self.storage.rename(from, to).await?;
        self.apply_move(&moved);

        let mut rewritten = Vec::new();
        for (source, occurrences) in inbound {
            let source = mapping.get(&source).cloned().unwrap_or(source);
            let Some(note) = self.index.note(&source) else {
                continue;
            };
            let text = note.source().to_owned();

            let mut edits = Vec::new();
            for (old_destination, occurrence) in occurrences {
                let Some(destination) = mapping.get(&old_destination) else {
                    continue;
                };
                let target = target_for(&self.index, &source, destination, &occurrence.target);
                if target == occurrence.target {
                    continue;
                }
                if let Some(range) = target_range(&text, &occurrence) {
                    edits.push((range, target));
                }
            }
            if edits.is_empty() {
                continue;
            }

            // Later spans keep their original offsets, so replace from the end.
            edits.sort_by_key(|(range, _)| range.start);
            let mut updated = text;
            for (range, target) in edits.iter().rev() {
                updated.replace_range(range.clone(), target);
            }
            self.storage
                .write_atomic(&source, updated.as_bytes())
                .await?;
            self.index.upsert(source.clone(), &updated);
            rewritten.push(source);
        }
        rewritten.sort();

        Ok(RenameReport {
            moved: moved.into_iter().map(|(old, new, _)| (old, new)).collect(),
            rewritten,
        })
    }
}
