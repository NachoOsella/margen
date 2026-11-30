//! Creating and deleting entries, daily notes, templates and attachments.

mod support;

use core_vault::VaultError;
use core_workspace::{Change, Timestamp, Workspace, WorkspaceError};
use support::{MemoryStorage, block_on, path};

#[test]
fn create_note_uses_unique_untitled_names() {
    let storage = MemoryStorage::new();
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let first = block_on(workspace.create_note(None)).unwrap();
    let second = block_on(workspace.create_note(None)).unwrap();
    let third = block_on(workspace.create_note(None)).unwrap();
    let nested = block_on(workspace.create_note(Some(&path("Notes")))).unwrap();

    assert_eq!(first.as_str(), "Untitled.md");
    assert_eq!(second.as_str(), "Untitled 1.md");
    assert_eq!(third.as_str(), "Untitled 2.md");
    assert_eq!(nested.as_str(), "Notes/Untitled.md");
    assert_eq!(storage.file("Untitled.md").unwrap(), "");
    assert_eq!(workspace.is_dir(&path("Notes")), Some(true));
    assert_eq!(workspace.index().len(), 4);
}

#[test]
fn create_folder_uses_unique_names_and_coexists_with_a_note_of_the_same_base() {
    let storage = MemoryStorage::new();
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let first = block_on(workspace.create_folder(None)).unwrap();
    let second = block_on(workspace.create_folder(None)).unwrap();
    let note = block_on(workspace.create_note(None)).unwrap();

    assert_eq!(first.as_str(), "Untitled");
    assert_eq!(second.as_str(), "Untitled 1");
    assert_eq!(workspace.is_dir(&first), Some(true));
    assert_eq!(workspace.is_dir(&second), Some(true));
    assert_eq!(note.as_str(), "Untitled.md");
}

#[test]
fn delete_moves_to_trash_and_drops_the_subtree_from_the_index() {
    let storage = MemoryStorage::new()
        .with_file("Notes/A.md", "#a\n")
        .with_file("Notes/Sub/B.md", "[[A]]\n")
        .with_file("Daily/One.md", "[[Notes/A]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.delete(&path("Notes"))).unwrap();

    assert!(!workspace.contains(&path("Notes")));
    assert_eq!(workspace.is_dir(&path("Notes/Sub")), None);
    assert_eq!(workspace.index().len(), 1);
    assert!(workspace.index().backlinks(&path("Notes/A.md")).is_empty());
    let trashed = storage.trashed();
    assert!(trashed.iter().any(|path| path.ends_with("Notes/A.md")));
    assert!(trashed.iter().any(|path| path.ends_with("Notes/Sub/B.md")));
}

#[test]
fn daily_note_opens_or_creates_with_the_configured_folder_and_template() {
    let storage = MemoryStorage::new()
        .with_file(
            ".app/settings.toml",
            "[daily_notes]\nfolder = \"Daily\"\ndate_format = \"YYYY-MM-DD\"\n\
             template = \"Templates/Daily.md\"\n",
        )
        .with_file(
            "Templates/Daily.md",
            "# {{title}}\n\n{{date:dddd, MMMM D, YYYY}} at {{time}}\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    // 2026-11-29T19:50:00Z, a Sunday.
    let now = Timestamp::from_unix_seconds(1_795_981_800);

    let note = block_on(workspace.daily_note(now)).unwrap();
    assert!(note.created);
    assert_eq!(note.path.as_str(), "Daily/2026-11-29.md");
    assert_eq!(
        storage.file("Daily/2026-11-29.md").unwrap(),
        "# 2026-11-29\n\nSunday, November 29, 2026 at 19:50\n"
    );
    assert_eq!(
        workspace.index().note(&note.path).unwrap().title,
        "2026-11-29"
    );

    let existing = block_on(workspace.daily_note(now)).unwrap();
    assert!(!existing.created);
    assert_eq!(
        storage.file("Daily/2026-11-29.md").unwrap(),
        "# 2026-11-29\n\nSunday, November 29, 2026 at 19:50\n"
    );
}

#[test]
fn daily_note_supports_a_date_format_with_subfolders() {
    let storage = MemoryStorage::new().with_file(
        ".app/settings.toml",
        "[daily_notes]\nfolder = \"Journal\"\ndate_format = \"YYYY/MM/DD\"\n",
    );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    let now = Timestamp::from_unix_seconds(1_795_981_800);

    let note = block_on(workspace.daily_note(now)).unwrap();

    assert_eq!(note.path.as_str(), "Journal/2026/11/29.md");
    assert!(storage.contains("Journal/2026/11/29.md"));
}

#[test]
fn daily_note_fails_without_writing_when_the_template_is_missing() {
    let storage = MemoryStorage::new().with_file(
        ".app/settings.toml",
        "[daily_notes]\ntemplate = \"Missing.md\"\n",
    );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.daily_note(Timestamp::from_unix_seconds(0)));

    assert!(matches!(
        result,
        Err(WorkspaceError::Vault(VaultError::NotFound { .. }))
    ));
    assert!(!storage.contains("1970-01-01.md"));
}

#[test]
fn daily_note_returns_an_existing_note_untouched() {
    let storage = MemoryStorage::new()
        .with_file(".app/settings.toml", "[daily_notes]\ntemplate = \"T.md\"\n")
        .with_file("T.md", "{{date}}\n")
        .with_file("2026-11-29.md", "Written by hand.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let note = block_on(workspace.daily_note(Timestamp::from_unix_seconds(1_795_981_800))).unwrap();

    assert!(!note.created);
    assert_eq!(storage.file("2026-11-29.md").unwrap(), "Written by hand.\n");
}

#[test]
fn insert_template_renders_variables_at_the_cursor() {
    let storage = MemoryStorage::new()
        .with_file("Note.md", "Hello \nworld\n")
        .with_file("Template.md", "{{title}} {{date}} {{time}}");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.insert_template(
        &path("Note.md"),
        6,
        &path("Template.md"),
        Timestamp::from_unix_seconds(0),
    ))
    .unwrap();

    let expected = "Hello Note 1970-01-01 00:00\nworld\n";
    assert_eq!(storage.file("Note.md").unwrap(), expected);
    assert_eq!(
        workspace.index().note(&path("Note.md")).unwrap().source(),
        expected
    );
}

#[test]
fn insert_template_rejects_offsets_inside_a_character() {
    let storage = MemoryStorage::new()
        .with_file("Unicode.md", "é")
        .with_file("Template.md", "x");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.insert_template(
        &path("Unicode.md"),
        1,
        &path("Template.md"),
        Timestamp::from_unix_seconds(0),
    ));

    assert!(matches!(
        result,
        Err(WorkspaceError::NotCharBoundary { offset: 1, .. })
    ));
    block_on(workspace.insert_template(
        &path("Unicode.md"),
        2,
        &path("Template.md"),
        Timestamp::from_unix_seconds(0),
    ))
    .unwrap();
    assert_eq!(storage.file("Unicode.md").unwrap(), "éx");
}

