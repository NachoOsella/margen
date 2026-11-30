use std::collections::BTreeMap;

use core_sync::{
    BlobCache, ConflictCopy, Deletion, Download, LocalFile, MAX_SYNC_BYTES, MERGEABLE_EXTENSIONS,
    PlanInput, Side, StateUpdate, SyncIgnore, SyncPlan, SyncState, SyncTarget, Upload, Warning,
    blob_sha, plan_changes,
};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

fn target() -> SyncTarget {
    SyncTarget::new("owner/vault", "main")
}

fn files(entries: &[(&str, &str)]) -> Vec<LocalFile> {
    entries
        .iter()
        .map(|(name, content)| LocalFile {
            path: path(name),
            content: content.as_bytes().to_vec(),
        })
        .collect()
}

fn remote(entries: &[(&str, &str)]) -> BTreeMap<VaultPath, String> {
    entries
        .iter()
        .map(|(name, content)| (path(name), blob_sha(content.as_bytes())))
        .collect()
}

fn state(entries: &[(&str, &str)]) -> SyncState {
    let mut state = SyncState::new();
    state.set_target(target());
    for (name, content) in entries {
        state.set_blob(&path(name), blob_sha(content.as_bytes()));
    }
    state
}

fn cache(contents: &[&str]) -> BlobCache {
    contents
        .iter()
        .map(|content| (blob_sha(content.as_bytes()), content.as_bytes().to_vec()))
        .collect()
}

fn empty() -> BTreeMap<VaultPath, String> {
    BTreeMap::new()
}

struct Fixture<'a> {
    local: &'a [LocalFile],
    state: &'a SyncState,
    remote: &'a BTreeMap<VaultPath, String>,
    bases: &'a BlobCache,
    remote_contents: &'a BlobCache,
    ignore: &'a SyncIgnore,
    target: &'a SyncTarget,
    remote_head: Option<&'a str>,
    merge_extensions: &'a [&'a str],
}

impl Fixture<'_> {
    fn result(&self) -> core_sync::Result<SyncPlan> {
        plan_changes(&PlanInput {
            local: self.local,
            state: self.state,
            target: self.target,
            remote: self.remote,
            remote_head: self.remote_head,
            bases: self.bases,
            remote_contents: self.remote_contents,
            ignore: self.ignore,
            merge_extensions: self.merge_extensions,
            date: "2026-11-29",
        })
    }
}

fn try_run(
    local: &[LocalFile],
    state: &SyncState,
    remote: &BTreeMap<VaultPath, String>,
    bases: &BlobCache,
    remote_contents: &BlobCache,
    ignore: &SyncIgnore,
) -> core_sync::Result<SyncPlan> {
    Fixture {
        local,
        state,
        remote,
        bases,
        remote_contents,
        ignore,
        target: &target(),
        remote_head: Some("head-1"),
        merge_extensions: MERGEABLE_EXTENSIONS,
    }
    .result()
}

fn run(
    local: &[LocalFile],
    state: &SyncState,
    remote: &BTreeMap<VaultPath, String>,
    bases: &BlobCache,
    remote_contents: &BlobCache,
    ignore: &SyncIgnore,
) -> SyncPlan {
    try_run(local, state, remote, bases, remote_contents, ignore).expect("the plan is valid")
}

