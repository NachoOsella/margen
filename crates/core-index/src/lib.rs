//! Backlinks, tags, quick-switcher matching and full-text search over a vault's Markdown.
//!
//! Every index is derived from the notes and can be rebuilt at any time, so indexing never becomes
//! the source of truth. The crate keeps Rune out and builds for `wasm32-unknown-unknown`; the
//! fuzzy matcher and the regex engine are pure Rust.
//!
//! ```
//! use core_index::Index;
//! use core_vault::VaultPath;
//!
//! let mut index = Index::new();
//! let note = VaultPath::new("Pitches/Example.md").unwrap();
//! index.upsert(note.clone(), "See [[Other]] and #draft.\n");
//!
//! assert_eq!(index.note(&note).unwrap().tags, ["draft"]);
//! assert!(index.backlinks(&note).is_empty());
//! assert_eq!(index.unresolved_links()[0].target, "Other");
//! ```
//!
//! What the index reads from a note:
//!
//! - The title is the file name without `.md`.
//! - `aliases` in frontmatter feeds the quick switcher.
//! - Tags come from the body and from frontmatter `tags` or `tag` values, without the leading `#`.
//! - Wikilinks and embeds come from [`core_markdown::link_occurrences`]: body inlines and
//!   frontmatter values, each with the exact source span, and never YAML keys or comments.
//! - The source is kept twice: once as written for snippets, once case-folded for matching. The
//!   folded copy maps back to the source, so every reported range slices the original.
//!
//! Indexes are in memory and rebuilt from the vault. [`Index::upsert`], [`Index::remove`] and
//! [`Index::rename`] are cheap; work that depends on which notes exist happens when a panel asks
//! for [`Index::backlinks`], [`Index::tags`], [`Index::quick_switch`] or [`Index::search`].
//!
//! A snapshot is cheap: [`Index::clone`] shares every note record and every derived map with the
//! index it came from, and the first change to a shared map copies only that map. A window that
//! shows one index while a worker applies edits to a copy pays one pointer per note, not one copy
//! of the vault's text.
//!
//! Search combines terms with AND. It understands bare words, `"exact phrases"`, `/regex/`,
//! `tag:#tag`, `path:folder` and `file:name`, and [`SearchOptions::match_case`] makes the text
//! terms match the case they are written in.

mod fold;
mod links;
mod note;
mod paths;
mod quick;
mod search;
mod tags;
mod text;

pub use core_markdown::LinkOccurrence;
pub use links::{Backlink, UnlinkedScan, UnresolvedLink};
pub use note::{Heading, Note, NoteData};
pub use paths::name_keys;
pub use quick::QuickMatch;
pub use search::{QueryError, SearchHit, SearchOptions, SearchSession, Snippet};
pub use tags::{TagCount, canonical_tag};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use core_vault::VaultPath;

use crate::fold::fold;
use crate::paths::{PathIndex, target_name_keys};

#[cfg(not(target_arch = "wasm32"))]
fn build_notes(items: Vec<(VaultPath, String)>) -> Vec<Note> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    if threads < 2 || items.len() < 64 {
        return items
            .into_iter()
            .map(|(path, source)| Note::build(path, &source))
            .collect();
    }
    build_chunked(&items, items.len().div_ceil(threads), |_| true)
}

#[cfg(not(target_arch = "wasm32"))]
fn build_part(part: &[(VaultPath, String)]) -> Vec<Note> {
    part.iter()
        .map(|(path, source)| Note::build(path.clone(), source))
        .collect()
}

/// Parses `items` in chunks of `chunk`, one thread per chunk, keeping chunk order. A chunk whose
/// thread cannot be created (`allow_spawn` false, or the OS refuses) is parsed on this thread.
#[cfg(not(target_arch = "wasm32"))]
fn build_chunked(
    items: &[(VaultPath, String)],
    chunk: usize,
    allow_spawn: impl Fn(usize) -> bool,
) -> Vec<Note> {
    std::thread::scope(|scope| {
        let mut pending = Vec::new();
        for (number, part) in items.chunks(chunk).enumerate() {
            let handle = allow_spawn(number)
                .then(|| {
                    std::thread::Builder::new()
                        .spawn_scoped(scope, move || build_part(part))
                        .ok()
                })
                .flatten();
            pending.push((part, handle));
        }
        pending
            .into_iter()
            .flat_map(|(part, handle)| match handle {
                Some(handle) => handle.join().expect("a note build does not panic"),
                None => build_part(part),
            })
            .collect()
    })
}

