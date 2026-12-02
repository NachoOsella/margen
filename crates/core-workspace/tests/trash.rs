//! Trash inspection and non-clobbering restore against a real folder.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::fs;
use std::path::Path;

use core_vault::{LocalFs, Storage, VaultError};
use core_workspace::{Workspace, WorkspaceError};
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

#[test]
fn a_vault_without_deletions_has_an_empty_trash() {
    let (_directory, storage) = open_vault();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(block_on(workspace.list_trash()).unwrap().is_empty());
}

#[test]
fn lists_deleted_files_and_folders_and_restores_them_by_original_path() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "A.md", "# A\n");
    write(root, "Notes/B.md", "# B\n");
    let mut workspace = block_on(Workspace::load(storage)).unwrap();

    block_on(workspace.delete(&path("A.md"))).unwrap();
    block_on(workspace.delete(&path("Notes"))).unwrap();

    let trash = block_on(workspace.list_trash()).unwrap();
    assert_eq!(trash.len(), 2);
    assert_eq!(trash[0].original(), &path("A.md"));
    assert!(!trash[0].is_dir());
    assert_eq!(trash[1].original(), &path("Notes"));
    assert!(trash[1].is_dir());
    assert!(!workspace.contains(&path("A.md")));
    assert!(!workspace.contains(&path("Notes")));

    let restored = block_on(workspace.restore_trashed(&trash[0], &path("Archive/A.md"))).unwrap();
    assert_eq!(restored, path("Archive/A.md"));
    assert_eq!(
        fs::read_to_string(root.join("Archive/A.md")).unwrap(),
        "# A\n"
    );
    assert!(workspace.contains(&restored));
    assert_eq!(
        workspace.index().note(&restored).unwrap().title.as_str(),
        "A"
    );

    let restored = block_on(workspace.restore_trashed(&trash[1], &path("Restored"))).unwrap();
    assert_eq!(restored, path("Restored"));
    assert_eq!(workspace.is_dir(&restored), Some(true));
    assert_eq!(
        fs::read_to_string(root.join("Restored/B.md")).unwrap(),
        "# B\n"
    );
    assert!(workspace.contains(&path("Restored/B.md")));
    assert!(block_on(workspace.list_trash()).unwrap().is_empty());
}

#[test]
fn restoring_over_a_live_note_uses_a_free_name_and_keeps_both_versions() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "A.md", "trashed version");
    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    block_on(workspace.delete(&path("A.md"))).unwrap();
    // Another editor creates the note again after the deletion.
    write(root, "A.md", "live version");

    let trash = block_on(workspace.list_trash()).unwrap();
    let restored = block_on(workspace.restore_trashed(&trash[0], &path("A.md"))).unwrap();

    assert_eq!(restored, path("A 1.md"));
    assert_eq!(
        fs::read_to_string(root.join("A.md")).unwrap(),
        "live version"
    );
    assert_eq!(
        fs::read_to_string(root.join("A 1.md")).unwrap(),
        "trashed version"
    );
    assert!(workspace.contains(&path("A.md")));
    assert!(workspace.contains(&path("A 1.md")));
    assert_eq!(workspace.index().len(), 2);
}

#[test]
fn restoring_a_folder_over_a_live_folder_uses_a_free_name() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Notes/B.md", "# Trashed\n");
    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    block_on(workspace.delete(&path("Notes"))).unwrap();
    write(root, "Notes/Live.md", "# Live\n");

    let trash = block_on(workspace.list_trash()).unwrap();
    let restored = block_on(workspace.restore_trashed(&trash[0], &path("Notes"))).unwrap();

    assert_eq!(restored, path("Notes 1"));
    assert_eq!(
        fs::read_to_string(root.join("Notes/Live.md")).unwrap(),
        "# Live\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("Notes 1/B.md")).unwrap(),
        "# Trashed\n"
    );
    assert!(workspace.contains(&path("Notes 1/B.md")));
    assert_eq!(workspace.is_dir(&path("Notes 1")), Some(true));
}