#[test]
fn uploads_added_and_modified_files() {
    let local = files(&[("a.md", "new\n"), ("b.md", "edited\n")]);
    let state = state(&[("b.md", "old\n")]);
    let remote = remote(&[("b.md", "old\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert_eq!(plan.expected_remote_head.as_deref(), Some("head-1"));
    assert_eq!(
        plan.uploads,
        [
            Upload {
                path: path("a.md"),
                content: b"new\n".to_vec(),
                blob: blob_sha(b"new\n"),
                expected_local_blob: blob_sha(b"new\n"),
            },
            Upload {
                path: path("b.md"),
                content: b"edited\n".to_vec(),
                blob: blob_sha(b"edited\n"),
                expected_local_blob: blob_sha(b"edited\n"),
            },
        ]
    );
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Set {
                path: path("a.md"),
                blob: blob_sha(b"new\n"),
            },
            StateUpdate::Set {
                path: path("b.md"),
                blob: blob_sha(b"edited\n"),
            },
        ]
    );
    assert!(plan.downloads.is_empty());
    assert!(plan.deletions.is_empty());
    assert!(plan.conflict_copies.is_empty());
    assert!(plan.warnings.is_empty());
}

#[test]
fn downloads_remote_additions_and_edits() {
    let local = files(&[("b.md", "old\n")]);
    let state = state(&[("b.md", "old\n")]);
    let remote = remote(&[("b.md", "new\n"), ("c.md", "added\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.downloads,
        [
            Download {
                path: path("b.md"),
                blob: blob_sha(b"new\n"),
                expected_local_blob: Some(blob_sha(b"old\n")),
            },
            Download {
                path: path("c.md"),
                blob: blob_sha(b"added\n"),
                expected_local_blob: None,
            },
        ]
    );
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Set {
                path: path("b.md"),
                blob: blob_sha(b"new\n"),
            },
            StateUpdate::Set {
                path: path("c.md"),
                blob: blob_sha(b"added\n"),
            },
        ]
    );
    assert!(plan.uploads.is_empty());
    assert!(plan.deletions.is_empty());
}

#[test]
fn deletions_name_the_side_to_change() {
    let local = files(&[("remote-deleted.md", "old\n")]);
    let state = state(&[("deleted.md", "old\n"), ("remote-deleted.md", "old\n")]);
    let remote = remote(&[("deleted.md", "old\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.deletions,
        [
            Deletion {
                path: path("deleted.md"),
                side: Side::Remote,
                expected_local_blob: None,
            },
            Deletion {
                path: path("remote-deleted.md"),
                side: Side::Local,
                expected_local_blob: Some(blob_sha(b"old\n")),
            },
        ]
    );
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Remove {
                path: path("deleted.md"),
            },
            StateUpdate::Remove {
                path: path("remote-deleted.md"),
            },
        ]
    );
    assert!(plan.uploads.is_empty());
    assert!(plan.downloads.is_empty());
}

#[test]
fn a_path_deleted_on_both_sides_needs_no_action_but_drops_the_baseline() {
    let mut state = SyncState::new();
    state.set_target(target());
    state.set_blob(&path("gone.md"), blob_sha(b"old\n"));

    let plan = run(
        &[],
        &state,
        &empty(),
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Remove {
            path: path("gone.md"),
        }]
    );
}

#[test]
fn edits_win_over_deletions_on_the_other_side() {
    // remote-deleted.md: deleted remotely, edited locally -> restored remotely.
    // local-deleted.md: deleted locally, edited remotely -> restored locally.
    let local = files(&[("remote-deleted.md", "edited locally\n")]);
    let state = state(&[
        ("local-deleted.md", "old\n"),
        ("remote-deleted.md", "old\n"),
    ]);
    let remote = remote(&[("local-deleted.md", "edited remotely\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("remote-deleted.md"),
            content: b"edited locally\n".to_vec(),
            blob: blob_sha(b"edited locally\n"),
            expected_local_blob: blob_sha(b"edited locally\n"),
        }]
    );
    assert_eq!(
        plan.downloads,
        [Download {
            path: path("local-deleted.md"),
            blob: blob_sha(b"edited remotely\n"),
            expected_local_blob: None,
        }]
    );
    assert!(
        plan.deletions.is_empty(),
        "the edits win over both deletions"
    );
    assert!(plan.conflict_copies.is_empty());
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Set {
                path: path("local-deleted.md"),
                blob: blob_sha(b"edited remotely\n"),
            },
            StateUpdate::Set {
                path: path("remote-deleted.md"),
                blob: blob_sha(b"edited locally\n"),
            },
        ]
    );
}