#[cfg(target_arch = "wasm32")]
fn build_notes(items: Vec<(VaultPath, String)>) -> Vec<Note> {
    items
        .into_iter()
        .map(|(path, source)| Note::build(path, &source))
        .collect()
}

// Search sessions can outlive an index or see different edits to cloned snapshots.
static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);

/// In-memory index over the notes of one vault.
#[derive(Clone, Debug, Default)]
pub struct Index {
    /// Notes by path, so iteration and results are stable between runs.
    pub(crate) notes: BTreeMap<VaultPath, Note>,
    /// Resolution index for every path. Shared with clones until the path set changes.
    pub(crate) paths: Arc<PathIndex>,
    /// Folded link target -> the notes that hold that target. Shared until links change.
    pub(crate) sources_by_target: Arc<HashMap<String, BTreeSet<VaultPath>>>,
    /// Folded link basename, with and without one `.md` -> the folded targets it can name.
    pub(crate) targets_by_name: Arc<HashMap<String, BTreeSet<String>>>,
    /// Bumped on every change, so views can cache what they derive from the index.
    revision: u64,
}

impl Index {
    /// An empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of notes in the index.
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Whether the index holds no notes.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// An identifier for this snapshot, shared by its clones until they change.
    ///
    /// Views derive lists from the index; caching them by revision keeps a rebuild to the frames
    /// where the vault actually changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether a note is indexed under `path`.
    pub fn contains(&self, path: &VaultPath) -> bool {
        self.notes.contains_key(path)
    }

    /// The indexed record for `path`.
    pub fn note(&self, path: &VaultPath) -> Option<&Note> {
        self.notes.get(path)
    }