#[test]
fn insert_template_refuses_non_markdown_notes() {
    let storage = MemoryStorage::new()
        .with_file("image.png", "png")
        .with_file("Template.md", "x");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.insert_template(
        &path("image.png"),
        0,
        &path("Template.md"),
        Timestamp::from_unix_seconds(0),
    ));

    assert!(matches!(
        result,
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
}

#[test]
fn attachment_path_uses_the_configured_folder_and_dedupes_names() {
    let storage = MemoryStorage::new()
        .with_file(
            ".app/settings.toml",
            "[files]\nattachment_folder = \"Assets\"\n",
        )
        .with_file("Assets/image.png", "png");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    assert_eq!(
        workspace.attachment_path("image.png").unwrap().as_str(),
        "Assets/image 1.png"
    );

    storage.write("Assets/image 1.png", "png");
    block_on(workspace.apply(&[Change::Created(path("Assets/image 1.png"))])).unwrap();
    assert_eq!(
        workspace.attachment_path("image.png").unwrap().as_str(),
        "Assets/image 2.png"
    );
    assert_eq!(
        workspace
            .attachment_path("C:\\Users\\me\\photo.PNG")
            .unwrap()
            .as_str(),
        "Assets/photo.PNG"
    );
    assert_eq!(
        workspace
            .attachment_path("archive.tar.gz")
            .unwrap()
            .as_str(),
        "Assets/archive.tar.gz"
    );
}

#[test]
fn attachment_path_rejects_invalid_names() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    for name in ["", ".", "..", ".hidden", "bad:name.png"] {
        assert!(
            matches!(
                workspace.attachment_path(name),
                Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
            ),
            "{name:?} should be rejected"
        );
    }
    // Directory components are dropped, including Windows separators.
    assert_eq!(
        workspace
            .attachment_path("back\\slash.png")
            .unwrap()
            .as_str(),
        "slash.png"
    );
}