#[test]
fn merges_edits_to_different_lines_of_a_conflicted_note() {
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let ours = "one\nOURS\nthree\nfour\nfive\n";
    let theirs = "one\ntwo\nthree\nTHEIRS\nfive\n";
    let merged = "one\nOURS\nthree\nTHEIRS\nfive\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("note.md"),
            content: merged.as_bytes().to_vec(),
            blob: blob_sha(merged.as_bytes()),
            expected_local_blob: blob_sha(ours.as_bytes()),
        }]
    );
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path("note.md"),
            blob: blob_sha(merged.as_bytes()),
        }]
    );
    assert!(plan.conflict_copies.is_empty());
    assert!(plan.downloads.is_empty());
}

#[test]
fn a_conflicting_merge_keeps_both_versions() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.conflict_copies,
        [ConflictCopy {
            path: path("note (conflict 2026-11-29).md"),
            content: theirs.as_bytes().to_vec(),
            blob: blob_sha(theirs.as_bytes()),
            expected_local_blob: None,
        }]
    );
    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("note.md"),
            content: ours.as_bytes().to_vec(),
            blob: blob_sha(ours.as_bytes()),
            expected_local_blob: blob_sha(ours.as_bytes()),
        }],
        "the local version stays at the original path"
    );
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Set {
                path: path("note (conflict 2026-11-29).md"),
                blob: blob_sha(theirs.as_bytes()),
            },
            StateUpdate::Set {
                path: path("note.md"),
                blob: blob_sha(ours.as_bytes()),
            },
        ]
    );
    assert!(plan.downloads.is_empty());
    assert!(plan.warnings.is_empty());
}

#[test]
fn a_conflict_copy_skips_names_already_in_use() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[
        ("note.md", ours),
        ("note (conflict 2026-11-29).md", "already taken\n"),
    ]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.conflict_copies[0].path,
        path("note (conflict 2026-11-29 2).md")
    );
}

#[test]
fn a_conflict_copy_skips_a_remote_name_already_in_use() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[
        ("note.md", theirs),
        ("note (conflict 2026-11-29).md", "taken\n"),
    ]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.conflict_copies[0].path,
        path("note (conflict 2026-11-29 2).md")
    );
}

#[test]
fn a_note_added_differently_on_both_sides_keeps_both() {
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.conflict_copies[0].path,
        path("note (conflict 2026-11-29).md")
    );
    assert_eq!(plan.conflict_copies[0].content, theirs.as_bytes());
    assert_eq!(plan.uploads[0].content, ours.as_bytes());
}

#[test]
fn identical_additions_need_no_work_but_seed_the_baseline() {
    let local = files(&[("note.md", "same\n")]);
    let remote = remote(&[("note.md", "same\n")]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path("note.md"),
            blob: blob_sha(b"same\n"),
        }]
    );
}

#[test]
fn identical_edits_need_no_work_but_update_the_baseline() {
    let base = "base\n";
    let edited = "same edit\n";
    let local = files(&[("note.md", edited)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", edited)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[edited]),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path("note.md"),
            blob: blob_sha(edited.as_bytes()),
        }]
    );
}

#[test]
fn a_binary_conflict_keeps_both_versions() {
    let note = path("image.bin");
    let base = vec![0x00, 0x01, 0x02];
    let ours = vec![0x00, 0x09];
    let theirs = vec![0x00, 0x08];
    let local = [LocalFile {
        path: note.clone(),
        content: ours.clone(),
    }];
    let mut state = SyncState::new();
    state.set_target(target());
    state.set_blob(&note, blob_sha(&base));
    let remote = BTreeMap::from([(note.clone(), blob_sha(&theirs))]);
    let bases = BTreeMap::from([(blob_sha(&base), base)]);
    let remote_contents = BTreeMap::from([(blob_sha(&theirs), theirs.clone())]);

    let plan = run(
        &local,
        &state,
        &remote,
        &bases,
        &remote_contents,
        &SyncIgnore::empty(),
    );

    assert_eq!(plan.conflict_copies[0].content, theirs);
    assert_eq!(plan.uploads[0].content, ours);
}

