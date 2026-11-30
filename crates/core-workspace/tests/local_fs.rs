//! Workspace behavior against a real folder.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::fs;
use std::path::Path;

use core_vault::LocalFs;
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
