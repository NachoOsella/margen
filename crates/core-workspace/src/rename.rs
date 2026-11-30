//! User renames and moves, with inbound link rewriting.

use std::collections::{BTreeMap, BTreeSet};

use core_index::LinkOccurrence;
use core_vault::{Storage, VaultError, VaultPath};

use crate::error::{Result, WorkspaceError};
use crate::links::{
    ScalarStyle, escape_yaml_target, scalar_style, target_for, target_range, target_stem,
    unsafe_wikilink_reason,
};
use crate::workspace::{Workspace, rebase};

/// What [`Workspace::rename`] changed and what it deliberately left alone.
#[derive(Debug, Default)]
pub struct RenameReport {
    /// Every file and folder the move covered, in the order of their paths before the move.
    pub moved: Vec<(VaultPath, VaultPath)>,
    /// Notes whose links were rewritten, in path order after the move.
    pub rewritten: Vec<VaultPath>,
    /// Notes skipped because they changed on disk after the workspace indexed them.
    pub conflicts: Vec<VaultPath>,
    /// Notes whose rewrite failed while the move itself succeeded.
    pub failed: Vec<(VaultPath, WorkspaceError)>,
    /// The rewrites that can be retried with [`Workspace::apply_rewrites`].
    pub retry: RewritePlan,
}

/// Rewrites that were planned but not applied yet.
///
/// Entries carry the hash of the source they were prepared from, so applying a plan never
/// replaces a file that changed in the meantime.
#[derive(Clone, Debug, Default)]
pub struct RewritePlan {
    rewrites: Vec<PendingRewrite>,
}

impl RewritePlan {
    /// Whether the plan holds no rewrite.
    pub fn is_empty(&self) -> bool {
        self.rewrites.is_empty()
    }

    /// Number of notes the plan would rewrite.
    pub fn len(&self) -> usize {
        self.rewrites.len()
    }

    /// The notes the plan would rewrite.
    pub fn paths(&self) -> impl Iterator<Item = &VaultPath> {
        self.rewrites.iter().map(|rewrite| &rewrite.path)
    }
}

#[derive(Clone, Debug)]
struct PendingRewrite {
    path: VaultPath,
    expected: SourceHash,
    contents: String,
}

/// Non-cryptographic FNV-1a hash of a note's bytes, used to detect external edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SourceHash(u64);

impl SourceHash {
    fn of(bytes: &[u8]) -> Self {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self(hash)
    }
}

/// What [`Workspace::apply_rewrites`] did.
#[derive(Debug, Default)]
pub struct RewriteReport {
    /// Notes whose links were rewritten.
    pub rewritten: Vec<VaultPath>,
    /// Notes skipped because they no longer hold the expected contents.
    pub conflicts: Vec<VaultPath>,
    /// Notes the storage refused to write.
    pub failed: Vec<(VaultPath, WorkspaceError)>,
    /// The rewrites that can be retried.
    pub retry: RewritePlan,
}

impl<S: Storage> Workspace<S> {
    /// Moves a note or folder and rewrites the links that point at the notes it moves.
    ///
    /// Only the target text of a link changes, so headings, aliases and the rest of the line stay
    /// as written. A name stays a name while it resolves to the intended note from the linking
    /// note; otherwise the shortest path that resolves is used. A target written with a slash
    /// keeps a slash-qualified form unless the note moves to the vault root, where only the file
    /// name can name it. A written `.md` suffix is kept.
    ///
    /// Link targets are compared before and after the move. Links that keep pointing at the same
    /// note are left untouched, links in moved notes are rewritten when their target would
    /// resolve elsewhere, and a link is never allowed to switch to a renamed note that now shares
    /// its name.
    ///
    /// Before the move, every note that may need rewriting is read from the storage and compared
    /// with the source the index holds. Notes that changed or disappeared are reported in
    /// [`RenameReport::conflicts`] and never overwritten. The index moves before the storage so a
    /// target that cannot be written safely (a wikilink with `]]`, `|`, `#` or `^`, or a plain
    /// YAML value that would need quoting) fails with [`WorkspaceError::UnsafeLinkTarget`] before
    /// the storage move. Each rewritten note is written atomically; a write failure does not undo
    /// the move and is reported with a retry plan in [`RenameReport::retry`].
    ///
    /// # Errors
    ///
    /// Fails when `from` does not exist, `to` already exists, `to` lies inside `from`, a file
    /// changes between Markdown and another extension, the storage refuses a read or the move, or
    /// a rewritten target cannot be represented safely.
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
        if to.is_markdown()
            && let Some(reason) = unsafe_wikilink_reason(to.file_name())
        {
            return Err(WorkspaceError::UnsafeLinkTarget {
                path: to.clone(),
                target: to.file_name().to_owned(),
                reason,
            });
        }