    /// Notes in path order.
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.values()
    }

    /// Paths of the indexed notes, in order.
    pub fn paths(&self) -> impl Iterator<Item = &VaultPath> {
        self.notes.keys()
    }

    /// Resolve a link target as written, without its heading and alias, from `source`.
    ///
    /// Relative targets use the source's folder. Slash-qualified targets match a path suffix only.
    /// Otherwise an exact vault path wins, with or without `.md`, and then a file stem. An
    /// ambiguous stem prefers the source's folder, then the shortest path.
    pub fn resolve(&self, source: &VaultPath, target: &str) -> Option<&VaultPath> {
        self.paths.resolve(source, target)
    }

    /// Add a note, or replace the record of an existing path.
    ///
    /// `source` is the whole Markdown file, frontmatter included.
    pub fn upsert(&mut self, path: VaultPath, source: &str) {
        let note = Note::build(path, source);
        self.insert_note(note);
    }

    /// Add a note built with [`Note::build`], or replace the record of an existing path.
    pub fn insert(&mut self, note: Note) {
        self.insert_note(note);
    }

    /// Index many notes at once. The result equals calling [`Index::upsert`] for each item in
    /// order, but parsing runs on several threads where the target has them.
    pub fn from_sources(items: Vec<(VaultPath, String)>) -> Self {
        let mut index = Self::new();
        for note in build_notes(items) {
            index.insert_note(note);
        }
        index
    }

    /// Index notes whose text the caller already shares.
    ///
    /// Each record keeps the [`Arc`] it was given instead of copying the text, so a caller that
    /// materializes a vault as shared strings pays for that text once. Parsing runs on this
    /// thread; a native caller with many notes can build them with [`Note::build_shared`] on
    /// worker threads and insert the results here.
    pub fn from_shared_sources(items: Vec<(VaultPath, Arc<str>)>) -> Self {
        let mut index = Self::new();
        for (path, source) in items {
            index.insert_note(Note::build_shared(path, source));
        }
        index
    }

    fn insert_note(&mut self, note: Note) {
        self.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
        let path = note.path.clone();
        let previous = self.notes.remove(&path);
        if previous.is_none() {
            Arc::make_mut(&mut self.paths).insert(&path);
        }
        match previous {
            // The link maps only depend on the folded targets, so replacing a record that keeps
            // them leaves both maps shared with the previous snapshot. Saves do this constantly.
            Some(previous) if same_link_targets(&previous, &note) => {}
            Some(previous) => {
                self.detach_links(&path, &previous);
                self.attach_links(&path, &note);
            }
            None => self.attach_links(&path, &note),
        }
        self.notes.insert(path, note);
    }

    /// Remove a note. Returns whether it was indexed.
    ///
    /// Links that pointed at it stay in the other notes and become unresolved.
    pub fn remove(&mut self, path: &VaultPath) -> bool {
        let Some(note) = self.notes.remove(path) else {
            return false;
        };
        self.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
        Arc::make_mut(&mut self.paths).remove(path);
        self.detach_links(path, &note);
        true
    }

    /// Move a note from one path to another, replacing the destination when it exists.
    ///
    /// This is watcher bookkeeping: the note is rebuilt under the new path, so its title and
    /// quick-switch data follow the file name, but no source text is changed. Link targets resolve
    /// against the new paths, so links that named the old file by path become unresolved while
    /// stem and folder-local matches keep working. An app-level rename workflow that wants to
    /// rewrite links instead can read them from [`Index::inbound_occurrences`].
    pub fn rename(&mut self, from: &VaultPath, to: VaultPath) -> bool {
        if &to == from {
            return self.notes.contains_key(from);
        }
        let Some(note) = self.notes.remove(from) else {
            return false;
        };
        self.revision = NEXT_REVISION.fetch_add(1, Ordering::Relaxed);
        Arc::make_mut(&mut self.paths).remove(from);
        self.detach_links(from, &note);
        if let Some(replaced) = self.notes.remove(&to) {
            Arc::make_mut(&mut self.paths).remove(&to);
            self.detach_links(&to, &replaced);
        }
        // Rebuild under the new path so the title and quick-switch data follow the file name.
        let rebuilt = Note::build(to.clone(), note.source());
        Arc::make_mut(&mut self.paths).insert(&to);
        self.attach_links(&to, &rebuilt);
        self.notes.insert(to, rebuilt);
        true
    }

    fn attach_links(&mut self, path: &VaultPath, note: &Note) {
        if !has_link_targets(note) {
            return;
        }
        let sources = Arc::make_mut(&mut self.sources_by_target);
        let names = Arc::make_mut(&mut self.targets_by_name);
        for link in &note.links {
            let target = fold(&link.target);
            if target.is_empty() {
                continue;
            }
            sources
                .entry(target.clone())
                .or_default()
                .insert(path.clone());
            for key in target_name_keys(&target) {
                names.entry(key).or_default().insert(target.clone());
            }
        }
    }

    fn detach_links(&mut self, path: &VaultPath, note: &Note) {
        if !has_link_targets(note) {
            return;
        }
        let sources = Arc::make_mut(&mut self.sources_by_target);
        let names = Arc::make_mut(&mut self.targets_by_name);
        for link in &note.links {
            let target = fold(&link.target);
            if target.is_empty() {
                continue;
            }
            let empty = match sources.get_mut(&target) {
                Some(set) => {
                    set.remove(path);
                    set.is_empty()
                }
                None => false,
            };
            if !empty {
                continue;
            }
            sources.remove(&target);
            for key in target_name_keys(&target) {
                let unused = match names.get_mut(&key) {
                    Some(targets) => {
                        targets.remove(&target);
                        targets.is_empty()
                    }
                    None => false,
                };
                if unused {
                    names.remove(&key);
                }
            }
        }
    }
}

/// Whether two records of the same path hold the same link targets, so the derived link maps
/// keep the entries they already have for both.
fn same_link_targets(previous: &Note, next: &Note) -> bool {
    previous.links.len() == next.links.len()
        && previous
            .links
            .iter()
            .zip(&next.links)
            .all(|(before, after)| before.target == after.target)
}

