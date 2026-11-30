//! Renaming notes and folders, and rewriting inbound links.

mod support;

use core_vault::VaultError;
use core_workspace::{Change, Workspace, WorkspaceError};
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

#[test]
fn rename_does_not_overwrite_a_backlink_file_changed_after_the_snapshot() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Notes/Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.write("Daily/One.md", "See [[Notes/Old]]. Edited elsewhere.\n");
    // The edit lands after the rename's snapshot but before its write.
    storage.force_next_replace("Daily/One.md");

    let report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();

    assert_eq!(report.conflicts, vec![path("Daily/One.md")]);
    assert!(report.rewritten.is_empty());
    assert!(report.retry.is_empty());
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Notes/Old]]. Edited elsewhere.\n"
    );
    assert!(workspace.contains(&path("Archive/New.md")));
}

#[test]
fn rename_reports_a_conflict_at_the_moved_path_after_a_late_edit() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "See [[Notes/Other]].\n")
        .with_file("Notes/Other.md", "Body.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.write("Notes/Old.md", "See [[Notes/Other]]. Edited elsewhere.\n");
    // The edit lands after the rename's snapshot but before its write.
    storage.force_next_replace("Archive/Old.md");

    let report = block_on(workspace.rename(&path("Notes"), &path("Archive"))).unwrap();

    assert_eq!(report.conflicts, vec![path("Archive/Old.md")]);
    assert_eq!(
        storage.file("Archive/Old.md").unwrap(),
        "See [[Notes/Other]]. Edited elsewhere.\n"
    );
}

#[test]
fn rename_reports_failed_rewrites_and_retries_them() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Notes/Old]]\n")
        .with_file("Daily/Two.md", "[[Notes/Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");

    let mut report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();

    assert_eq!(report.rewritten, vec![path("Daily/Two.md")]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, path("Daily/One.md"));
    assert_eq!(report.retry.len(), 1);
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Notes/Old]]\n");

    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));
    assert_eq!(applied.rewritten, vec![path("Daily/One.md")]);
    assert!(applied.conflicts.is_empty());
    assert!(applied.failed.is_empty());
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Archive/New]]\n");
}

#[test]
fn apply_rewrites_refuses_a_file_edited_after_the_plan() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Notes/Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");
    let mut report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Archive/New.md"))).unwrap();
    assert_eq!(report.retry.len(), 1);

    storage.write("Daily/One.md", "[[Notes/Old]] edited\n");
    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));

    assert_eq!(applied.conflicts, vec![path("Daily/One.md")]);
    assert!(applied.rewritten.is_empty());
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "[[Notes/Old]] edited\n"
    );
}

#[test]
fn rename_repoints_relative_links_in_moved_notes() {
    let storage = MemoryStorage::new()
        .with_file("A/Target.md", "Body.\n")
        .with_file("A/B/One.md", "See [[../Target]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report = block_on(workspace.rename(&path("A/B"), &path("C"))).unwrap();

    assert_eq!(storage.file("C/One.md").unwrap(), "See [[A/Target]].\n");
    assert!(report.rewritten.contains(&path("C/One.md")));
    assert_eq!(workspace.index().backlink_count(&path("A/Target.md")), 1);
}

#[test]
fn rename_does_not_steal_a_name_from_another_note() {
    let storage = MemoryStorage::new()
        .with_file("Other/Target.md", "Other.\n")
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Target]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/Target.md"))).unwrap();

    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Other/Target]].\n"
    );
    assert!(report.rewritten.contains(&path("Daily/One.md")));
    assert_eq!(
        workspace.index().backlink_count(&path("Other/Target.md")),
        1
    );
    assert_eq!(
        workspace.index().backlink_count(&path("Notes/Target.md")),
        0
    );
}

#[test]
fn rename_escapes_frontmatter_targets_for_the_scalar_style() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file(
            "Source.md",
            "---\nsingle: '[[Notes/Old]]'\ndouble: \"[[Notes/Old]]\"\n---\n\nBody.\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report =
        block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/It's \"new\".md"))).unwrap();

    assert!(report.conflicts.is_empty());
    assert_eq!(
        storage.file("Source.md").unwrap(),
        "---\nsingle: '[[Notes/It''s \"new\"]]'\ndouble: \"[[Notes/It's \\\"new\\\"]]\"\n---\n\nBody.\n"
    );
    assert_eq!(
        workspace
            .index()
            .backlink_count(&path("Notes/It's \"new\".md")),
        2
    );
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_refuses_a_plain_frontmatter_target_that_needs_quoting() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file(
            "Source.md",
            "---\nrelated: see [[Notes/Old]]\n---\n\nBody.\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.rename(&path("Notes/Old.md"), &path("-Unsafe/New.md")));

    assert!(matches!(
        result,
        Err(WorkspaceError::UnsafeLinkTarget { .. })
    ));
    assert!(storage.contains("Notes/Old.md"));
    assert!(!storage.contains("-Unsafe/New.md"));
    assert!(!storage.contains("-Unsafe"));
    assert_eq!(
        storage.file("Source.md").unwrap(),
        "---\nrelated: see [[Notes/Old]]\n---\n\nBody.\n"
    );
    assert!(workspace.index().contains(&path("Notes/Old.md")));
}

#[test]
fn rename_refuses_a_wikilink_target_with_forbidden_characters() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Notes/Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/New#Name.md")));

    assert!(matches!(
        result,
        Err(WorkspaceError::UnsafeLinkTarget { .. })
    ));
    assert!(storage.contains("Notes/Old.md"));
    assert!(!storage.contains("Notes/New#Name.md"));
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Notes/Old]].\n"
    );
}

