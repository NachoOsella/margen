use std::collections::BTreeMap;

use core_sync::{
    BlobCache, Download, EXAMS_LOG_PATH, LocalFile, MERGEABLE_EXTENSIONS, PlanInput,
    REVIEWS_LOG_PATH, StateUpdate, SyncIgnore, SyncPlan, SyncState, SyncTarget, blob_sha,
    plan_changes,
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

fn run(
    local: &[LocalFile],
    state: &SyncState,
    remote: &BTreeMap<VaultPath, String>,
    bases: &BlobCache,
    remote_contents: &BlobCache,
) -> SyncPlan {
    plan_changes(&PlanInput {
        local,
        local_complete: true,
        state,
        target: &target(),
        remote,
        remote_complete: true,
        remote_head: Some("head-1"),
        bases,
        remote_contents,
        ignore: &SyncIgnore::empty(),
        merge_extensions: MERGEABLE_EXTENSIONS,
        date: "2026-11-29",
    })
    .expect("the plan is valid")
}

fn merged_reviews(local_extra: &str, remote_extra: &str) -> (String, String, String) {
    let base = "{\"id\":\"base\"}\n";
    let local = format!("{base}{local_extra}\n");
    let remote = format!("{base}{remote_extra}\n");
    (base.to_owned(), local, remote)
}

#[test]
fn concurrent_reviews_are_reconciled_without_a_conflict_copy() {
    let (base, local, remote_text) = merged_reviews(
        "{\"id\":\"laptop\",\"rating\":3}",
        "{\"id\":\"phone\",\"rating\":4}",
    );
    let local_files = files(&[(REVIEWS_LOG_PATH, &local)]);
    let state = state(&[(REVIEWS_LOG_PATH, &base)]);
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, &remote_text)]);
    let bases = cache(&[&base]);
    let remote_contents = cache(&[&remote_text]);

    let plan = run(&local_files, &state, &remote_tree, &bases, &remote_contents);

    assert!(plan.needs_commit);
    assert_eq!(plan.uploads.len(), 1);
    assert_eq!(plan.downloads.len(), 0);
    assert!(
        plan.conflict_copies.is_empty(),
        "a JSONL log never gets a copy"
    );
    assert!(plan.warnings.is_empty());
    assert!(
        plan.uploads
            .iter()
            .all(|upload| !upload.path.as_str().contains("(conflict"))
    );

    let upload = &plan.uploads[0];
    assert_eq!(upload.path, path(REVIEWS_LOG_PATH));
    let text = String::from_utf8(upload.content.clone()).expect("UTF-8");
    assert_eq!(text.lines().count(), 3);
    assert!(text.contains("\"laptop\""));
    assert!(text.contains("\"phone\""));
    assert_eq!(upload.blob, blob_sha(&upload.content));
    assert_eq!(upload.expected_local_blob, blob_sha(local.as_bytes()));
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path(REVIEWS_LOG_PATH),
            blob: upload.blob.clone(),
        }]
    );
}

#[test]
fn concurrent_adds_without_a_common_base_are_reconciled() {
    let local = "{\"id\":\"one\"}\n{\"id\":\"laptop\"}\n";
    let remote_text = "{\"id\":\"one\"}\n{\"id\":\"phone\"}\n";
    let local_files = files(&[(REVIEWS_LOG_PATH, local)]);
    let state = SyncState::new();
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_text)]);
    let bases = BlobCache::new();
    let remote_contents = cache(&[remote_text]);

    let plan = run(&local_files, &state, &remote_tree, &bases, &remote_contents);

    assert_eq!(plan.uploads.len(), 1);
    assert!(plan.conflict_copies.is_empty());
    let text = String::from_utf8(plan.uploads[0].content.clone()).expect("UTF-8");
    assert_eq!(text.lines().count(), 3);
}