#[test]
fn a_markdown_conflict_with_a_nul_byte_keeps_both_versions() {
    let base = b"one\ntwo\x00\nthree\nfour\nfive\n";
    let ours = b"one\nOURS\x00\nthree\nfour\nfive\n";
    let theirs = b"one\ntwo\x00\nthree\nTHEIRS\nfive\n";
    let local = [LocalFile {
        path: path("note.md"),
        content: ours.to_vec(),
    }];
    let mut state = SyncState::new();
    state.set_target(target());
    state.set_blob(&path("note.md"), blob_sha(base));
    let remote = BTreeMap::from([(path("note.md"), blob_sha(theirs))]);
    let bases = BTreeMap::from([(blob_sha(base), base.to_vec())]);
    let remote_contents = BTreeMap::from([(blob_sha(theirs), theirs.to_vec())]);

    let plan = run(
        &local,
        &state,
        &remote,
        &bases,
        &remote_contents,
        &SyncIgnore::empty(),
    );

    assert_eq!(plan.conflict_copies.len(), 1);
    assert_eq!(plan.conflict_copies[0].content, theirs);
    assert!(plan.uploads[0].content == ours);
}

#[test]
fn only_listed_extensions_are_merged() {
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let ours = "one\nOURS\nthree\nfour\nfive\n";
    let theirs = "one\ntwo\nthree\nTHEIRS\nfive\n";
    let json_local = files(&[("data.json", ours)]);
    let json_state = state(&[("data.json", base)]);
    let json_remote = remote(&[("data.json", theirs)]);

    let merged = run(
        &json_local,
        &json_state,
        &json_remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );
    assert_eq!(
        merged.uploads[0].content,
        b"one\nOURS\nthree\nTHEIRS\nfive\n"
    );
    assert!(merged.conflict_copies.is_empty());

    let png_local = files(&[("image.png", ours)]);
    let png_state = state(&[("image.png", base)]);
    let png_remote = remote(&[("image.png", theirs)]);
    let copied = run(
        &png_local,
        &png_state,
        &png_remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &SyncIgnore::empty(),
    );
    assert_eq!(copied.conflict_copies.len(), 1);
    assert_eq!(copied.conflict_copies[0].content, theirs.as_bytes());
    assert!(copied.uploads[0].content == ours.as_bytes());
}

#[test]
fn merge_extensions_are_configurable() {
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let ours = "one\nOURS\nthree\nfour\nfive\n";
    let theirs = "one\ntwo\nthree\nTHEIRS\nfive\n";
    let local = files(&[("note.wik", ours)]);
    let state = state(&[("note.wik", base)]);
    let remote = remote(&[("note.wik", theirs)]);
    let bases = cache(&[base]);
    let remote_contents = cache(&[theirs]);
    let ignore = SyncIgnore::empty();

    let plan = Fixture {
        local: &local,
        state: &state,
        remote: &remote,
        bases: &bases,
        remote_contents: &remote_contents,
        ignore: &ignore,
        target: &target(),
        remote_head: Some("head-1"),
        merge_extensions: &["wik"],
    }
    .result()
    .unwrap();
    assert_eq!(plan.uploads[0].content, b"one\nOURS\nthree\nTHEIRS\nfive\n");
    assert!(plan.conflict_copies.is_empty());

    let plan = run(&local, &state, &remote, &bases, &remote_contents, &ignore);
    assert_eq!(plan.conflict_copies.len(), 1);
}

#[test]
fn a_conflict_without_the_remote_content_leaves_the_path_alone() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [Warning::RemoteContentUnavailable {
            path: path("note.md")
        }]
    );
}

#[test]
fn a_conflict_with_mismatched_cached_content_leaves_the_path_alone() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);
    let wrong_contents = BTreeMap::from([(blob_sha(theirs.as_bytes()), b"wrong\n".to_vec())]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &wrong_contents,
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [Warning::RemoteContentUnavailable {
            path: path("note.md")
        }]
    );
}