#[test]
fn attachment_path_rejects_a_file_as_the_attachment_folder() {
    let storage = MemoryStorage::new()
        .with_file("Assets", "not a folder")
        .with_file(
            ".app/settings.toml",
            "[files]\nattachment_folder = \"Assets\"\n",
        );
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(matches!(
        workspace.attachment_path("image.png"),
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
}

#[test]
fn attachment_path_uses_the_vault_root_when_no_folder_is_configured() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert_eq!(
        workspace.attachment_path("photo.png").unwrap().as_str(),
        "photo.png"
    );
}

/// A note passed as a folder argument is rejected instead of being written below itself.
#[test]
fn create_note_and_folder_reject_a_file_parent() {
    let storage = MemoryStorage::new().with_file("Note.md", "Body.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    assert!(matches!(
        block_on(workspace.create_note(Some(&path("Note.md")))),
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
    assert!(matches!(
        block_on(workspace.create_folder(Some(&path("Note.md")))),
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
    assert_eq!(storage.paths(), ["Note.md"]);
}

#[test]
fn create_note_skips_a_name_another_window_created_first() {
    let storage = MemoryStorage::new();
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    // Another window creates the first free name after this workspace looked.
    storage.write("Untitled.md", "theirs\n");

    let path = block_on(workspace.create_note(None)).unwrap();

    assert_eq!(path.as_str(), "Untitled 1.md");
    assert_eq!(storage.file("Untitled.md").unwrap(), "theirs\n");
    assert_eq!(storage.file("Untitled 1.md").unwrap(), "");
}

#[test]
fn daily_note_opens_a_note_another_window_created_first() {
    let storage = MemoryStorage::new()
        .with_file(".app/settings.toml", "[daily_notes]\ntemplate = \"T.md\"\n")
        .with_file("T.md", "{{date}}\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    // The file exists on disk but not in the workspace cache yet.
    storage.write("1970-01-01.md", "written elsewhere\n");

    let note = block_on(workspace.daily_note(Timestamp::from_unix_seconds(0))).unwrap();

    assert!(!note.created);
    assert_eq!(note.path.as_str(), "1970-01-01.md");
    assert_eq!(
        storage.file("1970-01-01.md").unwrap(),
        "written elsewhere\n"
    );
    assert_eq!(
        workspace.index().note(&note.path).unwrap().source(),
        "written elsewhere\n"
    );
}

#[test]
fn create_note_counts_folders_as_occupied_names() {
    let storage = MemoryStorage::new()
        .with_folder("Untitled.md")
        .with_file("Untitled 1.md", "existing\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let path = block_on(workspace.create_note(None)).unwrap();

    assert_eq!(path.as_str(), "Untitled 2.md");
    assert_eq!(storage.file("Untitled 1.md").unwrap(), "existing\n");
}

#[test]
fn create_attachment_stores_bytes_without_replacing_existing_files() {
    let storage = MemoryStorage::new()
        .with_file(
            ".app/settings.toml",
            "[files]\nattachment_folder = \"Assets\"\n",
        )
        .with_file("Assets/image.png", "original");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let path = block_on(workspace.create_attachment("image.png", b"new bytes")).unwrap();
    assert_eq!(path.as_str(), "Assets/image 1.png");
    assert_eq!(storage.file("Assets/image.png").unwrap(), "original");
    assert_eq!(storage.file("Assets/image 1.png").unwrap(), "new bytes");
    assert!(workspace.contains(&path));

    // A file created after the last look occupies its name too.
    storage.write("Assets/image 2.png", "other");
    let next = block_on(workspace.create_attachment("image.png", b"third")).unwrap();
    assert_eq!(next.as_str(), "Assets/image 3.png");
}

#[test]
fn create_attachment_indexes_a_utf8_markdown_attachment() {
    let storage = MemoryStorage::new();
    let mut workspace = block_on(Workspace::load(storage)).unwrap();

    let path = block_on(workspace.create_attachment("Imported.md", b"# Imported\n")).unwrap();

    assert_eq!(path.as_str(), "Imported.md");
    assert!(workspace.index().contains(&path));
    assert_eq!(workspace.index().note(&path).unwrap().title, "Imported");
}

#[test]
fn attachment_path_does_not_reserve_the_name() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let first = workspace.attachment_path("image.png").unwrap();
    let second = workspace.attachment_path("image.png").unwrap();

    assert_eq!(first, second);
}

#[test]
fn insert_template_reports_a_file_changed_on_disk() {
    let storage = MemoryStorage::new()
        .with_file("Note.md", "Hello\n")
        .with_file("Template.md", "{{date}}\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.force_next_replace("Note.md");

    let result = block_on(workspace.insert_template(
        &path("Note.md"),
        0,
        &path("Template.md"),
        Timestamp::from_unix_seconds(0),
    ));

    assert!(matches!(result, Err(WorkspaceError::ChangedOnDisk { .. })));
    assert_eq!(storage.file("Note.md").unwrap(), "Hello\n");
}