#[test]
fn concurrent_exam_edits_are_reconciled() {
    let base = "{\"id\":\"exam\",\"name\":\"Bio\",\"date\":\"2026-01-10\"}\n";
    let local = format!("{base}{{\"id\":\"exam\",\"name\":\"Biology\"}}\n");
    let remote_text = format!("{base}{{\"id\":\"exam\",\"name\":\"Bio\",\"deleted\":true}}\n");
    let local_files = files(&[(EXAMS_LOG_PATH, &local)]);
    let state = state(&[(EXAMS_LOG_PATH, base)]);
    let remote_tree = remote(&[(EXAMS_LOG_PATH, &remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[&remote_text]),
    );

    assert_eq!(plan.uploads.len(), 1);
    assert!(plan.conflict_copies.is_empty());
    let text = String::from_utf8(plan.uploads[0].content.clone()).expect("UTF-8");
    assert_eq!(text.lines().count(), 3);
    assert!(text.contains("Biology"));
    assert!(text.contains("\"deleted\":true"));
}

#[test]
fn a_remote_deletion_keeps_the_reviews_appended_locally() {
    let base = "{\"id\":\"base\"}\n";
    let local = "{\"id\":\"base\"}\n{\"id\":\"new\"}\n";
    let local_files = files(&[(REVIEWS_LOG_PATH, local)]);
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let remote_tree = remote(&[]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &BlobCache::new(),
        &BlobCache::new(),
    );

    assert_eq!(plan.uploads.len(), 1);
    assert_eq!(plan.uploads[0].content, local.as_bytes());
    assert!(plan.deletions.is_empty(), "the edit wins over the deletion");
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path(REVIEWS_LOG_PATH),
            blob: blob_sha(local.as_bytes()),
        }]
    );
}

#[test]
fn a_local_deletion_keeps_the_reviews_appended_remotely() {
    let base = "{\"id\":\"base\"}\n";
    let remote_text = "{\"id\":\"base\"}\n{\"id\":\"new\"}\n";
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_text)]);

    let plan = run(
        &[],
        &state,
        &remote_tree,
        &BlobCache::new(),
        &BlobCache::new(),
    );

    assert_eq!(
        plan.downloads,
        [Download {
            group: 0,
            path: path(REVIEWS_LOG_PATH),
            blob: blob_sha(remote_text.as_bytes()),
            expected_local_blob: None,
        }]
    );
    assert!(
        plan.deletions.is_empty(),
        "the remote edit wins over the local deletion"
    );
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path(REVIEWS_LOG_PATH),
            blob: blob_sha(remote_text.as_bytes()),
        }]
    );
}

#[test]
fn a_study_log_whose_remote_side_is_the_union_is_pulled() {
    let base = "{\"id\":\"base\"}\n";
    let local = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let remote_text = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n{\"id\":\"phone\"}\n";
    let local_files = files(&[(REVIEWS_LOG_PATH, local)]);
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[remote_text]),
    );

    assert!(plan.uploads.is_empty());
    assert_eq!(plan.downloads.len(), 1);
    assert!(!plan.needs_commit, "the union is already remote");
    assert_eq!(
        plan.downloads[0].expected_local_blob,
        Some(blob_sha(local.as_bytes()))
    );
    assert_eq!(
        plan.state_updates,
        [StateUpdate::Set {
            path: path(REVIEWS_LOG_PATH),
            blob: plan.downloads[0].blob.clone(),
        }]
    );
}

#[test]
fn a_non_study_jsonl_still_uses_a_conflict_copy() {
    let base = "{\"a\":1}\n";
    let local = "{\"a\":2}\n";
    let remote_text = "{\"a\":3}\n";
    let local_files = files(&[("data.jsonl", local)]);
    let state = state(&[("data.jsonl", base)]);
    let remote_tree = remote(&[("data.jsonl", remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[remote_text]),
    );

    assert_eq!(plan.uploads.len(), 1);
    assert_eq!(plan.conflict_copies.len(), 1);
    assert_eq!(
        plan.conflict_copies[0].path,
        path("data (conflict 2026-11-29).jsonl")
    );
    assert_eq!(plan.uploads[0].content, local.as_bytes());
}

#[test]
fn a_study_log_and_a_note_in_the_same_batch_keep_their_own_rules() {
    let base_log = "{\"id\":\"base\"}\n";
    let local_log = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let remote_log = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let base_note = "one\n";
    let local_note = "one\ntwo\n";
    let remote_note = "one\nthree\n";

    let local_files = files(&[(REVIEWS_LOG_PATH, local_log), ("note.md", local_note)]);
    let mut state = SyncState::new();
    state.set_target(target());
    state.set_blob(&path(REVIEWS_LOG_PATH), blob_sha(base_log.as_bytes()));
    state.set_blob(&path("note.md"), blob_sha(base_note.as_bytes()));
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_log), ("note.md", remote_note)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base_log, base_note]),
        &cache(&[remote_log, remote_note]),
    );

    assert_eq!(plan.uploads.len(), 2);
    assert_eq!(plan.conflict_copies.len(), 1, "the note keeps a copy");
    assert_eq!(
        plan.conflict_copies[0].path,
        path("note (conflict 2026-11-29).md")
    );
    assert!(
        plan.uploads
            .iter()
            .any(|upload| upload.path == path(REVIEWS_LOG_PATH))
    );
}