        let parent = to
            .parent()
            .map(|parent| VaultPath::new(parent).expect("a parent of a vault path is valid"));
        self.check_folder(parent.as_ref())?;

        let moved = self.moved_entries(from, to);
        let mapping: BTreeMap<VaultPath, VaultPath> = moved
            .iter()
            .map(|(old, new, _)| (old.clone(), new.clone()))
            .collect();
        let moved_notes: BTreeSet<VaultPath> = moved
            .iter()
            .filter(|(old, _, is_dir)| !is_dir && self.index.contains(old))
            .map(|(old, _, _)| old.clone())
            .collect();
        let new_stems: BTreeSet<String> = moved
            .iter()
            .filter(|(_, new, is_dir)| !is_dir && new.is_markdown())
            .map(|(_, new, _)| target_stem(new.file_name()))
            .collect();

        // Link resolutions before the move, for every note with links, plus the notes whose links
        // could change when a moved note takes their target's name.
        let mut links: BTreeMap<VaultPath, Vec<(LinkOccurrence, Option<VaultPath>)>> =
            BTreeMap::new();
        let mut candidates = BTreeSet::new();
        for note in self.index.notes() {
            let mut records = Vec::new();
            for occurrence in &note.links {
                let destination = self.index.resolve(&note.path, &occurrence.target).cloned();
                if destination
                    .as_ref()
                    .is_some_and(|path| moved_notes.contains(path))
                {
                    candidates.insert(note.path.clone());
                }
                if destination.is_some() && new_stems.contains(&target_stem(&occurrence.target)) {
                    candidates.insert(note.path.clone());
                }
                records.push((occurrence.clone(), destination));
            }
            if !records.is_empty() {
                if moved_notes.contains(&note.path) {
                    candidates.insert(note.path.clone());
                }
                links.insert(note.path.clone(), records);
            }
        }

        // Preflight: read every candidate and refuse to plan against a source that changed.
        let mut verified = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        for source in candidates {
            let Some(note) = self.index.note(&source) else {
                continue;
            };
            let indexed = note.source().as_bytes();
            match self.storage.read(&source).await {
                Ok(bytes) if bytes == indexed => {
                    verified.insert(
                        source,
                        String::from_utf8(bytes).expect("an indexed note is valid UTF-8"),
                    );
                }
                Ok(_) | Err(VaultError::NotFound { .. }) => {
                    conflicts.insert(source);
                }
                Err(error) => return Err(error.into()),
            }
        }

        // Move the index first: link targets are planned against the paths after the move. A
        // refused target or a failed storage move rolls the index back.
        self.index_move(&moved);