#[test]
fn ignored_and_reserved_paths_get_no_actions_or_state_updates() {
    let ignore = SyncIgnore::parse("*.tmp\nignored/\n").unwrap();
    let local = files(&[
        ("draft.tmp", "x"),
        ("ignored/modified.md", "old\n"),
        ("ignored/note.md", "x"),
        ("ignored/deleted.md", "old\n"),
        ("kept.md", "kept\n"),
        (".app/cache/blob", "cache"),
        (".app/local/sync-state.json", "state"),
    ]);
    let state = state(&[
        ("ignored/deleted.md", "old\n"),
        ("ignored/modified.md", "old\n"),
    ]);
    let remote = remote(&[
        ("ignored/modified.md", "new\n"),
        ("ignored/remote.md", "remote\n"),
    ]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &ignore,
    );

    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("kept.md"),
            content: b"kept\n".to_vec(),
            blob: blob_sha(b"kept\n"),
            expected_local_blob: blob_sha(b"kept\n"),
        }]
    );
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path("kept.md"),
            blob: blob_sha(b"kept\n"),
        }]
    );
    assert!(plan.downloads.is_empty());
    assert!(plan.deletions.is_empty());
}

#[test]
fn ignored_paths_never_delete_the_other_side() {
    // The local copy is gone and the remote one is ignored: do not delete it remotely.
    let ignore = SyncIgnore::parse("private/\n").unwrap();
    let state = state(&[("private/secret.md", "old\n")]);
    let remote = remote(&[("private/secret.md", "old\n")]);

    let plan = run(
        &[],
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &ignore,
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
}

#[test]
fn reserved_trees_are_never_synced_in_either_direction() {
    let local = files(&[
        (".app/local/local.md", "local\n"),
        (".app/local/changed.md", "local\n"),
    ]);
    let mut state = SyncState::new();
    state.set_target(target());
    state.set_blob(&path(".app/local/local.md"), blob_sha(b"old\n"));
    state.set_blob(&path(".app/cache/cached.md"), blob_sha(b"old\n"));
    let remote = remote(&[
        (".app/cache/remote.md", "remote\n"),
        (".app/local/changed.md", "remote\n"),
    ]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert!(plan.warnings.is_empty());
}

#[test]
fn an_oversized_file_warns_instead_of_uploading() {
    let size = usize::try_from(MAX_SYNC_BYTES).unwrap() + 1;
    let local = [LocalFile {
        path: path("huge.bin"),
        content: vec![b'a'; size],
    }];

    let plan = run(
        &local,
        &SyncState::new(),
        &empty(),
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.uploads.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [Warning::FileTooLarge {
            path: path("huge.bin"),
            size: MAX_SYNC_BYTES + 1,
        }]
    );
    assert!(plan.is_empty());
}

#[test]
fn a_conflict_with_an_oversized_side_leaves_both_versions_in_place() {
    let base = "line\n";
    let ours = "ours\n";
    let size = usize::try_from(MAX_SYNC_BYTES).unwrap() + 1;
    let theirs = vec![b'a'; size];
    let note = path("note.md");
    let local = files(&[(note.as_str(), ours)]);
    let state = state(&[(note.as_str(), base)]);
    let remote = BTreeMap::from([(note.clone(), blob_sha(&theirs))]);
    let remote_contents = BTreeMap::from([(blob_sha(&theirs), theirs)]);

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &remote_contents,
        &SyncIgnore::empty(),
    );

    assert!(
        plan.is_empty(),
        "the local version must not overwrite the remote one"
    );
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [Warning::FileTooLarge {
            path: note,
            size: MAX_SYNC_BYTES + 1,
        }]
    );
}

