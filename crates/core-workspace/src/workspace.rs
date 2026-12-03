//! The workspace: the vault, its index and settings as one app-level object.
//!
//! App operations are split by concern into sibling modules: renames in [`crate::rename`],
//! creation, daily notes and templates in [`crate::ops`], and the native watcher in
//! `watch`. They share the fields of this type, which stays private to the crate.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use core_config::{Platform, Settings, VAULT_SETTINGS_PATH};
use core_index::Index;
use core_vault::{Entry, ReplaceOutcome, Storage, VaultError, VaultPath};

use crate::change::Change;
use crate::error::{Result, WorkspaceError};
use crate::link_mention::link_mention_in_source;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/mod.rs"]
mod test_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::test_support::{MemoryStorage, block_on, path};
    use super::*;

    #[test]
    fn seeded_load_reuses_the_index_and_rereads_only_what_changed() {
        block_on(async {
            let storage = MemoryStorage::new()
                .with_file("Kept.md", "kept text\n")
                .with_file("Grown.md", "short\n")
                .with_file("Gone.md", "gone\n");
            let seed = Arc::new(Index::from_sources(vec![
                (path("Kept.md"), "kept text\n".to_owned()),
                (path("Grown.md"), "short\n".to_owned()),
                (path("Gone.md"), "gone\n".to_owned()),
            ]));
            let listed = storage.list().await.unwrap();
            // Changes made while the index is handed to the worker: a delete, a create and an
            // edit. The listing reconciles the first two and the stamp catches the third.
            storage.remove("Gone.md");
            storage.write("New.md", "new note\n");
            storage.write("Grown.md", "longer text now\n");

            let workspace = Workspace::load_seeded(storage, Arc::clone(&seed), listed)
                .await
                .unwrap();
            let index = workspace.index();
            assert_eq!(
                index.note(&path("Kept.md")).unwrap().source(),
                "kept text\n"
            );
            assert_eq!(
                index.note(&path("Grown.md")).unwrap().source(),
                "longer text now\n"
            );
            assert_eq!(index.note(&path("New.md")).unwrap().source(), "new note\n");
            assert!(!index.contains(&path("Gone.md")));
            assert_eq!(workspace.is_dir(&path("New.md")), Some(false));

            // The seed the caller still holds is untouched: changes copy the shared maps.
            assert_eq!(seed.note(&path("Grown.md")).unwrap().source(), "short\n");
            assert!(seed.contains(&path("Gone.md")));
            assert!(!seed.contains(&path("New.md")));
        });
    }

    #[test]
    fn seeded_load_rereads_a_same_size_edit_it_cannot_prove_is_old() {
        block_on(async {
            let storage = MemoryStorage::new().with_file("Note.md", "first\n");
            // The listing the window read, before the external edit that kept the byte count.
            let listed = storage.list().await.unwrap();
            storage.write("Note.md", "other\n");
            let seed = Arc::new(Index::from_sources(vec![(
                path("Note.md"),
                "first\n".to_owned(),
            )]));

            // A storage that reports no modification time proves nothing, so it is read again.
            let workspace = Workspace::load_seeded(storage, seed, listed).await.unwrap();
            assert_eq!(
                workspace.index().note(&path("Note.md")).unwrap().source(),
                "other\n"
            );
        });
    }

    #[test]
    fn adopting_a_fresh_index_keeps_the_path_cache_in_sync() {
        block_on(async {
            let storage = MemoryStorage::new().with_file("A.md", "old text\n");
            let mut workspace = Workspace::load(storage.clone()).await.unwrap();

            storage.write("A.md", "fresh text\n");
            storage.write("B.md", "second\n");
            let fresh = Arc::new(Index::from_sources(vec![
                (path("A.md"), "fresh text\n".to_owned()),
                (path("B.md"), "second\n".to_owned()),
            ]));
            let listed = storage.list().await.unwrap();
            workspace.adopt_index(fresh, &listed).await.unwrap();

            assert_eq!(
                workspace.index().note(&path("A.md")).unwrap().source(),
                "fresh text\n"
            );
            assert_eq!(workspace.is_dir(&path("B.md")), Some(false));
            assert!(workspace.contains(&path("B.md")));
        });
    }

    #[test]
    fn link_mention_reads_current_disk_contents_and_updates_the_index() {
        block_on(async {
            let storage = MemoryStorage::new()
                .with_file("Folder/Source.md", "Stale index contents")
                .with_file("Target Note.md", "")
                .with_file(".app/settings.toml", "[files]\nlink_format = 'markdown'\n");
            let mut workspace = Workspace::load(storage.clone()).await.unwrap();
            let source = path("Folder/Source.md");
            let target = path("Target Note.md");
            storage.write(source.as_str(), "See Target Note.\r\n");

            let updated = workspace
                .link_unlinked_mention(&source, &target, 1, "Target Note")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(updated, "See [Target Note](../Target%20Note.md).\r\n");
            assert_eq!(
                storage.file(source.as_str()).as_deref(),
                Some(updated.as_str())
            );
            assert_eq!(workspace.index().note(&source).unwrap().source(), updated);
            assert_eq!(workspace.is_dir(&source), Some(false));
            assert_eq!(
                workspace
                    .link_unlinked_mention(&source, &target, 1, "Target Note")
                    .await
                    .unwrap(),
                None
            );
        });
    }

    #[test]
    fn link_mention_refuses_a_concurrent_edit_without_updating_the_index() {
        block_on(async {
            let storage = MemoryStorage::new().with_file("Source.md", "Target");
            let mut workspace = Workspace::load(storage.clone()).await.unwrap();
            let source = path("Source.md");
            let target = path("Target.md");
            storage.write(source.as_str(), "Target, with an external edit");
            storage.force_next_replace(source.as_str());
            let result = workspace
                .link_unlinked_mention(&source, &target, 1, "Target")
                .await;
            assert!(
                matches!(result, Err(WorkspaceError::ChangedOnDisk { path }) if path == source)
            );
            assert_eq!(
                storage.file(source.as_str()).as_deref(),
                Some("Target, with an external edit")
            );
            assert_eq!(workspace.index().note(&source).unwrap().source(), "Target");

            storage.write_bytes(source.as_str(), &[0xff]);
            assert!(
                matches!(workspace.link_unlinked_mention(&source, &target, 1, "Target").await,
                Err(WorkspaceError::Vault(VaultError::NotUtf8 { path })) if path == source)
            );
        });
    }
}

