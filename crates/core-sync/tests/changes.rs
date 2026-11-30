use std::collections::BTreeMap;

use core_sync::{ChangeKind, SyncState, classify, detect_changes};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

fn tree(entries: &[(&str, &str)]) -> BTreeMap<VaultPath, String> {
    entries
        .iter()
        .map(|(name, blob)| (path(name), (*blob).to_owned()))
        .collect()
}

fn state(entries: &[(&str, &str)]) -> SyncState {
    let mut state = SyncState::new();
    for (name, blob) in entries {
        state.set_blob(&path(name), *blob);
    }
    state
}

#[test]
fn classifies_every_combination() {
    use ChangeKind::*;

    let cases = [
        ((None, None, None), Unchanged),
        ((Some("a"), None, None), LocalAdded),
        ((None, None, Some("a")), RemoteAdded),
        ((Some("a"), None, Some("a")), Unchanged),
        ((Some("a"), None, Some("b")), BothModified),
        ((None, Some("a"), None), Unchanged),
        ((None, Some("a"), Some("a")), LocalDeleted),
        ((None, Some("a"), Some("b")), RemoteModified),
        ((Some("a"), Some("a"), None), RemoteDeleted),
        ((Some("b"), Some("a"), None), LocalModified),
        ((Some("a"), Some("a"), Some("a")), Unchanged),
        ((Some("a"), Some("a"), Some("b")), RemoteModified),
        ((Some("b"), Some("a"), Some("a")), LocalModified),
        ((Some("b"), Some("a"), Some("b")), Unchanged),
        ((Some("b"), Some("a"), Some("c")), BothModified),
    ];

    for ((local, base, remote), expected) in cases {
        assert_eq!(
            classify(local, base, remote),
            expected,
            "local={local:?} base={base:?} remote={remote:?}"
        );
    }
}

#[test]
fn an_edit_wins_over_a_deletion_on_the_other_side() {
    // The local deletion is overridden by the remote edit: the note comes back.
    assert_eq!(
        classify(None, Some("base"), Some("edited")),
        ChangeKind::RemoteModified
    );
    // The remote deletion is overridden by the local edit: the note is restored remotely.
    assert_eq!(
        classify(Some("edited"), Some("base"), None),
        ChangeKind::LocalModified
    );
    // Both sides deleted: nothing to transfer.
    assert_eq!(classify(None, Some("base"), None), ChangeKind::Unchanged);
}

#[test]
fn detects_changes_for_every_path_sorted() {
    let local = tree(&[
        ("both.md", "ours"),
        ("edited.md", "new"),
        ("remote-deleted.md", "new"),
        ("rmod.md", "old"),
        ("same.md", "s"),
    ]);
    let state = state(&[
        ("both.md", "base"),
        ("deleted.md", "old"),
        ("edited.md", "old"),
        ("gone.md", "old"),
        ("remote-deleted.md", "old"),
        ("rmod.md", "old"),
        ("same.md", "s"),
    ]);
    let remote = tree(&[
        ("added.md", "r"),
        ("both.md", "theirs"),
        ("deleted.md", "old"),
        ("edited.md", "old"),
        ("rmod.md", "new"),
        ("same.md", "s"),
    ]);

    let changes = detect_changes(&local, &state, &remote);
    let kinds: Vec<(&str, ChangeKind)> = changes
        .iter()
        .map(|change| (change.path.as_str(), change.kind))
        .collect();

    assert_eq!(
        kinds,
        [
            ("added.md", ChangeKind::RemoteAdded),
            ("both.md", ChangeKind::BothModified),
            ("deleted.md", ChangeKind::LocalDeleted),
            ("edited.md", ChangeKind::LocalModified),
            ("gone.md", ChangeKind::Unchanged),
            ("remote-deleted.md", ChangeKind::LocalModified),
            ("rmod.md", ChangeKind::RemoteModified),
            ("same.md", ChangeKind::Unchanged),
        ]
    );
}

#[test]
fn both_added_identical_content_is_already_agreed() {
    let local = tree(&[("note.md", "same")]);
    let remote = tree(&[("note.md", "same")]);

    let changes = detect_changes(&local, &SyncState::new(), &remote);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, ChangeKind::Unchanged);
}

#[test]
fn both_added_different_content_is_a_conflict_candidate() {
    let local = tree(&[("note.md", "ours")]);
    let remote = tree(&[("note.md", "theirs")]);

    let changes = detect_changes(&local, &SyncState::new(), &remote);
    assert_eq!(changes[0].kind, ChangeKind::BothModified);
    assert!(changes[0].kind.is_conflict());
    assert!(!ChangeKind::LocalModified.is_conflict());
}

#[test]
fn a_path_only_in_the_state_is_reported_as_unchanged() {
    let state = state(&[("gone.md", "base")]);

    let changes = detect_changes(&BTreeMap::new(), &state, &BTreeMap::new());
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, path("gone.md"));
    assert_eq!(changes[0].kind, ChangeKind::Unchanged);
}
