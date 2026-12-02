//! Template discovery and rendering for the command palette.

mod support;

use core_vault::VaultError;
use core_workspace::{Timestamp, Workspace, WorkspaceError};
use support::{MemoryStorage, block_on, path};

#[test]
fn lists_only_markdown_files_directly_inside_the_folder() {
    let storage = MemoryStorage::new()
        .with_file("Templates/Weekly.md", "week")
        .with_file("Templates/Daily.md", "day")
        .with_file("Templates/Notes.txt", "text")
        .with_file("Templates/Sub/Nested.md", "nested")
        .with_file("Daily.md", "not in the folder");
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let templates = block_on(workspace.list_templates(Some(&path("Templates")))).unwrap();

    assert_eq!(
        templates,
        vec![path("Templates/Daily.md"), path("Templates/Weekly.md")]
    );
}

#[test]
fn a_missing_folder_is_an_empty_list() {
    let storage = MemoryStorage::new().with_file("Daily.md", "note");
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert!(
        block_on(workspace.list_templates(Some(&path("Templates"))))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn none_lists_the_vault_root() {
    let storage = MemoryStorage::new()
        .with_file("Daily.md", "note")
        .with_file("Templates/One.md", "template");
    let workspace = block_on(Workspace::load(storage)).unwrap();

    assert_eq!(
        block_on(workspace.list_templates(None)).unwrap(),
        vec![path("Daily.md")]
    );
}

#[test]
fn a_file_cannot_be_used_as_the_template_folder() {
    let storage = MemoryStorage::new().with_file("Templates", "not a folder");
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let error = block_on(workspace.list_templates(Some(&path("Templates")))).unwrap_err();

    assert!(matches!(
        error,
        WorkspaceError::Vault(VaultError::InvalidPath { .. })
    ));
}

#[test]
fn renders_a_template_file_with_the_note_title_and_time() {
    let storage = MemoryStorage::new().with_file(
        "Templates/Daily.md",
        "# {{title}}\n\n{{date:dddd, MMMM D, YYYY}} at {{time}}\n",
    );
    let workspace = block_on(Workspace::load(storage)).unwrap();
    // 2026-11-29T19:50:00Z, a Sunday.
    let now = Timestamp::from_unix_seconds(1_795_981_800);

    let rendered =
        block_on(workspace.render_template_file(&path("Templates/Daily.md"), "Meeting", now))
            .unwrap();

    assert_eq!(
        rendered,
        "# Meeting\n\nSunday, November 29, 2026 at 19:50\n"
    );
}

#[test]
fn renders_every_supported_placeholder_and_keeps_unknown_ones() {
    let storage = MemoryStorage::new()
        .with_file("Templates/All.md", "{{date}}|{{time}}|{{title}}|{{author}}");
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let rendered = block_on(workspace.render_template_file(
        &path("Templates/All.md"),
        "Title",
        Timestamp::from_unix_seconds(0),
    ))
    .unwrap();

    assert_eq!(rendered, "1970-01-01|00:00|Title|{{author}}");
}

#[test]
fn a_missing_template_is_not_found() {
    let storage = MemoryStorage::new();
    let workspace = block_on(Workspace::load(storage)).unwrap();

    let error = block_on(workspace.render_template_file(
        &path("Templates/Missing.md"),
        "Title",
        Timestamp::from_unix_seconds(0),
    ))
    .unwrap_err();

    assert!(matches!(
        error,
        WorkspaceError::Vault(VaultError::NotFound { .. })
    ));
}