        let mut plan = RewritePlan::default();
        let mut unsafe_target = None;
        for (source_old, text) in &verified {
            let Some(records) = links.get(source_old) else {
                continue;
            };
            let source = mapping
                .get(source_old)
                .cloned()
                .unwrap_or_else(|| source_old.clone());
            let frontmatter = core_markdown::parse(text).frontmatter;
            let mut edits = Vec::new();

            for (occurrence, destination) in records {
                let Some(destination) = destination else {
                    continue;
                };
                let expected = mapping.get(destination).unwrap_or(destination);
                if self.index.resolve(&source, &occurrence.target) == Some(expected) {
                    continue;
                }

                let raw = target_for(&self.index, &source, expected, &occurrence.target);
                if let Some(reason) = unsafe_wikilink_reason(&raw) {
                    unsafe_target = Some(WorkspaceError::UnsafeLinkTarget {
                        path: source.clone(),
                        target: raw,
                        reason,
                    });
                    break;
                }
                let value_start = occurrence.span.start;
                let style = match &frontmatter {
                    Some(block)
                        if value_start >= block.start && occurrence.span.end <= block.end =>
                    {
                        scalar_style(text, block, value_start)
                    }
                    _ => ScalarStyle::Plain,
                };
                let replacement = match &frontmatter {
                    Some(block)
                        if value_start >= block.start && occurrence.span.end <= block.end =>
                    {
                        match escape_yaml_target(&raw, style) {
                            Some(escaped) => escaped,
                            None => {
                                unsafe_target = Some(WorkspaceError::UnsafeLinkTarget {
                                    path: source.clone(),
                                    target: raw,
                                    reason: "the frontmatter value would need quoting its YAML style does not allow",
                                });
                                break;
                            }
                        }
                    }
                    _ => raw.clone(),
                };
                if raw == occurrence.target && replacement == occurrence.target {
                    continue;
                }
                let Some(range) = target_range(text, occurrence, style) else {
                    continue;
                };
                edits.push((range, replacement));
            }

            if unsafe_target.is_some() {
                break;
            }
            if edits.is_empty() {
                continue;
            }

            edits.sort_by_key(|(range, _)| range.start);
            let mut updated = text.clone();
            for (range, replacement) in edits.iter().rev() {
                updated.replace_range(range.clone(), replacement);
            }
            plan.rewrites.push(PendingRewrite {
                path: source,
                expected: SourceHash::of(text.as_bytes()),
                contents: updated,
            });
        }

        if let Some(error) = unsafe_target {
            self.index_rollback(&moved);
            return Err(error);
        }

        // The plan and its targets are settled; now the storage may change.
        if let Some(parent) = parent {
            if let Err(error) = self.storage.create_dir(&parent).await {
                self.index_rollback(&moved);
                return Err(error.into());
            }
            self.insert_path(&parent, true);
        }
        if let Err(error) = self.storage.rename(from, to).await {
            self.index_rollback(&moved);
            return Err(error.into());
        }
        self.entry_move(&moved);

        let rewrites = self.apply_rewrites(plan).await;
        let mut report_conflicts: BTreeSet<VaultPath> = conflicts
            .into_iter()
            .map(|path| mapping.get(&path).cloned().unwrap_or(path))
            .collect();
        report_conflicts.extend(rewrites.conflicts);

        Ok(RenameReport {
            moved: moved.into_iter().map(|(old, new, _)| (old, new)).collect(),
            rewritten: rewrites.rewritten,
            conflicts: report_conflicts.into_iter().collect(),
            failed: rewrites.failed,
            retry: rewrites.retry,
        })
    }

    /// Applies a plan produced by [`Workspace::rename`], skipping files that changed since.
    ///
    /// Every note is read again and compared with the hash the plan was built from. A note that
    /// is gone or differs is reported in [`RewriteReport::conflicts`] and left untouched; a note
    /// the storage refuses to write is reported in [`RewriteReport::failed`] and kept in
    /// [`RewriteReport::retry`].
    pub async fn apply_rewrites(&mut self, plan: RewritePlan) -> RewriteReport {
        let mut report = RewriteReport::default();
        for rewrite in plan.rewrites {
            let bytes = match self.storage.read(&rewrite.path).await {
                Ok(bytes) => bytes,
                Err(VaultError::NotFound { .. }) => {
                    report.conflicts.push(rewrite.path);
                    continue;
                }
                Err(error) => {
                    report.failed.push((rewrite.path.clone(), error.into()));
                    report.retry.rewrites.push(rewrite);
                    continue;
                }
            };
            if SourceHash::of(&bytes) != rewrite.expected {
                report.conflicts.push(rewrite.path);
                continue;
            }

            match self
                .storage
                .write_atomic(&rewrite.path, rewrite.contents.as_bytes())
                .await
            {
                Ok(()) => {
                    self.index.upsert(rewrite.path.clone(), &rewrite.contents);
                    self.insert_path(&rewrite.path, false);
                    report.rewritten.push(rewrite.path);
                }
                Err(error) => {
                    report.failed.push((rewrite.path.clone(), error.into()));
                    report.retry.rewrites.push(rewrite);
                }
            }
        }
        report.rewritten.sort();
        report.conflicts.sort();
        report
            .failed
            .sort_by(|(left, _), (right, _)| left.cmp(right));
        report
    }
}