/// Whether any link occurrence names a target. A heading-only link (`[[#section]]`) folds to an
/// empty target and never reaches the link maps, so a note that only has those does not copy them.
fn has_link_targets(note: &Note) -> bool {
    note.links.iter().any(|link| !link.target.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    #[test]
    fn upsert_replaces_the_record_and_its_links() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "See [[First]] and #one.\n");
        index.upsert(path("First.md"), "");
        index.upsert(path("Second.md"), "");
        assert_eq!(index.backlinks(&path("First.md")).len(), 1);

        index.upsert(path("Note.md"), "See [[Second]] and #two.\n");
        assert!(index.backlinks(&path("First.md")).is_empty());
        assert_eq!(index.backlinks(&path("Second.md")).len(), 1);
        assert!(index.unresolved_links().is_empty());
        assert_eq!(index.note(&path("Note.md")).unwrap().tags, ["two"]);
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn clone_shares_the_record_but_not_later_changes() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "See [[First]] and #one.\n");
        index.upsert(path("First.md"), "#one\n");
        let snapshot = index.clone();

        index.upsert(path("Note.md"), "See [[Second]].\n");
        index.upsert(path("Second.md"), "");
        assert!(index.remove(&path("First.md")));
        index.rename(&path("Second.md"), path("Moved.md"));

        assert_eq!(snapshot.len(), 2);
        assert_eq!(
            snapshot.note(&path("Note.md")).unwrap().source(),
            "See [[First]] and #one.\n"
        );
        assert_eq!(snapshot.note(&path("Note.md")).unwrap().tags, ["one"]);
        assert_eq!(snapshot.backlinks(&path("First.md")).len(), 1);
        assert_eq!(
            snapshot.resolve(&path("Note.md"), "First"),
            Some(&path("First.md"))
        );
        assert!(snapshot.note(&path("Second.md")).is_none());
        assert!(snapshot.note(&path("Moved.md")).is_none());
        assert!(snapshot.unresolved_links().is_empty());
    }

    #[test]
    fn replacing_a_note_that_keeps_its_links_keeps_them_indexed() {
        let mut index = Index::new();
        index.upsert(
            path("Note.md"),
            "See [[First|alias]] and [[First#heading]].\n",
        );
        index.upsert(path("First.md"), "");
        let before = index.backlinks(&path("First.md")).len();

        index.upsert(
            path("Note.md"),
            "Rewritten prose, still [[First|alias]] [[First#other]].\n",
        );
        assert_eq!(before, 2);
        assert_eq!(index.backlinks(&path("First.md")).len(), before);
        assert_eq!(index.backlink_count(&path("First.md")), before);
        assert!(index.unresolved_links().is_empty());
        assert_eq!(
            index.resolve(&path("Note.md"), "First"),
            Some(&path("First.md"))
        );
    }

    #[test]
    fn revision_changes_with_index_mutations() {
        let mut index = Index::new();
        let start = index.revision();
        index.upsert(path("One.md"), "Body.\n");
        let after_upsert = index.revision();
        assert!(after_upsert > start, "an upsert invalidates derived views");
        index.upsert(path("One.md"), "Body.\n");
        assert!(index.revision() > after_upsert, "a replacement counts too");
        let before_remove = index.revision();
        assert!(index.remove(&path("One.md")));
        assert!(index.revision() > before_remove);
        let before_missing = index.revision();
        assert!(!index.remove(&path("Missing.md")));
        assert_eq!(
            index.revision(),
            before_missing,
            "a no-op keeps the caches valid"
        );
        index.upsert(path("Two.md"), "Body.\n");
        let before_rename = index.revision();
        assert!(index.rename(&path("Two.md"), path("Three.md")));
        assert!(index.revision() > before_rename);
        let after_rename = index.revision();
        assert!(index.rename(&path("Three.md"), path("Three.md")));
        assert_eq!(index.revision(), after_rename, "a no-op rename keeps it");
    }

    #[test]
    fn remove_drops_the_note_and_leaves_links_unresolved() {
        let mut index = Index::new();
        index.upsert(path("Note.md"), "See [[Gone]].\n");
        index.upsert(path("Gone.md"), "#gone\n");

        assert!(index.remove(&path("Gone.md")));
        assert!(!index.remove(&path("Gone.md")));
        assert!(!index.contains(&path("Gone.md")));
        assert_eq!(index.unresolved_links().len(), 1);
        assert!(index.tags().is_empty());
    }

    #[test]
    fn rename_keeps_links_that_match_the_stem() {
        let mut index = Index::new();
        index.upsert(path("Pitches/Note.md"), "Body.\n");
        index.upsert(path("Daily/One.md"), "See [[Note]].\n");
        assert_eq!(index.backlinks(&path("Pitches/Note.md")).len(), 1);

        assert!(index.rename(&path("Pitches/Note.md"), path("Archive/Note.md")));
        assert!(!index.contains(&path("Pitches/Note.md")));
        assert_eq!(index.backlinks(&path("Archive/Note.md")).len(), 1);
        assert!(index.backlinks(&path("Pitches/Note.md")).is_empty());
        assert_eq!(
            index.note(&path("Archive/Note.md")).unwrap().path.as_str(),
            "Archive/Note.md"
        );
    }

    #[test]
    fn rename_to_a_new_stem_makes_links_unresolved() {
        let mut index = Index::new();
        index.upsert(path("Notes/Old.md"), "Body.\n");
        index.upsert(path("Daily/One.md"), "See [[Old]] and [[Notes/Old]].\n");

        assert!(index.rename(&path("Notes/Old.md"), path("Notes/New.md")));
        assert_eq!(index.unresolved_links().len(), 2);
        assert_eq!(index.resolve(&path("Daily/One.md"), "Old"), None);
    }

    #[test]
    fn rename_rebuilds_the_title_for_the_quick_switcher() {
        let mut index = Index::new();
        index.upsert(path("Notes/Old.md"), "#old\n\nBody.\n");
        assert_eq!(
            index.quick_switch("old", 1)[0].path.as_str(),
            "Notes/Old.md"
        );

        assert!(index.rename(&path("Notes/Old.md"), path("Notes/New name.md")));
        let note = index
            .note(&path("Notes/New name.md"))
            .expect("the note moved");
        assert_eq!(note.title, "New name");
        assert_eq!(note.tags, ["old"]);
        assert_eq!(note.source(), "#old\n\nBody.\n");
        assert_eq!(
            index.quick_switch("new name", 1)[0].path.as_str(),
            "Notes/New name.md"
        );
    }

    #[test]
    fn rename_into_an_existing_path_replaces_it() {
        let mut index = Index::new();
        index.upsert(path("One.md"), "one\n");
        index.upsert(path("Two.md"), "two\n");
        assert!(index.rename(&path("One.md"), path("Two.md")));
        assert_eq!(index.len(), 1);
        assert_eq!(index.note(&path("Two.md")).unwrap().source(), "one\n");
        assert!(!index.rename(&path("Missing.md"), path("Three.md")));
    }
}

