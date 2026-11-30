//! Loading a vault and folding changes made outside the app into the index.

mod support;

use core_workspace::{Change, Workspace};
use support::{MemoryStorage, block_on, path};

#[test]
fn load_lists_notes_and_builds_the_index() {
    let storage = MemoryStorage::new()
        .with_file(
            ".app/settings.toml",
            "[daily_notes]\nfolder = \"Daily\"\n\n[files]\nattachment_folder = \"Assets\"\n",
        )
        .with_file("Welcome.md", "See [[Pitches/Example]] and #welcome.\n")
        .with_file("Pitches/Example.md", "# Example\n")
        .with_file("Assets/image.png", "png");

    let workspace = block_on(Workspace::load(storage.clone())).unwrap();

    assert_eq!(workspace.index().len(), 2);
    assert_eq!(
        workspace
            .index()
            .backlink_count(&path("Pitches/Example.md")),
        1
    );
    assert!(workspace.contains(&path("Welcome.md")));
    assert!(workspace.contains(&path("Assets/image.png")));
    assert_eq!(workspace.is_dir(&path("Pitches")), Some(true));
    assert_eq!(workspace.is_dir(&path("Welcome.md")), Some(false));
    assert_eq!(workspace.settings().daily_notes.folder, "Daily");
    assert_eq!(workspace.settings().files.attachment_folder, "Assets");
}

#[test]
fn load_keeps_notes_that_are_not_utf8_out_of_the_index() {
    let storage = MemoryStorage::new()
        .with_file_bytes("Binary.md", &[0xff, 0xfe, 0x00])
        .with_file("Text.md", "Body.\n");

    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert_eq!(workspace.index().len(), 1);
    assert!(workspace.contains(&path("Binary.md")));
    assert!(!workspace.index().contains(&path("Binary.md")));
}

#[test]
fn apply_folds_created_modified_and_deleted_notes_into_the_index() {
    let storage = MemoryStorage::new().with_file("Note.md", "#note\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    storage.write("Other.md", "See [[Note]].\n");
    block_on(workspace.apply(&[Change::Created(path("Other.md"))])).unwrap();
    assert!(workspace.index().contains(&path("Other.md")));
    assert_eq!(workspace.index().backlink_count(&path("Note.md")), 1);

    storage.write("Note.md", "Body #changed\n");
    block_on(workspace.apply(&[Change::Modified(path("Note.md"))])).unwrap();
    assert_eq!(
        workspace.index().note(&path("Note.md")).unwrap().tags,
        ["changed"]
    );

    storage.remove("Other.md");
    block_on(workspace.apply(&[Change::Deleted(path("Other.md"))])).unwrap();
    assert!(!workspace.index().contains(&path("Other.md")));
    assert!(!workspace.contains(&path("Other.md")));
}

#[test]
fn apply_treats_a_modified_missing_note_and_a_deleted_folder_as_removals() {
    let storage = MemoryStorage::new()
        .with_file("Note.md", "Body.\n")
        .with_file("Notes/A.md", "A.\n")
        .with_file("Notes/Sub/B.md", "B.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    storage.remove("Note.md");
    block_on(workspace.apply(&[Change::Modified(path("Note.md"))])).unwrap();
    assert!(!workspace.index().contains(&path("Note.md")));

    block_on(workspace.apply(&[Change::Deleted(path("Notes"))])).unwrap();
    assert!(!workspace.contains(&path("Notes")));
    assert_eq!(workspace.is_dir(&path("Notes/Sub")), None);
    assert!(!workspace.index().contains(&path("Notes/A.md")));
    assert!(!workspace.index().contains(&path("Notes/Sub/B.md")));
}

#[test]
fn apply_follows_an_external_rename_without_rewriting_links() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "# Old\n")
        .with_file("Daily/One.md", "[[Notes/Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    storage.rename_external("Notes/Old.md", "Archive/New.md");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("Notes/Old.md"),
        to: path("Archive/New.md"),
    }]))
    .unwrap();

    assert!(workspace.index().contains(&path("Archive/New.md")));
    assert!(!workspace.index().contains(&path("Notes/Old.md")));
    assert_eq!(
        workspace
            .index()
            .note(&path("Archive/New.md"))
            .unwrap()
            .title,
        "New"
    );
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Notes/Old]]\n");
    assert_eq!(workspace.index().unresolved_links().len(), 1);
}

#[test]
fn apply_moves_every_note_below_a_renamed_folder() {
    let storage = MemoryStorage::new()
        .with_file("Notes/A.md", "A.\n")
        .with_file("Notes/Sub/B.md", "B.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    storage.write("Archive/A.md", "A.\n");
    storage.write("Archive/Sub/B.md", "B.\n");
    storage.remove("Notes/A.md");
    storage.remove("Notes/Sub/B.md");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("Notes"),
        to: path("Archive"),
    }]))
    .unwrap();

    assert_eq!(workspace.index().len(), 2);
    assert!(workspace.index().contains(&path("Archive/A.md")));
    assert!(workspace.index().contains(&path("Archive/Sub/B.md")));
    assert_eq!(workspace.is_dir(&path("Archive/Sub")), Some(true));
    assert!(!workspace.contains(&path("Notes/A.md")));
}

#[test]
fn apply_reads_the_destination_contents_after_a_rename() {
    let storage = MemoryStorage::new().with_file("Notes/Old.md", "old\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    // The move also edits the note under its new path.
    storage.write("Archive/New.md", "new #tag\n");
    storage.remove("Notes/Old.md");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("Notes/Old.md"),
        to: path("Archive/New.md"),
    }]))
    .unwrap();

    let note = workspace.index().note(&path("Archive/New.md")).unwrap();
    assert_eq!(note.source(), "new #tag\n");
    assert_eq!(note.tags, ["tag"]);
}

#[test]
fn apply_indexes_a_type_change_to_markdown_and_drops_the_reverse() {
    let storage = MemoryStorage::new()
        .with_file("Raw.txt", "Plain text.\n")
        .with_file("Note.md", "Body.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    assert!(!workspace.index().contains(&path("Raw.txt")));

    storage.rename_external("Raw.txt", "Raw.md");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("Raw.txt"),
        to: path("Raw.md"),
    }]))
    .unwrap();
    assert_eq!(
        workspace.index().note(&path("Raw.md")).unwrap().source(),
        "Plain text.\n"
    );

    storage.rename_external("Note.md", "Note.txt");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("Note.md"),
        to: path("Note.txt"),
    }]))
    .unwrap();
    assert!(!workspace.index().contains(&path("Note.txt")));
    assert!(!workspace.index().contains(&path("Note.md")));
    assert!(workspace.contains(&path("Note.txt")));
}

#[test]
fn rescan_reconciles_notes_and_attachments_after_lost_events() {
    let storage = MemoryStorage::new()
        .with_file("A.md", "Body #one\n")
        .with_file("B.md", "Gone.\n")
        .with_file("Asset.png", "png");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    storage.write("A.md", "Body #two\n");
    storage.write("C.md", "See [[A]].\n");
    storage.remove("B.md");
    storage.write("New.png", "png");
    block_on(workspace.apply(&[Change::Rescan])).unwrap();

    assert_eq!(workspace.index().note(&path("A.md")).unwrap().tags, ["two"]);
    assert!(workspace.index().contains(&path("C.md")));
    assert!(!workspace.index().contains(&path("B.md")));
    assert!(!workspace.contains(&path("B.md")));
    assert!(workspace.contains(&path("New.png")));
    assert_eq!(workspace.index().backlink_count(&path("A.md")), 1);
}