#[test]
fn rename_refuses_an_unlinkable_note_name_without_links() {
    let storage = MemoryStorage::new().with_file("Notes/Old.md", "Body.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/Bad|Name.md")));

    assert!(matches!(
        result,
        Err(WorkspaceError::UnsafeLinkTarget { .. })
    ));
    assert!(storage.contains("Notes/Old.md"));
    assert!(!storage.contains("Notes/Bad|Name.md"));
}

#[test]
fn rename_repoints_dot_slash_links_when_a_note_changes_folder() {
    let storage = MemoryStorage::new()
        .with_file("A/Sibling.md", "Sibling.\n")
        .with_file("A/One.md", "See [[./Sibling]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report = block_on(workspace.rename(&path("A/One.md"), &path("B/One.md"))).unwrap();

    assert_eq!(storage.file("B/One.md").unwrap(), "See [[A/Sibling]].\n");
    assert!(report.rewritten.contains(&path("B/One.md")));
    assert_eq!(workspace.index().backlink_count(&path("A/Sibling.md")), 1);
}

#[test]
fn rename_uses_an_explicit_md_extension_when_the_stem_ends_with_md() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Report.md", "Existing report.\n")
        .with_file("Daily/One.md", "See [[Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Old.md"), &path("Report.md.md"))).unwrap();

    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Report.md.md]].\n"
    );
    assert_eq!(workspace.index().backlink_count(&path("Report.md.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("Report.md")), 0);
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_uses_an_explicit_md_extension_in_a_folder() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("A/Report.md", "Existing report.\n")
        .with_file("Daily/One.md", "See [[Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Old.md"), &path("A/Report.md.md"))).unwrap();

    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Report.md.md]].\n"
    );
    assert_eq!(workspace.index().backlink_count(&path("A/Report.md.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("A/Report.md")), 0);
}

#[test]
fn rename_keeps_an_exact_md_link_pointing_at_an_existing_note() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Report.md", "Existing report.\n")
        .with_file("Daily/One.md", "See [[Report.md]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let report = block_on(workspace.rename(&path("Old.md"), &path("Report.md.md"))).unwrap();

    assert!(report.rewritten.is_empty());
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Report.md]].\n"
    );
    assert_eq!(workspace.index().backlink_count(&path("Report.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("Report.md.md")), 0);
}

#[test]
fn rename_does_not_steal_a_md_suffixed_name() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("A/Report.md.md", "Nested report.\n")
        .with_file("Daily/One.md", "See [[Report.md.md]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Old.md"), &path("Report.md.md"))).unwrap();

    assert_eq!(workspace.index().backlink_count(&path("A/Report.md.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("Report.md.md")), 0);
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_refuses_a_target_that_breaks_its_link_syntax() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file("Daily/One.md", "See [[Notes/Old]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    let result = block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/New].md")));

    assert!(matches!(
        result,
        Err(WorkspaceError::UnsafeLinkTarget { .. })
    ));
    assert!(storage.contains("Notes/Old.md"));
    assert!(!storage.contains("Notes/New].md"));
    assert_eq!(
        storage.file("Daily/One.md").unwrap(),
        "See [[Notes/Old]].\n"
    );
}