#[cfg(test)]
mod from_sources_tests {
    use super::*;

    fn path(value: &str) -> VaultPath {
        VaultPath::new(value).unwrap()
    }

    #[test]
    fn shared_sources_keep_the_callers_text() {
        let source: Arc<str> = Arc::from("# One\n\nSee [[Two]] and #tag.\n");
        let index = Index::from_shared_sources(vec![(path("One.md"), source.clone())]);

        let note = index.note(&path("One.md")).expect("the note is indexed");
        assert_eq!(note.source(), &*source);
        assert_eq!(
            note.source().as_ptr(),
            source.as_ptr(),
            "the record shares the caller's allocation instead of copying it"
        );
        assert_eq!(note.links[0].target, "Two");
        assert_eq!(note.tags, ["tag"]);
    }

    #[test]
    fn failed_thread_creation_falls_back_in_order() {
        let items: Vec<(VaultPath, String)> = (0..50)
            .map(|n| {
                (
                    VaultPath::new(&format!("N{n:02}.md")).unwrap(),
                    format!("# {n}\n"),
                )
            })
            .collect();
        let notes = build_chunked(&items, 7, |chunk| chunk % 2 == 0);
        let paths: Vec<_> = notes.iter().map(|note| note.path.as_str()).collect();
        let expected: Vec<_> = items.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(paths, expected);
    }

    #[test]
    fn matches_sequential_upserts() {
        let items: Vec<(VaultPath, String)> = (0..200)
            .map(|n| {
                (
                    VaultPath::new(&format!("Dir{}/Note{n}.md", n % 7)).unwrap(),
                    format!(
                        "# Note {n}\n\nSee [[Note{}]] #tag{}\n",
                        (n + 1) % 200,
                        n % 5
                    ),
                )
            })
            .collect();
        let mut sequential = Index::new();
        for (path, source) in &items {
            sequential.upsert(path.clone(), source);
        }
        let batched = Index::from_sources(items);
        assert_eq!(batched.len(), sequential.len());
        assert!(batched.paths().eq(sequential.paths()));
        let source = VaultPath::new("Dir0/Note0.md").unwrap();
        assert_eq!(
            batched.resolve(&source, "Note1"),
            sequential.resolve(&source, "Note1")
        );
        assert_eq!(
            batched.note(&source).map(|n| n.tags.clone()),
            sequential.note(&source).map(|n| n.tags.clone())
        );
    }
}