#[test]
fn another_target_is_compared_from_scratch_without_deletions() {
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("owner/vault", "work"));
    state.set_blob(&path("removed.md"), blob_sha(b"old\n"));
    state.set_blob(&path("deleted.md"), blob_sha(b"old\n"));

    let local = files(&[("removed.md", "old\n")]);
    let remote = remote(&[("deleted.md", "old\n")]);

    let plan = Fixture {
        local: &local,
        state: &state,
        remote: &remote,
        bases: &BlobCache::new(),
        remote_contents: &BlobCache::new(),
        ignore: &SyncIgnore::empty(),
        target: &target(),
        remote_head: Some("head-1"),
        merge_extensions: MERGEABLE_EXTENSIONS,
    }
    .result()
    .unwrap();

    assert!(
        plan.deletions.is_empty(),
        "a state from another branch must not infer deletions"
    );
    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("removed.md"),
            content: b"old\n".to_vec(),
            blob: blob_sha(b"old\n"),
            expected_local_blob: blob_sha(b"old\n"),
        }]
    );
    assert_eq!(
        plan.downloads,
        [Download {
            path: path("deleted.md"),
            blob: blob_sha(b"old\n"),
            expected_local_blob: None,
        }]
    );
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Set {
                path: path("deleted.md"),
                blob: blob_sha(b"old\n"),
            },
            StateUpdate::Set {
                path: path("removed.md"),
                blob: blob_sha(b"old\n"),
            },
        ]
    );
}

#[test]
fn another_target_does_not_merge_against_the_old_base() {
    let base = "one\ntwo\nthree\nfour\nfive\n";
    let ours = "one\nOURS\nthree\nfour\nfive\n";
    let theirs = "one\ntwo\nthree\nTHEIRS\nfive\n";
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("owner/vault", "work"));
    state.set_blob(&path("note.md"), blob_sha(base.as_bytes()));
    let local = files(&[("note.md", ours)]);
    let remote = remote(&[("note.md", theirs)]);

    let plan = Fixture {
        local: &local,
        state: &state,
        remote: &remote,
        bases: &cache(&[base]),
        remote_contents: &cache(&[theirs]),
        ignore: &SyncIgnore::empty(),
        target: &target(),
        remote_head: Some("head-1"),
        merge_extensions: MERGEABLE_EXTENSIONS,
    }
    .result()
    .unwrap();

    assert_eq!(plan.conflict_copies.len(), 1);
    assert_eq!(plan.uploads[0].content, ours.as_bytes());
    assert!(plan.uploads[0].content != b"one\nOURS\nthree\nTHEIRS\nfive\n");
}

#[test]
fn a_plan_without_a_remote_head_keeps_it_unset() {
    let local = files(&[("note.md", "new\n")]);
    let plan = Fixture {
        local: &local,
        state: &SyncState::new(),
        remote: &empty(),
        bases: &BlobCache::new(),
        remote_contents: &BlobCache::new(),
        ignore: &SyncIgnore::empty(),
        target: &target(),
        remote_head: None,
        merge_extensions: MERGEABLE_EXTENSIONS,
    }
    .result()
    .unwrap();

    assert_eq!(plan.expected_remote_head, None);
}

#[test]
fn case_aliases_are_deferred_with_a_warning() {
    let local = files(&[("Note.md", "ours\n")]);
    let remote = remote(&[("note.md", "theirs\n")]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [
            Warning::PathCollision {
                path: path("Note.md"),
            },
            Warning::PathCollision {
                path: path("note.md"),
            },
        ]
    );
}

#[test]
fn an_ignored_local_alias_still_defers_the_remote_path() {
    let ignore = SyncIgnore::parse("private/*.md\n").unwrap();
    let local = files(&[("private/note.md", "local\n")]);
    let remote = remote(&[("Private/note.md", "remote\n")]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &ignore,
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [
            Warning::PathCollision {
                path: path("Private/note.md"),
            },
            Warning::PathCollision {
                path: path("private/note.md"),
            },
        ]
    );
}