#[test]
fn rename_escapes_a_frontmatter_link_under_a_quoted_key() {
    let storage = MemoryStorage::new()
        .with_file("Notes/Old.md", "Body.\n")
        .with_file(
            "Source.md",
            "---\n\"key: thing\": \"[[Notes/Old]]\"\n---\n\nBody.\n",
        );
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Notes/Old.md"), &path("Notes/New \"quote\".md"))).unwrap();

    assert_eq!(
        storage.file("Source.md").unwrap(),
        "---\n\"key: thing\": \"[[Notes/New \\\"quote\\\"]]\"\n---\n\nBody.\n"
    );
    assert_eq!(
        workspace
            .index()
            .backlink_count(&path("Notes/New \"quote\".md")),
        1
    );
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_does_not_steal_a_name_folded_by_the_index() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("A/ΟΣ.md", "Existing note.\n")
        .with_file("Daily/One.md", "See [[οσ]].\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    block_on(workspace.rename(&path("Old.md"), &path("ΟΣ.md"))).unwrap();

    assert_eq!(storage.file("Daily/One.md").unwrap(), "See [[A/ΟΣ]].\n");
    assert_eq!(workspace.index().backlink_count(&path("A/ΟΣ.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("ΟΣ.md")), 0);
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn apply_rewrites_replans_a_link_stolen_before_the_retry() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");

    let mut report = block_on(workspace.rename(&path("Old.md"), &path("B/New.md"))).unwrap();
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.retry.len(), 1);
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Old]]\n");

    // A root note takes the [[New]] name before the watcher reports it.
    storage.write("New.md", "Root new.\n");

    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));

    assert_eq!(applied.rewritten, vec![path("Daily/One.md")]);
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[B/New]]\n");
    assert_eq!(workspace.index().backlink_count(&path("B/New.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("New.md")), 0);
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn rename_reconciles_paths_created_before_the_move() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    // The watcher has not applied this new note yet.
    storage.write("New.md", "Root new.\n");

    let report = block_on(workspace.rename(&path("Old.md"), &path("B/New.md"))).unwrap();

    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[B/New]]\n");
    assert!(report.rewritten.contains(&path("Daily/One.md")));
    assert_eq!(workspace.index().backlink_count(&path("B/New.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("New.md")), 0);
    assert!(workspace.index().unresolved_links().is_empty());
}

#[test]
fn retry_drops_a_destination_replaced_after_a_rename() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");
    let mut report = block_on(workspace.rename(&path("Old.md"), &path("B/New.md"))).unwrap();
    assert_eq!(report.retry.len(), 1);

    // The destination moves away and a replacement with the same bytes takes its path.
    storage.rename_external("B/New.md", "B/Actual.md");
    block_on(workspace.apply(&[Change::Renamed {
        from: path("B/New.md"),
        to: path("B/Actual.md"),
    }]))
    .unwrap();
    storage.write("B/New.md", "Body.\n");
    block_on(workspace.apply(&[Change::Created(path("B/New.md"))])).unwrap();

    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));

    assert_eq!(applied.conflicts, vec![path("Daily/One.md")]);
    assert!(applied.rewritten.is_empty());
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Old]]\n");
    assert_eq!(workspace.index().backlink_count(&path("B/New.md")), 0);
    assert_eq!(workspace.index().backlink_count(&path("B/Actual.md")), 0);
}

#[test]
fn retry_drops_a_destination_whose_contents_changed() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");
    let mut report = block_on(workspace.rename(&path("Old.md"), &path("B/New.md"))).unwrap();

    // An editor replaces the destination; no watcher event has been applied yet.
    storage.write("B/New.md", "Different.\n");
    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));

    assert_eq!(applied.conflicts, vec![path("Daily/One.md")]);
    assert!(applied.rewritten.is_empty());
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Old]]\n");
    assert_eq!(workspace.index().backlink_count(&path("B/New.md")), 0);
}

#[test]
fn retry_drops_a_destination_that_vanished() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Body.\n")
        .with_file("Daily/One.md", "[[Old]]\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();
    storage.fail_next_write("Daily/One.md");
    let mut report = block_on(workspace.rename(&path("Old.md"), &path("B/New.md"))).unwrap();

    storage.remove("B/New.md");
    let retry = std::mem::take(&mut report.retry);
    let applied = block_on(workspace.apply_rewrites(retry));

    assert_eq!(applied.conflicts, vec![path("Daily/One.md")]);
    assert!(applied.rewritten.is_empty());
    assert_eq!(storage.file("Daily/One.md").unwrap(), "[[Old]]\n");
    assert_eq!(workspace.index().backlink_count(&path("B/New.md")), 0);
}

#[test]
fn rename_sees_external_edits_before_the_watcher_does() {
    let storage = MemoryStorage::new()
        .with_file("Old.md", "Old body.\n")
        .with_file("A/New.md", "Nested new.\n")
        .with_file("Source.md", "No links yet.\n");
    let mut workspace = block_on(Workspace::load(storage.clone())).unwrap();

    // An editor adds a link that resolves to A/New.md and one to the moved note. The watcher
    // has not applied the Modified event yet.
    storage.write("Source.md", "See [[New]] and [[Old]].\n");

    let report = block_on(workspace.rename(&path("Old.md"), &path("New.md"))).unwrap();

    assert_eq!(
        storage.file("Source.md").unwrap(),
        "See [[A/New]] and [[New]].\n"
    );
    assert!(report.rewritten.contains(&path("Source.md")));
    assert_eq!(workspace.index().backlink_count(&path("A/New.md")), 1);
    assert_eq!(workspace.index().backlink_count(&path("New.md")), 1);
    assert!(workspace.index().unresolved_links().is_empty());
}