#[test]
fn an_original_displaced_by_a_save_is_not_listed_as_a_deletion() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "Note.md", "old");
    block_on(storage.replace_if(&path("Note.md"), b"old", b"new")).unwrap();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(block_on(workspace.list_trash()).unwrap().is_empty());
    assert_eq!(fs::read_to_string(root.join("Note.md")).unwrap(), "new");
}

#[test]
fn a_legacy_bucket_without_a_manifest_is_listed_and_restorable() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    fs::create_dir_all(root.join(".trash/1000000000-1-0/Notes")).unwrap();
    fs::write(
        root.join(".trash/1000000000-1-0/Notes/Legacy.md"),
        "# Legacy\n",
    )
    .unwrap();
    let mut workspace = block_on(Workspace::load(storage)).unwrap();

    let trash = block_on(workspace.list_trash()).unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].original(), &path("Notes"));
    assert!(trash[0].is_dir());

    let restored = block_on(workspace.restore_trashed(&trash[0], &path("Imported"))).unwrap();
    assert_eq!(restored, path("Imported"));
    assert_eq!(
        fs::read_to_string(root.join("Imported/Legacy.md")).unwrap(),
        "# Legacy\n"
    );
    assert!(workspace.contains(&path("Imported/Legacy.md")));
}

#[test]
fn foreign_folders_under_the_trash_are_ignored() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    fs::create_dir_all(root.join(".trash/2026-course")).unwrap();
    fs::write(root.join(".trash/2026-course/Note.md"), "theirs").unwrap();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(block_on(workspace.list_trash()).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(root.join(".trash/2026-course/Note.md")).unwrap(),
        "theirs"
    );
}

#[test]
fn a_second_restore_of_the_same_item_is_not_found() {
    let (directory, storage) = open_vault();
    write(directory.path(), "A.md", "# A\n");
    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    block_on(workspace.delete(&path("A.md"))).unwrap();
    let trash = block_on(workspace.list_trash()).unwrap();

    block_on(workspace.restore_trashed(&trash[0], &path("A.md"))).unwrap();
    let error = block_on(workspace.restore_trashed(&trash[0], &path("A.md"))).unwrap_err();

    assert!(matches!(
        error,
        WorkspaceError::Vault(VaultError::NotFound { .. })
    ));
}

#[test]
fn restore_refuses_the_trash_and_hidden_paths_without_moving_anything() {
    let (directory, storage) = open_vault();
    let root = directory.path();
    write(root, "A.md", "# A\n");
    let mut workspace = block_on(Workspace::load(storage)).unwrap();
    block_on(workspace.delete(&path("A.md"))).unwrap();
    let trash = block_on(workspace.list_trash()).unwrap();

    for target in [path(".trash/Back.md"), path(".app/Back.md")] {
        let error = block_on(workspace.restore_trashed(&trash[0], &target)).unwrap_err();
        assert!(matches!(
            error,
            WorkspaceError::Vault(VaultError::InvalidPath { .. })
        ));
    }

    assert!(!workspace.contains(&path(".trash")));
    assert_eq!(block_on(workspace.list_trash()).unwrap().len(), 1);
    let restored = block_on(workspace.restore_trashed(&trash[0], &path("Back.md"))).unwrap();
    assert_eq!(restored, path("Back.md"));
    assert_eq!(fs::read_to_string(root.join("Back.md")).unwrap(), "# A\n");
}

#[test]
fn a_symlinked_trash_is_refused() {
    #[cfg(unix)]
    {
        let (directory, storage) = open_vault();
        let root = directory.path();
        let outside = TempDir::new().unwrap();
        fs::create_dir(outside.path().join("2026")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join(".trash")).unwrap();
        let workspace = block_on(Workspace::load(storage)).unwrap();

        let error = block_on(workspace.list_trash()).unwrap_err();

        assert!(matches!(
            error,
            WorkspaceError::Vault(VaultError::Symlink { .. })
        ));
        assert!(outside.path().join("2026").exists());
    }
}
