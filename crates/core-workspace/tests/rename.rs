//! Renaming notes and folders, and rewriting inbound links.

mod support;

use core_vault::VaultError;
use core_workspace::{Workspace, WorkspaceError};
use support::{MemoryStorage, block_on, path};

#[test]
fn rename_rewrites_only_the_target_and_keeps_heading_alias_and_style() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "# Old\n")
        .with_file(
            "Daily/One.md",
            "[[Old#History|the old one]] and [[Notes/Old]] and [[Old.md]]\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();

    assert_eq!(
        report.moved,
        vec![(path("Notes/Old.md"), path("Archive/New.md"))]
    );
    assert_eq!(report.rewritten, vec![path("Daily/One.md")]);
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "[[New#History|the old one]] and [[Archive/New]] and [[New.md]]\n"
    );
    assert_eq!(storage.file("Archive/New.md").unwrap(), "# Old\n");
    assert_eq!(workspace.index().backlink_count(&path("Archive/New.md")), 3);
    assert!(!workspace.contains(&path("Notes/Old.md")));
}

#[test]
fn rename_rewrites_links_in_frontmatter_values() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Target.md", "Body.\n")
        .with_file(
            "Source.md",
            "---\nrelated: \"[[Notes/Target|the target]]\"\n---\n\nBody.\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Target.md"), &path("Personal/Contact.md"))).unwrap();

    assert_eq!(
        storage.file("Source.md").unwrap(),
        "---\nrelated: \"[[Personal/Contact|the target]]\"\n---\n\nBody.\n"
    );
    assert_eq!(
        workspace
            .index()
            .backlink_count(&path("Personal/Contact.md")),
        1
    );
}

#[test]
fn rename_keeps_a_plain_name_when_it_stays_unambiguous() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/New.md"))).unwrap();

    assert_eq!(storage.file("Daily/One.md").unwrap(), "See [[New]].\n");
}

#[test]
fn rename_expands_a_name_to_the_shortest_path_that_disambiguates() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Notes/New.md", "Another new note.\n")
        .with_file("Daily/One.md", "See [[Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Old.md"), &path("Pitches/New.md"))).unwrap();

    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Pitches/New]].\n"
    );
}

#[test]
fn rename_keeps_a_written_path_and_extension() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Notes/Old.MD]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();

    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Archive/New.MD]].\n"
    );
}

#[test]
fn rename_of_a_folder_rewrites_links_from_outside_and_inside() {
    let storage = MemoryStorage::new()
        .with_file("Notes/A.md", "A.\n")
        .with_file("Notes/Sub/B.md", "See [[Notes/A#Heading|bee]].\n")
        .with_file(
            "Daily/One.md",
            "See [[Notes/A]] and [[B]] and [[Notes/Sub/B]].\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report = block_on(workspace.rename(&path("Notes"), &path("Archive"))).unwrap();

    assert_eq!(
        report.moved,
        vec![
            (path("Notes"), path("Archive")),
            (path("Notes/A.md"), path("Archive/A.md")),
            (path("Notes/Sub"), path("Archive/Sub")),
            (path("Notes/Sub/B.md"), path("Archive/Sub/B.md")),
        ]
    );
    assert_eq!(
        report.rewritten,
        vec![path("Archive/Sub/B.md"), path("Daily/One.md")]
    );
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Archive/A]] and [[B]] and [[Sub/B]].\n"
    );
    assert_eq!(
        storage.file("Archive/Sub/B.md").unwrap(),
        "See [[Archive/A#Heading|bee]].\n"
    );
    assert_eq!(workspace.index().backlink_count(&path("Archive/A.md")), 2);
    assert_eq!(
        workspace.index().backlink_count(&path("Archive/Sub/B.md")),
        2
    );
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_keeps_a_name_and_expands_a_path_when_the_stem_does_not_change() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Note.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Note]] and [[Notes/Note]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report =
        block_on(workspace.rename(&path("Notes/Note.md"), &path("Archive/Note.md"))).unwrap();

    assert_eq!(report.rewritten, vec![path("Daily/One.md")]);
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Note]] and [[Archive/Note]].\n"
    );
    assert_eq!(
        workspace.index().backlink_count(&path("Archive/Note.md")),
        2
    );
}

#[test]
fn rename_rejects_missing_targets_overwrites_nested_moves_and_extension_changes() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Notes/Other.md", "Other.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    assert!(matches!(
        block_on(workspace.rename(&path("Missing.md"), &path("New.md"))),
        Err(WorkspaceError::Vault(VaultError::NotFound { .. }))
    ));
    assert!(matches!(
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/Other.md"))),
        Err(WorkspaceError::Vault(VaultError::AlreadyExists { .. }))
    ));
    assert!(matches!(
        block_on(workspace.rename(&path("Notes"), &path("Notes/Inner"))),
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
    assert!(matches!(
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/Old.txt"))),
        Err(WorkspaceError::Vault(VaultError::InvalidPath { .. }))
    ));
    assert_eq!(storage.file("Notes/Old.md").unwrap(), "Body.\n");
}

#[test]
fn rename_creates_the_destination_folder() {
    let storage = MemoryStorage::new().with_file("Notes/Old.md", "Body.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/2026/Old.md"))).unwrap();

    assert_eq!(workspace.is_dir(&path("Archive/2026")), Some(true));
    assert!(storage.contains("Archive/2026"));
    assert_eq!(storage.file("Archive/2026/Old.md").unwrap(), "Body.\n");
}
