//! Workspace behavior against a real folder.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_index::Index;
use core_vault::{Entry, LocalFs, Storage};
use core_workspace::{Change, Timestamp, Workspace};
use support::{block_on, path};
use tempfile::TempDir;

fn open_vault() -> (TempDir, LocalFs) {
    let directory = TempDir::new().expect("a temporary folder");
    let storage = LocalFs::open(directory.path()).expect("the temporary folder is a vault");
    (directory, storage)
}

fn write(root: &Path, path: &str, contents: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().expect("a folder")).expect("the parent folder");
    fs::write(full, contents).expect("the test file");
}

fn temporary_files(folder: &Path) -> usize {
    fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .ends_with(".tmp")
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn load_rename_and_daily_note_work_on_a_real_folder() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Notes/Old.md", "# Old\n");
    write(root, "Daily/One.md", "[[Notes/Old]]\n");
    write(
        root,
        ".app/settings.toml",
        "[daily_notes]\nfolder = \"Journal\"\ndate_format = \"YYYY-MM-DD\"\n\n\
         [files]\nattachment_folder = \"Assets\"\n",
    );

    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    assert_eq!(workspace.index().len(), 2);

    let report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();
    assert_eq!(report.rewritten, vec![path("Daily/One.md")]);
    assert_eq!(
        fs::read_to_string(root.join("Archive/New.md")).unwrap(),
        "# Old\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("Daily/One.md")).unwrap(),
        "[[Archive/New]]\n"
    );
    assert_eq!(temporary_files(&root.join("Daily")), 0);

    assert_eq!(
        workspace.attachment_path("photo.png").unwrap().as_str(),
        "Assets/photo.png"
    );

    let daily = block_on(workspace.daily_note(Timestamp::from_unix_seconds(0))).unwrap();
    assert!(daily.created);
    assert_eq!(daily.path.as_str(), "Journal/1970-01-01.md");
    assert_eq!(
        fs::read_to_string(root.join("Journal/1970-01-01.md")).unwrap(),
        ""
    );
}

#[test]
fn apply_follows_edits_made_by_another_editor() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Note.md", "Body.\n");

    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    write(root, "External.md", "See [[Note]].\n");
    block_on(workspace.apply(&[Change::Created(path("External.md"))])).unwrap();
    assert_eq!(workspace.index().backlink_count(&path("Note.md")), 1);

    fs::remove_file(root.join("External.md")).unwrap();
    block_on(workspace.apply(&[Change::Deleted(path("External.md"))])).unwrap();
    assert!(!workspace.contains(&path("External.md")));
}

#[test]
fn create_and_delete_change_the_folder_on_disk() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    let mut workspace = block_on(Workspace::load(storage)).unwrap();

    let folder = block_on(workspace.create_folder(None)).unwrap();
    assert_eq!(folder.as_str(), "Untitled");
    assert!(root.join("Untitled").is_dir());

    let note = block_on(workspace.create_note(Some(&folder))).unwrap();
    assert_eq!(note.as_str(), "Untitled/Untitled.md");
    assert!(root.join("Untitled/Untitled.md").is_file());

    block_on(workspace.delete(&note)).unwrap();
    assert!(!root.join("Untitled/Untitled.md").exists());
    assert!(root.join(".trash").is_dir());
}

/// Reads the vault the way the window does before it hands the index to the worker: list, then
/// read every Markdown note.
fn read_vault(storage: &LocalFs) -> (Arc<Index>, Vec<Entry>) {
    let listed = block_on(storage.list()).unwrap();
    let sources = listed
        .iter()
        .filter(|entry| entry.is_file() && entry.path.is_markdown())
        .filter_map(|entry| {
            block_on(storage.read_to_string(&entry.path))
                .ok()
                .map(|source| (entry.path.clone(), source))
        })
        .collect();
    (Arc::new(Index::from_sources(sources)), listed)
}

/// Moves a file's modification time to a fixed point, so a test never depends on how fast two
/// writes follow each other.
fn stamp(path: &Path, at: SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("the note opens")
        .set_modified(at)
        .expect("the time is set");
}

#[test]
fn a_seeded_index_rereads_a_same_size_edit_the_listing_cannot_clear() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Note.md", "first\n");
    let (seed, listed) = read_vault(&storage);

    // The external edit keeps the byte count, so only the modification time shows it.
    write(root, "Note.md", "other\n");
    stamp(
        &root.join("Note.md"),
        UNIX_EPOCH + Duration::from_secs(2_000_000),
    );

    let workspace = block_on(Workspace::load_seeded(storage, seed, listed)).unwrap();
    assert_eq!(
        workspace.index().note(&path("Note.md")).unwrap().source(),
        "other\n"
    );
}

#[test]
fn a_seeded_index_keeps_the_records_the_listing_proves_untouched() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Kept.md", "kept\n");
    write(root, "Touched.md", "short\n");
    let (seed, listed) = read_vault(&storage);
    let original = seed.clone();

    write(root, "Touched.md", "other\n");
    stamp(
        &root.join("Touched.md"),
        UNIX_EPOCH + Duration::from_secs(2_000_000),
    );

    let workspace = block_on(Workspace::load_seeded(storage, seed, listed)).unwrap();
    assert_eq!(
        workspace
            .index()
            .note(&path("Touched.md"))
            .unwrap()
            .source(),
        "other\n"
    );
    let kept = &path("Kept.md");
    // Unchanged notes keep their shared source instead of allocating new text by reparsing.
    assert!(std::ptr::eq(
        workspace.index().note(kept).unwrap().source(),
        original.note(kept).unwrap().source(),
    ));
}