#[test]
fn malformed_and_duplicate_study_lines_are_carried_once() {
    let base = "{\"id\":\"base\"}\n";
    let local = "{\"id\":\"base\"}\nnot json\n{\"id\":\"base\"}\n";
    let remote_text = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let local_files = files(&[(EXAMS_LOG_PATH, local)]);
    let state = state(&[(EXAMS_LOG_PATH, base)]);
    let remote_tree = remote(&[(EXAMS_LOG_PATH, remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[remote_text]),
    );

    assert_eq!(plan.uploads.len(), 1);
    assert!(plan.conflict_copies.is_empty());
    let text = String::from_utf8(plan.uploads[0].content.clone()).expect("UTF-8");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines.iter().filter(|line| **line == "not json").count(), 1);
}

#[test]
fn both_devices_compute_the_same_merged_study_log() {
    let base = "{\"id\":\"base\"}\n";
    let laptop = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let phone = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let laptop_files = files(&[(REVIEWS_LOG_PATH, laptop)]);
    let phone_files = files(&[(REVIEWS_LOG_PATH, phone)]);
    let laptop_plan = run(
        &laptop_files,
        &state,
        &remote(&[(REVIEWS_LOG_PATH, phone)]),
        &cache(&[base]),
        &cache(&[phone]),
    );
    let phone_plan = run(
        &phone_files,
        &state,
        &remote(&[(REVIEWS_LOG_PATH, laptop)]),
        &cache(&[base]),
        &cache(&[laptop]),
    );

    assert_eq!(laptop_plan.uploads.len(), 1);
    assert_eq!(phone_plan.uploads.len(), 1);
    assert_eq!(
        laptop_plan.uploads[0].content, phone_plan.uploads[0].content,
        "the merge does not depend on which device runs it"
    );
}

#[test]
fn a_device_that_merges_again_adopts_the_same_log_instead_of_uploading() {
    let base = "{\"id\":\"base\"}\n";
    let laptop = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let phone = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let first = run(
        &files(&[(REVIEWS_LOG_PATH, laptop)]),
        &state,
        &remote(&[(REVIEWS_LOG_PATH, phone)]),
        &cache(&[base]),
        &cache(&[phone]),
    );
    let merged = String::from_utf8(first.uploads[0].content.clone()).expect("UTF-8");

    // The other device has the merged log remotely and its own old log locally. Its merge is the
    // remote log, so it pulls instead of uploading a new order and the devices converge.
    let second = run(
        &files(&[(REVIEWS_LOG_PATH, phone)]),
        &state,
        &remote(&[(REVIEWS_LOG_PATH, &merged)]),
        &cache(&[base]),
        &cache(&[&merged]),
    );

    assert!(second.uploads.is_empty());
    assert_eq!(second.downloads.len(), 1);
    assert_eq!(second.downloads[0].blob, blob_sha(merged.as_bytes()));
    assert!(!second.needs_commit);
}

#[test]
fn a_study_log_conflict_never_plans_a_local_deletion() {
    let base = "{\"id\":\"base\"}\n";
    let local = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let remote_text = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let local_files = files(&[(REVIEWS_LOG_PATH, local)]);
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[remote_text]),
    );

    assert!(plan.deletions.is_empty());
}

#[test]
fn a_study_log_upload_carries_the_expected_local_blob() {
    let base = "{\"id\":\"base\"}\n";
    let local = "{\"id\":\"base\"}\n{\"id\":\"laptop\"}\n";
    let remote_text = "{\"id\":\"base\"}\n{\"id\":\"phone\"}\n";
    let local_files = files(&[(REVIEWS_LOG_PATH, local)]);
    let state = state(&[(REVIEWS_LOG_PATH, base)]);
    let remote_tree = remote(&[(REVIEWS_LOG_PATH, remote_text)]);

    let plan = run(
        &local_files,
        &state,
        &remote_tree,
        &cache(&[base]),
        &cache(&[remote_text]),
    );

    assert_eq!(plan.uploads.len(), 1);
    assert_eq!(
        plan.uploads[0].expected_local_blob,
        blob_sha(local.as_bytes())
    );
    assert_eq!(plan.uploads[0].blob, blob_sha(&plan.uploads[0].content));
}