#[test]
fn file_versus_directory_collisions_are_deferred() {
    let local = files(&[("notes", "local file\n")]);
    let remote = remote(&[("notes/a.md", "remote note\n")]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [
            Warning::PathCollision {
                path: path("notes")
            },
            Warning::PathCollision {
                path: path("notes/a.md"),
            },
        ]
    );
}

#[test]
fn directory_case_aliases_are_deferred() {
    let local = files(&[("Notes/a.md", "a\n")]);
    let remote = remote(&[("notes/b.md", "b\n")]);

    let plan = run(
        &local,
        &SyncState::new(),
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [
            Warning::PathCollision {
                path: path("Notes/a.md"),
            },
            Warning::PathCollision {
                path: path("notes/b.md"),
            },
        ]
    );
}

#[test]
fn a_local_deletion_may_free_a_path_for_a_download() {
    let local = files(&[("notes", "old file\n")]);
    let state = state(&[("notes", "old file\n")]);
    let remote = remote(&[("notes/a.md", "new note\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert_eq!(
        plan.deletions,
        [Deletion {
            path: path("notes"),
            side: Side::Local,
            expected_local_blob: Some(blob_sha(b"old file\n")),
        }]
    );
    assert_eq!(
        plan.downloads,
        [Download {
            path: path("notes/a.md"),
            blob: blob_sha(b"new note\n"),
            expected_local_blob: None,
        }]
    );
    assert!(plan.warnings.is_empty());
    assert_eq!(
        plan.state_updates,
        [
            StateUpdate::Remove {
                path: path("notes")
            },
            StateUpdate::Set {
                path: path("notes/a.md"),
                blob: blob_sha(b"new note\n"),
            },
        ]
    );
}

#[test]
fn a_remote_file_replacing_a_local_directory_is_deferred() {
    // Removing the last file would still leave the directory, which the plan does not remove.
    let local = files(&[("notes/a.md", "old note\n")]);
    let state = state(&[("notes/a.md", "old note\n")]);
    let remote = remote(&[("notes", "new file\n")]);

    let plan = run(
        &local,
        &state,
        &remote,
        &BlobCache::new(),
        &BlobCache::new(),
        &SyncIgnore::empty(),
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [
            Warning::PathCollision {
                path: path("notes")
            },
            Warning::PathCollision {
                path: path("notes/a.md"),
            },
        ]
    );
}

#[test]
fn a_conflict_copy_skips_an_ignored_name() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);
    let ignore = SyncIgnore::parse("note (conflict 2026-11-29).md\n").unwrap();

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &ignore,
    );

    assert_eq!(
        plan.conflict_copies[0].path,
        path("note (conflict 2026-11-29 2).md")
    );
    assert!(plan.warnings.is_empty());
}

#[test]
fn a_conflict_copy_defers_when_every_name_is_ignored() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);
    let ignore = SyncIgnore::parse("note (conflict *).md\n").unwrap();

    let plan = run(
        &local,
        &state,
        &remote,
        &cache(&[base]),
        &cache(&[theirs]),
        &ignore,
    );

    assert!(plan.is_empty());
    assert!(plan.state_updates.is_empty());
    assert_eq!(
        plan.warnings,
        [Warning::ConflictCopyIgnored {
            path: path("note.md")
        }]
    );
}

#[test]
fn an_invalid_conflict_date_is_an_error() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let state = state(&[("note.md", base)]);
    let remote = remote(&[("note.md", theirs)]);
    let bases = cache(&[base]);
    let remote_contents = cache(&[theirs]);
    let ignore = SyncIgnore::empty();

    let error = plan_changes(&PlanInput {
        local: &local,
        state: &state,
        target: &target(),
        remote: &remote,
        remote_head: Some("head-1"),
        bases: &bases,
        remote_contents: &remote_contents,
        ignore: &ignore,
        merge_extensions: MERGEABLE_EXTENSIONS,
        date: "2026-11-29 19:50",
    })
    .expect_err("a colon cannot appear in a vault path");

    assert!(
        matches!(error, core_sync::SyncError::InvalidPath(_)),
        "{error}"
    );
}