/// A vault loaded into the index, with the operations the app performs on it.
///
/// The storage is owned: callers that need it for raw reads use [`Workspace::storage`], which does
/// not change the index.
#[derive(Debug)]
pub struct Workspace<S: Storage> {
    pub(crate) storage: S,
    pub(crate) settings: Settings,
    /// Shared with every snapshot handed out through [`Workspace::index_snapshot`]: a change
    /// copies the maps only when a snapshot still holds them.
    pub(crate) index: Arc<Index>,
    /// Every known file and folder, with `true` for folders.
    pub(crate) entries: BTreeMap<VaultPath, bool>,
    /// Bumped when `apply` removes or moves a path, so pending rewrite plans can expire.
    generation: u64,
    /// Latest generation at which a path, or an entry below it, was removed or moved.
    invalidated: BTreeMap<VaultPath, u64>,
}

impl<S: Storage> Workspace<S> {
    /// Loads the vault: lists its entries, reads every Markdown note into the index and parses
    /// `.app/settings.toml`.
    ///
    /// A missing settings file means [`Settings::default`]. Notes that are not valid UTF-8 are
    /// left out of the index; they stay in the path cache, so they can still be renamed or
    /// deleted. A note deleted between the listing and its read is skipped too.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot list or read an entry, except for a missing file, or when the
    /// settings file is not valid TOML.
    pub async fn load(storage: S) -> Result<Self> {
        let entries: BTreeMap<VaultPath, bool> = storage
            .list()
            .await?
            .into_iter()
            .map(|entry| (entry.path, entry.is_dir))
            .collect();

        let mut index = Index::new();
        for (path, is_dir) in &entries {
            if *is_dir || !path.is_markdown() {
                continue;
            }
            match storage.read(path).await {
                Ok(bytes) => {
                    if let Ok(source) = String::from_utf8(bytes) {
                        index.upsert(path.clone(), &source);
                    }
                }
                Err(VaultError::NotFound { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }

        let settings = read_settings(&storage, Platform::current()).await?;
        Ok(Self {
            storage,
            settings,
            index: Arc::new(index),
            entries,
            generation: 0,
            invalidated: BTreeMap::new(),
        })
    }

    /// Loads the workspace on top of an index the caller already built from the same vault.
    ///
    /// The window reads the vault once at startup and the operations worker seeds itself from that
    /// index instead of reading and parsing every note a second time. `listed` is the listing the
    /// index was read from; it is what lets the reconciliation tell an untouched note from one
    /// that changed while the index was handed over. See [`Workspace::adopt_index`] for the rule.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot list the vault or read a reconciled note, or when the
    /// settings file is not valid TOML.
    pub async fn load_seeded(storage: S, index: Arc<Index>, listed: Vec<Entry>) -> Result<Self> {
        let seeded = stamps(&listed);
        let current = storage.list().await?;
        let settings = read_settings(&storage, Platform::current()).await?;
        let mut workspace = Self {
            storage,
            settings,
            index,
            entries: BTreeMap::new(),
            generation: 0,
            invalidated: BTreeMap::new(),
        };
        workspace.reconcile_seed(current, seeded).await?;
        Ok(workspace)
    }

    /// Installs an index the caller just rebuilt from disk, such as the one a sync refresh built,
    /// and reconciles it with the vault as it stands now.
    ///
    /// `listed` is the listing the caller's index was read from. Anything the listing cannot prove
    /// unchanged is read again: a size or modification time that moved, an entry the listing does
    /// not name, or a note whose time the storage cannot report. A same-size edit is therefore not
    /// lost just because the index arrived late, and the check costs one listing, no extra parse.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot list the vault or read a reconciled note.
    pub async fn adopt_index(&mut self, index: Arc<Index>, listed: &[Entry]) -> Result<()> {
        let seeded = stamps(listed);
        self.index = index;
        let current = self.storage.list().await?;
        self.reconcile_seed(current, seeded).await
    }

    /// Reconciles the seeded index and the path cache with a listing of the vault.
    ///
    /// Paths that no longer name a Markdown note leave the index, markdown entries the index does
    /// not know are read, and a note whose stamp moved since `seeded` was listed is read again.
    /// A note the stamp proves untouched keeps its parsed record, which is what makes seeding
    /// worth the handover.
    async fn reconcile_seed(
        &mut self,
        listed: Vec<Entry>,
        seeded: BTreeMap<VaultPath, Stamp>,
    ) -> Result<()> {
        let mut current = BTreeMap::new();
        let mut entries = BTreeMap::new();
        for entry in listed {
            current.insert(
                entry.path.clone(),
                Stamp {
                    size: entry.size,
                    modified: entry.modified,
                },
            );
            entries.insert(entry.path, entry.is_dir);
        }

        let stale: Vec<VaultPath> = self
            .index
            .paths()
            .filter(|path| entries.get(*path) != Some(&false) || !path.is_markdown())
            .cloned()
            .collect();
        for path in stale {
            self.index_mut().remove(&path);
        }

        let mut reread = Vec::new();
        for (path, entry) in &entries {
            if *entry || !path.is_markdown() {
                continue;
            }
            let Some(stamp) = current.get(path) else {
                continue;
            };
            // Only a modification time that still matches the caller's listing, with the size
            // the index was built from, proves the note did not change after it was read. A
            // storage that reports no time proves nothing, so the note is read again.
            let fresh = stamp.modified.is_some()
                && seeded.get(path) == Some(stamp)
                && self.index.note(path).map(|note| note.source().len() as u64) == Some(stamp.size);
            if !fresh {
                reread.push(path.clone());
            }
        }
        self.entries = entries;
        for path in reread {
            self.reload(&path).await?;
        }
        Ok(())
    }

    /// The note index, rebuilt from the notes the workspace loaded.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// The index as a snapshot that stays valid while the workspace keeps changing it.
    ///
    /// Cloning a snapshot is cheap, so callers that hand one to another thread do not copy the
    /// vault's text.
    pub fn index_snapshot(&self) -> Arc<Index> {
        Arc::clone(&self.index)
    }

    /// The index for writing. Shared maps are copied here, once, on the first change after a
    /// snapshot was taken.
    pub(crate) fn index_mut(&mut self) -> &mut Index {
        Arc::make_mut(&mut self.index)
    }

    /// The vault settings in effect. They are not reloaded when another window edits the file.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The storage the workspace operates on.
    pub fn storage(&self) -> &S {
        &self.storage
    }

    /// Links a prose mention in the current note on disk and updates the index on success.
    ///
    /// Returns `Ok(None)` if the line no longer has a matching mention. If the file changes
    /// between the read and the write, returns [`WorkspaceError::ChangedOnDisk`].
    pub async fn link_unlinked_mention(
        &mut self,
        source_path: &VaultPath,
        target_path: &VaultPath,
        line: usize,
        needle: &str,
    ) -> Result<Option<String>> {
        let source = self.storage.read_to_string(source_path).await?;
        let Some(updated) = link_mention_in_source(
            &source,
            line,
            needle,
            source_path,
            target_path,
            self.settings.files.link_format,
        ) else {
            return Ok(None);
        };
        match self
            .storage
            .replace_if(source_path, source.as_bytes(), updated.as_bytes())
            .await?
        {
            ReplaceOutcome::Replaced => {
                self.index_mut().upsert(source_path.clone(), &updated);
                Ok(Some(updated))
            }
            ReplaceOutcome::Changed => Err(WorkspaceError::ChangedOnDisk {
                path: source_path.clone(),
            }),
        }
    }

    /// Whether the vault has a file or folder at `path`.
    pub fn contains(&self, path: &VaultPath) -> bool {
        self.entries.contains_key(path)
    }

    /// Whether `path` is a folder, `Some(false)` for a file and `None` when it does not exist.
    pub fn is_dir(&self, path: &VaultPath) -> Option<bool> {
        self.entries.get(path).copied()
    }

    /// Updates the cache and the index with changes made outside the app.
    ///
    /// Created and modified notes are read again; a missing file counts as deleted. Renaming a
    /// folder is enough: every entry below it moves with it, and every moved note is read again so
    /// an edit that came with the move is not lost. Attachments are tracked by path only, so their
    /// contents are never read. [`Change::Rescan`] reconciles the whole vault.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot read a changed note. The changes already applied stay
    /// applied.
    pub async fn apply(&mut self, changes: &[Change]) -> Result<()> {
        for change in changes {
            match change {
                Change::Created(path) => {
                    if path.is_markdown() {
                        self.reload(path).await?;
                    } else {
                        self.insert_path(path, false);
                    }
                }
                // Attachment contents are never indexed, so a modified attachment needs no work.
                Change::Modified(path) if path.is_markdown() => self.reload(path).await?,
                Change::Modified(_) => {}
                Change::Deleted(path) => {
                    self.forget(path);
                    self.invalidate(path);
                }
                Change::Renamed { from, to } => {
                    self.relocate(from, to).await?;
                    self.invalidate(from);
                    self.invalidate(to);
                }
                Change::Rescan => self.rescan().await?,
            }
        }
        Ok(())
    }

    /// Lists the vault and reconciles the cached path set and the index's note set.
    ///
    /// New Markdown notes are read into the index, notes that vanished or stopped being Markdown
    /// leave it, and the entry cache is replaced. Existing notes keep their indexed source: this
    /// is a path-set reconciliation, not a content reload. Rename and plan retries call it because
    /// the watcher may still have pending events; it runs off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot list the vault or read a new note.
    pub(crate) async fn reconcile_paths(&mut self) -> Result<()> {
        let listed: BTreeMap<VaultPath, bool> = self
            .storage
            .list()
            .await?
            .into_iter()
            .map(|entry| (entry.path, entry.is_dir))
            .collect();

        let stale: Vec<VaultPath> = self
            .index
            .paths()
            .filter(|path| listed.get(*path) != Some(&false) || !path.is_markdown())
            .cloned()
            .collect();
        for path in stale {
            self.index_mut().remove(&path);
        }

        let new_notes: Vec<VaultPath> = listed
            .iter()
            .filter(|(path, is_dir)| !**is_dir && path.is_markdown() && !self.index.contains(path))
            .map(|(path, _)| path.clone())
            .collect();
        self.entries = listed;
        for path in new_notes {
            self.reload(&path).await?;
        }
        Ok(())
    }

    /// Re-reads every Markdown note and updates the index for the sources that changed.
    ///
    /// A pending watcher event can leave the index behind an external edit. A rename must see the
    /// real links before it selects candidates, so it calls this after reconciling the path set.
    /// Only changed sources are parsed; the caller runs the rename off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot read a listed note. A note that disappeared during the pass
    /// is forgotten instead.
    pub(crate) async fn refresh_notes(&mut self) -> Result<()> {
        let notes: Vec<VaultPath> = self
            .entries
            .iter()
            .filter(|(path, is_dir)| !**is_dir && path.is_markdown())
            .map(|(path, _)| path.clone())
            .collect();

        for path in notes {
            match self.storage.read(&path).await {
                Ok(bytes) => {
                    let current = self.index.note(&path).map(|note| note.source().as_bytes());
                    if current == Some(bytes.as_slice()) {
                        continue;
                    }
                    if let Ok(source) = String::from_utf8(bytes) {
                        self.index_mut().upsert(path, &source);
                    } else {
                        self.index_mut().remove(&path);
                    }
                }
                Err(VaultError::NotFound { .. }) => self.forget(&path),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    /// Lists the vault again and reconciles the cache, the index and the note contents.
    ///
    /// Notes that disappeared leave the index and notes that appeared are read. Every listed note
    /// is read again because the storage does not promise change timestamps the index can trust.
    /// Use this after the watcher reports [`Change::Rescan`].
    ///
    /// # Errors
    ///
    /// Fails when the storage cannot list the vault or read a note.
    pub async fn rescan(&mut self) -> Result<()> {
        self.reconcile_paths().await?;
        let notes: Vec<VaultPath> = self
            .entries
            .iter()
            .filter(|(path, is_dir)| !**is_dir && path.is_markdown())
            .map(|(path, _)| path.clone())
            .collect();
        for path in notes {
            self.reload(&path).await?;
        }
        Ok(())
    }

    /// The current invalidation generation, recorded by rewrite plans.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether `path` or one of its ancestors was removed or moved after `plan_generation`.
    pub(crate) fn destination_invalidated(&self, path: &VaultPath, plan_generation: u64) -> bool {
        self.invalidated.iter().any(|(root, generation)| {
            *generation > plan_generation
                && (path == root
                    || path
                        .as_str()
                        .strip_prefix(root.as_str())
                        .is_some_and(|rest| rest.starts_with('/')))
        })
    }

    /// Records that `path` and its descendants may no longer be the notes a plan intended.
    fn invalidate(&mut self, path: &VaultPath) {
        self.generation += 1;
        self.invalidated.insert(path.clone(), self.generation);
    }

    /// Rejects a parent that exists and is not a folder.
    pub(crate) fn check_folder(&self, folder: Option<&VaultPath>) -> Result<()> {
        if let Some(folder) = folder
            && self.entries.get(folder) == Some(&false)
        {
            return Err(VaultError::InvalidPath {
                path: folder.as_str().to_owned(),
                reason: "not a folder",
            }
            .into());
        }
        Ok(())
    }

    /// Reads a note again and updates the index, treating a missing file as deleted. Text that
    /// still matches the record is not parsed again: a reconciliation may re-read a note it
    /// cannot prove untouched, and that must cost a read, not a parse.
    pub(crate) async fn reload(&mut self, path: &VaultPath) -> Result<()> {
        match self.storage.read(path).await {
            Ok(bytes) => {
                if self.index.note(path).map(|note| note.source().as_bytes())
                    == Some(bytes.as_slice())
                {
                    self.insert_path(path, false);
                    return Ok(());
                }
                if let Ok(source) = String::from_utf8(bytes) {
                    self.index_mut().upsert(path.clone(), &source);
                } else {
                    // A note that is not UTF-8 cannot be indexed; one that was indexed before is
                    // dropped so the index never serves stale text.
                    self.index_mut().remove(path);
                }
                self.insert_path(path, false);
                Ok(())
            }
            Err(VaultError::NotFound { .. }) => {
                self.forget(path);
                Ok(())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Drops a path and everything below it from the cache and the index.
    pub(crate) fn forget(&mut self, path: &VaultPath) {
        let removed: Vec<VaultPath> = self
            .entries
            .keys()
            .filter(|entry| is_within(entry, path))
            .cloned()
            .collect();
        for entry in removed {
            self.entries.remove(&entry);
            self.index_mut().remove(&entry);
        }
        let stale: Vec<VaultPath> = self
            .index
            .paths()
            .filter(|entry| is_within(entry, path))
            .cloned()
            .collect();
        for entry in stale {
            self.index_mut().remove(&entry);
        }
    }

    /// Caches a path and every missing folder above it.
    pub(crate) fn insert_path(&mut self, path: &VaultPath, is_dir: bool) {
        let mut current = path.clone();
        loop {
            let kind = if current == *path { is_dir } else { true };
            self.entries.insert(current.clone(), kind);
            match current.parent() {
                Some(parent) => {
                    current = VaultPath::new(parent).expect("a parent of a vault path is valid")
                }
                None => break,
            }
        }
    }

    /// Applies a rename reported by the watcher or another window.
    ///
    /// Every moved note is read from its destination, so a type change such as `Raw.txt` becoming
    /// `Raw.md` indexes as a new note and an edit saved together with the move is not lost. The
    /// index never copies a renamed note's old source.
    async fn relocate(&mut self, from: &VaultPath, to: &VaultPath) -> Result<()> {
        if from == to {
            return Ok(());
        }
        let moved = self.moved_entries(from, to);
        if moved.is_empty() {
            self.forget(from);
            if to.is_markdown() {
                self.reload(to).await?;
            } else {
                self.insert_path(to, false);
            }
            return Ok(());
        }

        self.forget(from);
        for (_, destination, is_dir) in &moved {
            self.insert_path(destination, *is_dir);
        }
        for (_, destination, is_dir) in &moved {
            if !is_dir && destination.is_markdown() {
                self.reload(destination).await?;
            }
        }
        Ok(())
    }

    /// The paths the move covers: cached entries first, then notes only the index knows.
    pub(crate) fn moved_entries(
        &self,
        from: &VaultPath,
        to: &VaultPath,
    ) -> Vec<(VaultPath, VaultPath, bool)> {
        let mut moved = Vec::new();
        for (path, is_dir) in &self.entries {
            if let Some(destination) = rebase(path, from, to) {
                moved.push((path.clone(), destination, *is_dir));
            }
        }
        for path in self.index.paths() {
            if !self.entries.contains_key(path)
                && let Some(destination) = rebase(path, from, to)
            {
                moved.push((path.clone(), destination, false));
            }
        }
        moved
    }

    /// Moves note paths in the index. Used before a storage move so link targets can be planned
    /// against the new paths; pair it with [`Self::index_rollback`] when the move is refused.
    pub(crate) fn index_move(&mut self, moved: &[(VaultPath, VaultPath, bool)]) {
        for (from, to, is_dir) in moved {
            if !is_dir {
                self.index_mut().rename(from, to.clone());
            }
        }
    }

    /// Restores the index paths a refused rename changed.
    pub(crate) fn index_rollback(&mut self, moved: &[(VaultPath, VaultPath, bool)]) {
        for (from, to, is_dir) in moved.iter().rev() {
            if !is_dir {
                self.index_mut().rename(to, from.clone());
            }
        }
    }

    /// Moves the cached entries of a successful move.
    pub(crate) fn entry_move(&mut self, moved: &[(VaultPath, VaultPath, bool)]) {
        for (from, _, _) in moved {
            self.entries.remove(from);
        }
        for (_, to, is_dir) in moved {
            self.insert_path(to, *is_dir);
        }
    }
}

/// What a listing reported for one path: how the reconciliation tells a note the caller already
/// read from one that changed before or after it handed the index over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: Option<SystemTime>,
}

/// The stamps of a listing, keyed by path.
fn stamps(listed: &[Entry]) -> BTreeMap<VaultPath, Stamp> {
    listed
        .iter()
        .map(|entry| {
            (
                entry.path.clone(),
                Stamp {
                    size: entry.size,
                    modified: entry.modified,
                },
            )
        })
        .collect()
}

/// Reads `.app/settings.toml`, falling back to the defaults when it is missing.
async fn read_settings<S: Storage>(storage: &S, platform: Platform) -> Result<Settings> {
    let path =
        VaultPath::new(VAULT_SETTINGS_PATH).expect("the settings path is a valid vault path");
    match storage.read_to_string(&path).await {
        Ok(source) => Ok(Settings::parse(&source, platform)?.value),
        Err(VaultError::NotFound { .. }) => Ok(Settings::default()),
        Err(error) => Err(error.into()),
    }
}

/// `path` rebased from the moved `from` to `to`, when it lies at or below `from`.
pub(crate) fn rebase(path: &VaultPath, from: &VaultPath, to: &VaultPath) -> Option<VaultPath> {
    if path == from {
        return Some(to.clone());
    }
    let rest = path.as_str().strip_prefix(from.as_str())?;
    let rest = rest.strip_prefix('/')?;
    to.join(rest).ok()
}

/// Whether `path` is `root` or lies below it.
pub(crate) fn is_within(path: &VaultPath, root: &VaultPath) -> bool {
    path == root
        || path
            .as_str()
            .strip_prefix(root.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
}
