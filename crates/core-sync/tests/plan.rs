use std::collections::BTreeMap;

use core_sync::{
    BlobCache, ConflictCopy, Deletion, Download, LocalFile, MAX_SYNC_BYTES, PlanInput, Side,
    SyncIgnore, SyncPlan, SyncState, Upload, Warning, blob_sha, plan_changes,
};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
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

fn try_run(
    local: &[LocalFile],
    state: &SyncState,
    remote: &BTreeMap<VaultPath, String>,
    bases: &BlobCache,
    remote_contents: &BlobCache,
    ignore: &SyncIgnore,
) -> core_sync::Result<SyncPlan> {
    plan_changes(&PlanInput {
        local,
        state,
        remote,
        bases,
        remote_contents,
        ignore,
        date: "2026-11-29",
    })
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

fn empty() -> BTreeMap<VaultPath, String> {
    BTreeMap::new()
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

    assert_eq!(
        plan.uploads,
        [
            Upload {
                path: path("a.md"),
                content: b"new\n".to_vec(),
                blob: blob_sha(b"new\n"),
            },
            Upload {
                path: path("b.md"),
                content: b"edited\n".to_vec(),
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
            },
            Download {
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
            },
            Deletion {
                path: path("remote-deleted.md"),
                side: Side::Local,
            },
        ]
    );
    assert!(plan.uploads.is_empty());
    assert!(plan.downloads.is_empty());
}

#[test]
fn a_path_deleted_on_both_sides_needs_no_action() {
    let mut state = SyncState::new();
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
        }]
    );
    assert_eq!(
        plan.downloads,
        [Download {
            path: path("local-deleted.md"),
            blob: blob_sha(b"edited remotely\n"),
        }]
    );
    assert!(
        plan.deletions.is_empty(),
        "the edits win over both deletions"
    );
    assert!(plan.conflict_copies.is_empty());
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
        }]
    );
    assert_eq!(
        plan.uploads,
        [Upload {
            path: path("note.md"),
            content: ours.as_bytes().to_vec(),
            blob: blob_sha(ours.as_bytes()),
        }],
        "the local version stays at the original path"
    );
    assert!(
        !plan.uploads.is_empty() && !plan.conflict_copies.is_empty(),
        "both versions are present"
    );
    assert!(plan.downloads.is_empty());
    assert!(plan.warnings.is_empty());
}

#[test]
fn a_conflict_copy_skips_names_already_in_use() {
    let base = "line\n";
    let ours = "ours\n";
    let theirs = "theirs\n";
    let local = files(&[("note.md", ours)]);
    let mut state = state(&[("note.md", base)]);
    state.set_blob(&path("note (conflict 2026-11-29).md"), "already taken");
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
fn identical_additions_need_no_work() {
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
    assert_eq!(
        plan.warnings,
        [Warning::RemoteContentUnavailable {
            path: path("note.md")
        }]
    );
}

#[test]
fn ignored_paths_are_not_uploaded_downloaded_or_deleted() {
    let ignore = SyncIgnore::parse("*.tmp\nignored/\n").unwrap();
    let local = files(&[
        ("draft.tmp", "x"),
        ("ignored/modified.md", "old\n"),
        ("ignored/note.md", "x"),
        ("ignored/deleted.md", "old\n"),
        ("kept.md", "kept\n"),
        (".app/cache/blob", "cache"),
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
        }]
    );
    assert!(plan.downloads.is_empty());
    assert!(plan.deletions.is_empty());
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
    assert_eq!(
        plan.warnings,
        [Warning::FileTooLarge {
            path: note,
            size: MAX_SYNC_BYTES + 1,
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
        remote: &remote,
        bases: &bases,
        remote_contents: &remote_contents,
        ignore: &ignore,
        date: "2026-11-29 19:50",
    })
    .expect_err("a colon cannot appear in a vault path");

    assert!(
        matches!(error, core_sync::SyncError::InvalidPath(_)),
        "{error}"
    );
}
