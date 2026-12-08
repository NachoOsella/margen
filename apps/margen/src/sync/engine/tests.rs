//! The sync session driven by a scripted GitHub, through the same [`HttpClient`] the window uses.
//!
//! No test opens a socket: the fake answers the Git Data routes the client calls, so the whole
//! session — compare, plan, local writes, commit — runs for real against a vault in a temporary
//! folder.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use core_github::{HttpClient, HttpRequest, HttpResponse, Method, Token, TransportError};
use serde_json::{Value, json};

use super::*;

/// The instant every test syncs at: 2026-09-21, 14:13:20 UTC.
const NOW: u64 = 1_790_000_000;

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("the scripted transport never suspends"),
    }
}

fn run_sync(fake: &Fake, root: &Path) -> Result<SyncSummary, SyncFailure> {
    run_sync_with_progress(fake, root, |_| {})
}

fn run_sync_with_progress(
    fake: &Fake,
    root: &Path,
    progress: impl FnMut(Progress),
) -> Result<SyncSummary, SyncFailure> {
    let run = Run {
        root: root.to_path_buf(),
        repo: Repo::parse("o/vault").expect("a repository coordinate"),
        branch: "main".to_owned(),
        device: "test".to_owned(),
        now: UNIX_EPOCH + Duration::from_secs(NOW),
    };
    block_on(sync(
        fake.clone(),
        Token::new("gho_test_token"),
        &run,
        progress,
    ))
}

fn temp_vault(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("margen-sync-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(root.join(".app")).expect("the temporary vault folder");
    root
}

fn write(root: &Path, path: &str, content: &str) {
    let target = root.join(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).expect("the note's folder");
    }
    std::fs::write(target, content).expect("the note");
}

fn read(root: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(root.join(path)).ok()
}

/// Every file under `.trash`, as `(path, bytes)`.
fn trash(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    collect(&root.join(".trash"), &mut found);
    // Bucket manifests and markers sit beside the bucket folders; only trashed notes count.
    found.retain(|(path, _)| {
        path.strip_prefix(root.join(".trash"))
            .is_ok_and(|relative| relative.components().count() > 1)
    });
    found
}

fn collect(folder: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, found);
        } else if let Ok(bytes) = std::fs::read(&path) {
            found.push((path, bytes));
        }
    }
}

#[test]
fn the_first_sync_uploads_the_vault_and_seeds_an_empty_repository() {
    let root = temp_vault("first");
    write(&root, "Notes/Today.md", "first draft\n");
    write(&root, ".app/settings.toml", "[editor]\nfont_size = 16.0\n");
    let fake = Fake::default();

    let mut steps = Vec::new();
    let summary = run_sync_with_progress(&fake, &root, |step| {
        if matches!(step, Progress::Uploading { .. } | Progress::Publishing) {
            assert!(
                !fake.files().contains_key("Notes/Today.md"),
                "the branch has not moved"
            );
        }
        steps.push(step);
    })
    .expect("the first sync succeeds");

    assert_eq!(
        steps,
        [
            Progress::ReadingVault,
            Progress::CheckingGitHub,
            Progress::Comparing,
            Progress::Uploading {
                completed: 0,
                total: 2
            },
            Progress::Uploading {
                completed: 1,
                total: 2
            },
            Progress::Publishing,
            Progress::Saving,
        ]
    );
    assert_eq!(summary.uploaded, 2, "both files were pushed");
    assert_eq!(summary.downloaded, 0);
    let remote = fake.files();
    assert_eq!(
        remote.get("Notes/Today.md").map(Vec::as_slice),
        Some(b"first draft\n".as_slice())
    );
    assert!(remote.contains_key(".app/settings.toml"));
    assert_eq!(
        remote.get(SEED_PATH).map(Vec::as_slice),
        Some(b"".as_slice()),
        "the empty repository was seeded so a batch has a parent"
    );

    let state = std::fs::read_to_string(root.join(core_sync::SYNC_STATE_PATH))
        .expect("the sync state is written");
    assert!(state.contains("Notes/Today.md"), "{state}");
    assert!(state.contains("o/vault"), "{state}");

    let cached = std::fs::read_dir(root.join(CACHE_DIR))
        .expect("the base blobs are cached")
        .count();
    assert_eq!(cached, 2, "one cached base per synced file");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_sync_prunes_the_base_blobs_the_written_state_no_longer_references() {
    let root = temp_vault("prune");
    write(&root, "A.md", "a one\n");
    write(&root, "B.md", "b one\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    let stale = blob_sha(b"a one\n");
    let kept_b = blob_sha(b"b one\n");
    assert!(root.join(CACHE_DIR).join(&stale).exists());
    assert!(root.join(CACHE_DIR).join(&kept_b).exists());

    write(&root, "A.md", "a two\n");
    let summary = run_sync(&fake, &root).expect("the second sync succeeds");
    let kept_a = blob_sha(b"a two\n");

    assert!(
        !root.join(CACHE_DIR).join(&stale).exists(),
        "the unreferenced base is gone"
    );
    assert!(root.join(CACHE_DIR).join(&kept_a).exists());
    assert!(
        root.join(CACHE_DIR).join(&kept_b).exists(),
        "the unchanged note's base stays"
    );
    assert!(summary.warnings.is_empty(), "{summary:?}");

    let state = core_sync::SyncState::from_json(
        &std::fs::read_to_string(root.join(core_sync::SYNC_STATE_PATH))
            .expect("the state is written"),
    )
    .expect("the state parses");
    for entry in std::fs::read_dir(root.join(CACHE_DIR)).expect("the cache folder") {
        let name = entry
            .expect("a cache entry")
            .file_name()
            .into_string()
            .expect("a UTF-8 blob name");
        assert!(
            state.blobs().any(|blob| blob == name),
            "every cached base is referenced: {name}"
        );
    }
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_second_sync_with_no_edits_transfers_nothing() {
    let root = temp_vault("repeat");
    write(&root, "Notes/Today.md", "first draft\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");
    let commits = fake.commit_count();

    let summary = run_sync(&fake, &root).expect("the second sync succeeds");

    assert!(
        summary.is_quiet(),
        "nothing to send or receive: {summary:?}"
    );
    assert_eq!(fake.commit_count(), commits, "the branch did not move");
    assert_eq!(summary.head.as_deref(), Some(fake.head().as_str()));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_conflict_keeps_both_versions_and_pushes_the_local_one() {
    let root = temp_vault("conflict");
    write(&root, "Notes/Today.md", "ours version one\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    // Another device edits the note, and this one edits it too.
    fake.set_remote("Notes/Today.md", "theirs version two\n");
    write(&root, "Notes/Today.md", "ours version two\n");

    let summary = run_sync(&fake, &root).expect("the conflicting sync succeeds");

    let copy = format!("Notes/Today (conflict {}).md", date_string(NOW));
    assert_eq!(summary.copies, vec![copy.clone()], "{summary:?}");
    assert_eq!(
        read(&root, &copy).as_deref(),
        Some("theirs version two\n"),
        "the remote version is preserved as a copy"
    );
    assert_eq!(
        read(&root, "Notes/Today.md").as_deref(),
        Some("ours version two\n"),
        "the local note keeps this device's edit"
    );
    let remote = fake.files();
    assert_eq!(
        remote.get("Notes/Today.md").map(Vec::as_slice),
        Some(b"ours version two\n".as_slice())
    );
    assert_eq!(
        remote.get(copy.as_str()).map(Vec::as_slice),
        Some(b"theirs version two\n".as_slice()),
        "the remote side holds the copy too"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// A conflict whose copy cannot be created cancels the remote commit. The downloads that run
/// skipped must not be recorded as synced, or the next run reads the stale file as a local edit.
#[test]
fn a_cancelled_commit_never_records_the_downloads_it_skipped() {
    let root = temp_vault("cancel");
    write(&root, "A.md", "a one\n");
    write(&root, "B.md", "b one\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.set_remote("A.md", "a two\n");
    fake.set_remote("C.md", "c new\n");
    fake.set_remote("B.md", "b theirs\n");
    write(&root, "B.md", "b ours\n");
    // Something takes the conflict copy path after the plan chose it.
    let copy = root.join(format!("B (conflict {}).md", date_string(NOW)));
    fake.create_on_guard(copy.clone());

    let first = run_sync(&fake, &root).expect("the first run reports the skip");
    let remote_a = fake.files().get("A.md").cloned();
    assert_eq!(
        remote_a.as_deref(),
        Some(b"a two\n".as_slice()),
        "{first:?}"
    );

    // The next run, with the obstacle gone, must download A and C and keep the remote intact.
    std::fs::remove_file(&copy).ok();
    run_sync(&fake, &root).expect("the second run succeeds");
    let remote = fake.files();
    assert_eq!(
        remote.get("A.md").map(Vec::as_slice),
        Some(b"a two\n".as_slice())
    );
    assert!(remote.contains_key("C.md"), "C stays on the remote");
    assert_eq!(read(&root, "A.md").as_deref(), Some("a two\n"));
    assert_eq!(read(&root, "C.md").as_deref(), Some("c new\n"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_public_repository_is_refused_until_this_vault_confirms_it() {
    let root = temp_vault("public");
    write(&root, "Notes/Today.md", "private thoughts\n");
    let fake = Fake::default();
    fake.make_public();

    let refused = run_sync(&fake, &root).expect_err("a public repository is refused");
    assert!(
        matches!(refused, SyncFailure::PublicRepository(_)),
        "{refused:?}"
    );
    assert!(fake.files().is_empty(), "nothing was uploaded");
    assert_eq!(fake.commit_count(), 0);

    confirm_public(&root, "o/vault").expect("the confirmation is written");
    run_sync(&fake, &root).expect("a confirmed repository syncs");
    assert!(fake.files().contains_key("Notes/Today.md"));

    // The confirmation names one repository: another public one is still refused.
    let other = Repo::parse("o/other").unwrap();
    assert!(!public_confirmed(&root, &other));
    std::fs::remove_dir_all(&root).ok();
}

/// The branch deletes a note, then restores it before the local copy is moved to the trash.
#[test]
fn a_remote_that_changed_after_the_tree_read_stops_a_pull_only_deletion() {
    let root = temp_vault("restore");
    write(&root, "Gone.md", "keep me\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.remove_remote("Gone.md");
    fake.move_on_next_read();
    let refused = run_sync(&fake, &root).expect_err("a moved branch stops the deletion");
    assert!(matches!(refused, SyncFailure::Refused(_)), "{refused:?}");
    assert_eq!(read(&root, "Gone.md").as_deref(), Some("keep me\n"));
    assert!(trash(&root).is_empty());
    std::fs::remove_dir_all(&root).ok();
}

/// A note edited after the vault was scanned is not trashed by a remote deletion.
#[test]
fn a_note_edited_after_the_scan_survives_a_remote_deletion() {
    let root = temp_vault("edit-after-scan");
    write(&root, "Gone.md", "old\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.remove_remote("Gone.md");
    fake.create_on_guard(root.join("Gone.md"));
    let summary = run_sync(&fake, &root).expect("the sync succeeds");
    assert_eq!(summary.deleted_locally, 0, "{summary:?}");
    assert_eq!(read(&root, "Gone.md").as_deref(), Some("occupied\n"));
    assert!(trash(&root).is_empty(), "the edited note is not trashed");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_note_both_sides_edited_differently_is_merged_when_the_lines_do_not_overlap() {
    let root = temp_vault("merge");
    write(&root, "Plan.md", "one\ntwo\nthree\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.set_remote("Plan.md", "one\ntwo\nthree\ntheirs\n");
    write(&root, "Plan.md", "ours\none\ntwo\nthree\n");

    let summary = run_sync(&fake, &root).expect("the merging sync succeeds");

    assert!(summary.copies.is_empty(), "{summary:?}");
    assert_eq!(
        read(&root, "Plan.md").as_deref(),
        Some("ours\none\ntwo\nthree\ntheirs\n")
    );
    assert_eq!(
        fake.files().get("Plan.md").map(Vec::as_slice),
        Some(b"ours\none\ntwo\nthree\ntheirs\n".as_slice())
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_remote_deletion_moves_the_local_copy_to_the_trash() {
    let root = temp_vault("deleted");
    write(&root, "Notes/Gone.md", "keep me somewhere\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.remove_remote("Notes/Gone.md");
    let summary = run_sync(&fake, &root).expect("the deletion sync succeeds");

    assert_eq!(summary.deleted_locally, 1, "{summary:?}");
    assert_eq!(
        read(&root, "Notes/Gone.md"),
        None,
        "the note left the vault"
    );
    let trashed = trash(&root);
    assert_eq!(trashed.len(), 1, "{trashed:?}");
    assert_eq!(
        trashed[0].1, b"keep me somewhere\n",
        "the bytes are in the trash, not destroyed"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_branch_that_moved_before_the_batch_stops_the_sync_without_writing() {
    let root = temp_vault("moved");
    write(&root, "Notes/Today.md", "first draft\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");
    write(&root, "Notes/Today.md", "edited while offline\n");
    fake.move_on_next_read();

    let failure = run_sync(&fake, &root).expect_err("the branch moved");

    assert!(
        matches!(&failure, SyncFailure::Refused(message) if message.contains("another device")),
        "{failure:?}"
    );
    assert_eq!(
        read(&root, "Notes/Today.md").as_deref(),
        Some("edited while offline\n"),
        "the local edit was not touched"
    );
    assert_eq!(
        fake.files().get("Notes/Today.md").map(Vec::as_slice),
        Some(b"first draft\n".as_slice()),
        "the remote note was not replaced"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_truncated_tree_defers_conflicts_and_deletions() {
    let root = temp_vault("truncated");
    write(&root, "Notes/Kept.md", "keep\n");
    write(&root, "Notes/Both.md", "base\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    fake.set_remote("Notes/Both.md", "theirs\n");
    fake.remove_remote("Notes/Kept.md");
    write(&root, "Notes/Both.md", "ours\n");
    fake.truncate();

    let summary = run_sync(&fake, &root).expect("the incomplete sync still finishes");

    assert_eq!(
        read(&root, "Notes/Both.md").as_deref(),
        Some("ours\n"),
        "the conflicted note is untouched"
    );
    assert_eq!(
        read(&root, "Notes/Kept.md").as_deref(),
        Some("keep\n"),
        "a partial listing never implies a deletion"
    );
    assert!(
        summary.warnings.iter().any(|warning| matches!(
            warning,
            SyncWarning::Plan(core_sync::Warning::IncompleteSnapshot { .. })
        )),
        "{summary:?}"
    );
    assert!(trash(&root).is_empty(), "nothing was removed");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_deleted_local_note_is_removed_from_the_branch() {
    let root = temp_vault("local-delete");
    write(&root, "Notes/Old.md", "old\n");
    write(&root, "Notes/New.md", "new\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    std::fs::remove_file(root.join("Notes/Old.md")).expect("the note is deleted locally");
    let summary = run_sync(&fake, &root).expect("the deletion sync succeeds");

    assert_eq!(summary.deleted_remotely, 1, "{summary:?}");
    assert!(
        !fake.files().contains_key("Notes/Old.md"),
        "the remote tree dropped the path"
    );
    assert!(fake.files().contains_key("Notes/New.md"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_sync_state_of_another_branch_is_not_a_baseline() {
    let root = temp_vault("retarget");
    write(&root, "Notes/Today.md", "same bytes\n");
    let fake = Fake::default();
    run_sync(&fake, &root).expect("the first sync succeeds");

    let run = Run {
        root: root.clone(),
        repo: Repo::parse("o/vault").expect("a repository coordinate"),
        branch: "notes".to_owned(),
        device: "test".to_owned(),
        now: UNIX_EPOCH + Duration::from_secs(NOW),
    };
    let failure = block_on(sync(
        fake.clone(),
        Token::new("gho_test_token"),
        &run,
        |_| {},
    ))
    .expect_err("the branch does not exist");

    assert!(
        matches!(&failure, SyncFailure::Refused(message) if message.contains("no branch notes")),
        "{failure:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn ignored_paths_never_reach_the_comparison() {
    let root = temp_vault("ignored");
    write(&root, ".syncignore", "private/\n");
    write(&root, "private/secret.md", "do not upload\n");
    write(&root, "Public.md", "hello\n");
    let fake = Fake::default();

    let summary = run_sync(&fake, &root).expect("the sync succeeds");

    assert_eq!(summary.uploaded, 2, "the ignore file and the public note");
    assert!(
        !fake.files().contains_key("private/secret.md"),
        "{:?}",
        fake.files().keys().collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_state_file_for_a_corrupt_entry_is_reported_not_ignored() {
    let root = temp_vault("corrupt");
    write(&root, "Notes/Today.md", "hello\n");
    std::fs::create_dir_all(root.join(".app/local")).expect("the local folder");
    std::fs::write(
        root.join(core_sync::SYNC_STATE_PATH),
        "{\"version\":1,\"files\":{\"../outside.md\":\"abc\"}}",
    )
    .expect("the state file");
    let fake = Fake::default();

    let failure = run_sync(&fake, &root).expect_err("the state is corrupt");

    assert!(
        matches!(&failure, SyncFailure::Plan(message) if message.contains("sync-state.json")),
        "{failure:?}"
    );
    assert!(fake.files().is_empty(), "nothing was uploaded");
    std::fs::remove_dir_all(&root).ok();
}

#[cfg(unix)]
#[test]
fn a_symlinked_note_makes_the_snapshot_incomplete_instead_of_deleted() {
    let root = temp_vault("symlink");
    write(&root, "Notes/Real.md", "real\n");
    std::os::unix::fs::symlink(root.join("Notes/Real.md"), root.join("Notes/Link.md"))
        .expect("a symlink");

    let listing = collect_local(&root, &SyncIgnore::empty()).expect("the walk succeeds");

    assert!(!listing.complete, "a symlink is not part of the snapshot");
    assert_eq!(listing.files.len(), 1, "only the real note is listed");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn pending_counts_what_the_next_sync_moves() {
    let note = VaultPath::new("Notes/Today.md").expect("a vault path");
    let gone = VaultPath::new("Notes/Gone.md").expect("a vault path");
    let target = SyncTarget::new("o/vault", "main");
    let mut state = SyncState::new();
    state.set_target(target.clone());
    state.set_blob(&note, blob_sha(b"first\n"));
    state.set_blob(&gone, blob_sha(b"gone\n"));

    let mut local = BTreeMap::new();
    local.insert(note, blob_sha(b"edited\n"));
    local.insert(
        VaultPath::new("Notes/New.md").expect("a vault path"),
        blob_sha(b"new\n"),
    );

    let pending = count_pending(&local, &state, &target, &SyncIgnore::empty());

    assert_eq!(pending.added, 1);
    assert_eq!(pending.modified, 1);
    assert_eq!(pending.deleted, 1);
    assert_eq!(pending.total(), 3);
}

#[test]
fn pending_is_every_file_when_the_state_belongs_to_another_target() {
    let note = VaultPath::new("Notes/Today.md").expect("a vault path");
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("other/vault", "main"));
    state.set_blob(&note, blob_sha(b"first\n"));
    let mut local = BTreeMap::new();
    local.insert(note, blob_sha(b"first\n"));

    let pending = count_pending(
        &local,
        &state,
        &SyncTarget::new("o/vault", "main"),
        &SyncIgnore::empty(),
    );

    assert_eq!(pending.added, 1);
    assert_eq!(pending.deleted, 0, "no deletion is inferred across targets");
}

#[test]
fn dates_and_timestamps_are_utc() {
    assert_eq!(date_string(0), "1970-01-01");
    assert_eq!(timestamp_string(0), "1970-01-01 00:00 UTC");
    assert_eq!(date_string(1_790_000_000), "2026-09-21");
    assert_eq!(timestamp_string(1_790_000_000), "2026-09-21 14:13 UTC");
    assert_eq!(date_string(1_724_006_400), "2024-08-18");
}

#[test]
fn relative_times_read_the_way_the_panel_shows_them() {
    use crate::sync::strings::relative_time;

    assert_eq!(relative_time(100, 100), "Just now");
    assert_eq!(relative_time(100, 130), "Just now");
    assert_eq!(relative_time(100, 160), "1 minute ago");
    assert_eq!(relative_time(100, 700), "10 minutes ago");
    assert_eq!(relative_time(100, 100 + 7_200), "2 hours ago");
    assert_eq!(relative_time(100, 100 + 3 * 86_400), "3 days ago");
    assert_eq!(relative_time(100, 100 + 90 * 86_400), "1970-01-01");
}

/// A scripted GitHub: the Git Data routes the client calls, over an in-memory branch.
#[derive(Clone, Default)]
pub(crate) struct Fake {
    inner: Arc<Mutex<Remote>>,
}

#[derive(Default)]
struct Remote {
    files: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
    head: Option<String>,
    sequence: u64,
    commits: u64,
    pending: Vec<(String, Option<Vec<u8>>)>,
    pending_commit: Option<String>,
    ref_reads: usize,
    /// Every ref read after this count answers a branch that moved.
    move_after: Option<usize>,
    truncate: bool,
    public: bool,
    scopes: Option<String>,
    read_only: bool,
    /// Commits returned by `GET /commits?path=...`, keyed by the note path.
    history: BTreeMap<String, Vec<Value>>,
    /// Raw file bytes returned by `GET /contents/{path}?ref=...`, keyed by `path@ref`.
    versions: BTreeMap<String, Vec<u8>>,
    /// Created branch heads, by branch name.
    branches: BTreeMap<String, String>,
    /// A file to create on the given ref read: it appears after the plan, before the writes.
    create_on_read: Option<(usize, PathBuf)>,
    calls: Vec<String>,
}

impl Fake {
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        self.inner.lock().unwrap().files.clone()
    }

    pub(crate) fn head(&self) -> String {
        self.inner.lock().unwrap().head.clone().unwrap_or_default()
    }

    fn commit_count(&self) -> u64 {
        self.inner.lock().unwrap().commits
    }

    /// Another device edits a path, moving the branch.
    pub(crate) fn set_remote(&self, path: &str, content: &str) {
        let mut remote = self.inner.lock().unwrap();
        remote
            .files
            .insert(path.to_owned(), content.as_bytes().to_vec());
        remote.sequence += 1;
        remote.head = Some(format!("other{}", remote.sequence));
    }

    /// Another device deletes a path, moving the branch.
    fn remove_remote(&self, path: &str) {
        let mut remote = self.inner.lock().unwrap();
        remote.files.remove(path);
        remote.sequence += 1;
        remote.head = Some(format!("other{}", remote.sequence));
    }

    /// Answers ref reads after the next one with a branch that moved: the plan sees the head it
    /// read, and the guard before the batch sees a different one.
    fn move_on_next_read(&self) {
        let mut remote = self.inner.lock().unwrap();
        remote.move_after = Some(remote.ref_reads + 1);
    }

    /// Creates `path` during the guard's ref read of the next run, after the local scan.
    fn create_on_guard(&self, path: PathBuf) {
        let mut remote = self.inner.lock().unwrap();
        remote.create_on_read = Some((remote.ref_reads + 2, path));
    }

    pub(crate) fn make_public(&self) {
        self.inner.lock().unwrap().public = true;
    }

    /// Scripts the commits the history route returns for `path`.
    pub(crate) fn script_history(&self, path: &str, commits: Vec<Value>) {
        self.inner
            .lock()
            .unwrap()
            .history
            .insert(path.to_owned(), commits);
    }

    /// Scripts the bytes the Contents route returns for `path` at `reference`.
    pub(crate) fn script_version(&self, path: &str, reference: &str, content: &str) {
        self.inner
            .lock()
            .unwrap()
            .versions
            .insert(format!("{path}@{reference}"), content.as_bytes().to_vec());
    }

    /// Sets the `X-OAuth-Scopes` header the repository answer carries.
    pub(crate) fn set_scopes(&self, scopes: &str) {
        self.inner.lock().unwrap().scopes = Some(scopes.to_owned());
    }

    /// Makes the token read-only on the repository.
    pub(crate) fn set_read_only(&self) {
        self.inner.lock().unwrap().read_only = true;
    }

    /// The commit a created branch points at, when it exists.
    pub(crate) fn created_branch(&self, branch: &str) -> Option<String> {
        self.inner.lock().unwrap().branches.get(branch).cloned()
    }

    fn truncate(&self) {
        self.inner.lock().unwrap().truncate = true;
    }

    fn answer(&self, request: &HttpRequest) -> HttpResponse {
        let mut remote = self.inner.lock().unwrap();
        remote
            .calls
            .push(format!("{} {}", request.method, request.url));
        if request.method == Method::Get && request.url == "https://api.github.com/user" {
            return reply(200, json!({"login": "octocat", "id": 1}));
        }
        let Some(path) = request
            .url
            .strip_prefix("https://api.github.com/repos/o/vault")
        else {
            return reply(404, json!({"message": "not found"}));
        };
        match (request.method, path) {
            (Method::Get, "") => {
                let mut headers = Vec::new();
                if let Some(scopes) = &remote.scopes {
                    headers.push(("X-OAuth-Scopes".to_owned(), scopes.clone()));
                }
                reply_with(
                    200,
                    json!({
                        "name": "vault",
                        "full_name": "o/vault",
                        "private": !remote.public,
                        "default_branch": "main",
                        "permissions": {
                            "admin": false,
                            "push": !remote.read_only,
                            "pull": true
                        },
                    }),
                    headers,
                )
            }
            (Method::Get, path) if path.starts_with("/git/ref/heads/") => {
                let branch = decode_component(path.trim_start_matches("/git/ref/heads/"));
                if branch != "main" {
                    return match remote.branches.get(&branch) {
                        Some(sha) => reply(
                            200,
                            json!({
                                "ref": format!("refs/heads/{branch}"),
                                "object": {"sha": sha, "type": "commit"}
                            }),
                        ),
                        None => reply(404, json!({"message": "Not Found"})),
                    };
                }
                remote.ref_reads += 1;
                if let Some((at, path)) = remote.create_on_read.clone()
                    && at == remote.ref_reads
                {
                    std::fs::write(path, "occupied\n").expect("the intervening file");
                }
                if remote
                    .move_after
                    .is_some_and(|limit| remote.ref_reads > limit)
                {
                    return reply(
                        200,
                        json!({"ref": "refs/heads/main", "object": {"sha": "moved", "type": "commit"}}),
                    );
                }
                match remote.head.clone() {
                    Some(sha) => reply(
                        200,
                        json!({"ref": "refs/heads/main", "object": {"sha": sha, "type": "commit"}}),
                    ),
                    None => reply(409, json!({"message": "Git Repository is empty."})),
                }
            }
            (Method::Get, path) if path.starts_with("/commits?") => {
                let query = path.trim_start_matches("/commits?");
                let note = query_value(query, "path");
                let commits = note
                    .and_then(|note| remote.history.get(&note).cloned())
                    .unwrap_or_default();
                reply(200, Value::Array(commits))
            }
            (Method::Get, path) if path.starts_with("/contents/") => {
                let rest = path.trim_start_matches("/contents/");
                let (note, reference) = rest.split_once("?ref=").unwrap_or((rest, ""));
                let note = decode_component(note);
                let reference = decode_component(reference);
                match remote.versions.get(&format!("{note}@{reference}")).cloned() {
                    Some(content) => HttpResponse {
                        status: 200,
                        headers: Vec::new(),
                        body: content,
                    },
                    None => reply(404, json!({"message": "Not Found"})),
                }
            }
            (Method::Post, "/git/refs") => {
                let body = body_of(request);
                let name = body["ref"]
                    .as_str()
                    .unwrap_or_default()
                    .trim_start_matches("refs/heads/")
                    .to_owned();
                let sha = body["sha"].as_str().unwrap_or_default().to_owned();
                let exists = (name == "main" && remote.head.is_some())
                    || remote.branches.contains_key(&name);
                if exists {
                    return reply(422, json!({"message": "Reference already exists"}));
                }
                if remote.head.is_none() {
                    return reply(409, json!({"message": "Git Repository is empty."}));
                }
                remote.branches.insert(name.clone(), sha.clone());
                reply(
                    201,
                    json!({
                        "ref": format!("refs/heads/{name}"),
                        "object": {"sha": sha, "type": "commit"}
                    }),
                )
            }
            (Method::Get, path) if path.starts_with("/git/commits/") => {
                let sha = path.trim_start_matches("/git/commits/");
                reply(
                    200,
                    json!({
                        "sha": sha,
                        "message": "sync",
                        "tree": {"sha": format!("tree-{sha}")},
                        "parents": [],
                    }),
                )
            }
            (Method::Get, path) if path.starts_with("/git/trees/") => {
                let entries: Vec<Value> = remote
                    .files
                    .iter()
                    .map(|(path, content)| {
                        json!({
                            "path": path,
                            "mode": "100644",
                            "type": "blob",
                            "sha": blob_sha(content),
                            "size": content.len(),
                        })
                    })
                    .collect();
                reply(
                    200,
                    json!({"sha": "tree", "tree": entries, "truncated": remote.truncate}),
                )
            }
            (Method::Get, path) if path.starts_with("/git/blobs/") => {
                let sha = path.trim_start_matches("/git/blobs/");
                let known = remote.blobs.get(sha).cloned().or_else(|| {
                    remote
                        .files
                        .values()
                        .find(|content| blob_sha(content) == sha)
                        .cloned()
                });
                match known {
                    Some(content) => reply(
                        200,
                        json!({
                            "sha": sha,
                            "content": STANDARD.encode(content),
                            "encoding": "base64",
                        }),
                    ),
                    None => reply(404, json!({"message": "Not Found"})),
                }
            }
            (Method::Post, "/git/blobs") => {
                let body = body_of(request);
                let content = STANDARD
                    .decode(body["content"].as_str().unwrap_or_default())
                    .unwrap_or_default();
                let sha = blob_sha(&content);
                remote.blobs.insert(sha.clone(), content);
                reply(201, json!({"sha": sha}))
            }
            (Method::Post, "/git/trees") => {
                let body = body_of(request);
                let mut pending = Vec::new();
                for entry in body["tree"].as_array().cloned().unwrap_or_default() {
                    let path = entry["path"].as_str().unwrap_or_default().to_owned();
                    let content = entry["sha"]
                        .as_str()
                        .and_then(|sha| remote.blobs.get(sha).cloned());
                    pending.push((path, content));
                }
                remote.pending = pending;
                reply(201, json!({"sha": "tree-next"}))
            }
            (Method::Post, "/git/commits") => {
                let body = body_of(request);
                assert_eq!(
                    body["parents"].as_array().map(Vec::len),
                    Some(1),
                    "a batch builds on exactly one commit"
                );
                remote.sequence += 1;
                remote.commits += 1;
                let sha = format!("c{}", remote.sequence);
                remote.pending_commit = Some(sha.clone());
                reply(201, json!({"sha": sha}))
            }
            (Method::Patch, path) if path.starts_with("/git/refs/heads/") => {
                for (path, content) in std::mem::take(&mut remote.pending) {
                    match content {
                        Some(content) => remote.files.insert(path, content),
                        None => remote.files.remove(&path),
                    };
                }
                let Some(commit) = remote.pending_commit.take() else {
                    return reply(422, json!({"message": "no commit"}));
                };
                remote.head = Some(commit.clone());
                reply(
                    200,
                    json!({"ref": "refs/heads/main", "object": {"sha": commit, "type": "commit"}}),
                )
            }
            (Method::Put, "/contents/.app/local/.keep") => {
                remote
                    .files
                    .insert(".app/local/.keep".to_owned(), Vec::new());
                remote.sequence += 1;
                remote.commits += 1;
                let sha = format!("c{}", remote.sequence);
                remote.head = Some(sha.clone());
                reply(
                    201,
                    json!({"commit": {"sha": sha, "tree": {"sha": format!("tree-{sha}")}}}),
                )
            }
            _ => reply(404, json!({"message": "not found"})),
        }
    }
}

impl HttpClient for Fake {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        Ok(self.answer(&request))
    }
}

fn body_of(request: &HttpRequest) -> Value {
    serde_json::from_slice(request.body.as_deref().unwrap_or_default()).unwrap_or(Value::Null)
}

fn reply(status: u16, body: Value) -> HttpResponse {
    reply_with(status, body, Vec::new())
}

fn reply_with(status: u16, body: Value, headers: Vec<(String, String)>) -> HttpResponse {
    HttpResponse {
        status,
        headers,
        body: serde_json::to_vec(&body).expect("a JSON reply"),
    }
}

/// The value of one query parameter, decoded enough for a test note path.
fn query_value(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{key}=")).map(decode_component))
}

/// Decodes the escapes `core-github` uses for the characters a note path may hold.
fn decode_component(value: &str) -> String {
    value
        .replace("%2F", "/")
        .replace("%20", " ")
        .replace("%23", "#")
}

fn oauth_selection(
    account_id: u64,
    slug: &str,
    branch: &str,
) -> (super::super::oauth::LinkSelection, StoredOAuthSecret) {
    let account = core_github::User {
        id: account_id,
        login: format!("account-{account_id}"),
        name: None,
    };
    let repo = serde_json::from_value(
        json!({"name": "vault", "full_name": slug, "private": true, "default_branch": branch}),
    )
    .unwrap();
    let secret = StoredOAuthSecret {
        access_token: "synthetic-access".into(),
        refresh_token: Some("synthetic-refresh".into()),
        expires_at: None,
        refresh_expires_at: None,
        account_id: Some(account_id),
        login: Some(account.login.clone()),
        scopes: vec!["repo".into()],
    };
    (
        super::super::oauth::LinkSelection {
            credential_ref: super::super::keyring::credential_ref_for_account(account_id),
            repo,
            branch: branch.into(),
            account,
            allow_target_change: false,
            remote_first: false,
        },
        secret,
    )
}

#[test]
fn oauth_reauthorization_preserves_the_baseline_for_the_same_target() {
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path();
    let (selection, mut secret) = oauth_selection(42, "o/vault", "journal");
    let gate = super::super::CredentialGate::default();
    let mut link = gate.link_oauth(root, &secret, &selection).unwrap();
    link.last_synced_at = Some(NOW);
    write_credential(root, &link).unwrap();
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("o/vault", "journal"));
    state.set_blob(&VaultPath::new("Note.md").unwrap(), blob_sha(b"synced"));
    write_state(&LocalFs::open(root).unwrap(), &state).unwrap();
    let baseline = read(root, core_sync::SYNC_STATE_PATH).unwrap();
    write(root, "Note.md", "pending local edit");
    secret.access_token = "rotated-access".into();
    let (different_case, _) = oauth_selection(42, "O/Vault", "journal");
    let renewed = gate.link_oauth(root, &secret, &different_case).unwrap();
    assert_eq!(renewed, link);
    assert_eq!(
        read(root, core_sync::SYNC_STATE_PATH).as_deref(),
        Some(baseline.as_str())
    );
    assert_eq!(read(root, "Note.md").as_deref(), Some("pending local edit"));
}

#[test]
fn oauth_link_checks_pending_edits_before_a_repo_branch_or_account_switch() {
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path();
    let (old, secret) = oauth_selection(42, "o/vault", "main");
    let gate = super::super::CredentialGate::default();
    let link = gate.link_oauth(root, &secret, &old).unwrap();
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("o/vault", "main"));
    // A pending deletion must also block a switch, even if the folder has no files.
    state.set_blob(&VaultPath::new("Deleted.md").unwrap(), blob_sha(b"synced"));
    write_state(&LocalFs::open(root).unwrap(), &state).unwrap();
    for (id, slug, branch) in [
        (43, "o/vault", "main"),
        (42, "o/other", "main"),
        (42, "o/vault", "next"),
    ] {
        let (selection, secret) = oauth_selection(id, slug, branch);
        assert_eq!(
            gate.link_oauth(root, &secret, &selection),
            Err(OAuthFailure::TargetSwitchBlocked)
        );
        assert_eq!(read_credential(root).unwrap(), link);
    }
    let (mut selection, secret) = oauth_selection(42, "o/other", "next");
    selection.allow_target_change = true;
    let changed = gate.link_oauth(root, &secret, &selection).unwrap();
    assert_eq!(changed.repository, "o/other");
    assert_eq!(changed.branch, "next");
    assert_eq!(
        read_state(&LocalFs::open(root).unwrap()).unwrap().target(),
        state.target()
    );
}

#[test]
fn remote_first_oauth_link_refuses_nonempty_vaults() {
    let vault = tempfile::tempdir().unwrap();
    let root = vault.path();
    write(root, "Local.md", "not for upload");
    let (mut selection, secret) = oauth_selection(42, "o/vault", "main");
    selection.remote_first = true;
    assert!(matches!(
        oauth_link(root, &secret, &selection),
        Err(OAuthFailure::Local(_))
    ));
    assert!(!root.join(GITHUB_CREDENTIAL_PATH).exists());
}

struct OAuthRepoApi;

impl HttpClient for OAuthRepoApi {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let private = json!({"name": "vault", "full_name": "o/vault", "private": true, "default_branch": "journal"});
        match request.method {
            Method::Get if request.url.ends_with("?page=2") => Ok(reply_with(
                403,
                json!({"message": "organization OAuth App access restrictions"}),
                vec![("X-GitHub-SSO".into(), "required".into())],
            )),
            Method::Get => {
                assert!(
                    request
                        .url
                        .starts_with("https://api.github.com/user/repos?")
                );
                Ok(reply_with(
                    200,
                    json!([
                        private,
                        {"name": "archived", "full_name": "o/archived", "private": true, "archived": true, "default_branch": "main"},
                        {"name": "public", "full_name": "o/public", "private": false, "default_branch": "main"}
                    ]),
                    vec![(
                        "Link".into(),
                        "<https://api.github.com/user/repos?page=2>; rel=\"next\"".into(),
                    )],
                ))
            }
            Method::Post => {
                assert_eq!(request.url, "https://api.github.com/user/repos");
                assert_eq!(
                    body_of(&request),
                    json!({"name": "vault", "description": "Notes", "private": true, "auto_init": false})
                );
                Ok(reply(201, private))
            }
            _ => panic!("unexpected request: {request:?}"),
        }
    }
}

#[test]
fn oauth_repository_picker_loads_private_repos_and_creates_only_on_request() {
    let repos = block_on(super::super::connect::list_private_repos(OAuthRepoApi)).unwrap();
    assert_eq!(repos.repos.len(), 1);
    assert_eq!(repos.repos[0].full_name, "o/vault");
    assert_eq!(repos.skipped_public, 1);
    assert_eq!(repos.skipped_archived, 1);
    assert!(repos.org_restricted);
    let created = block_on(super::super::connect::create_private_repo(
        OAuthRepoApi,
        &core_github::CreateRepoRequest {
            name: "vault".into(),
            description: Some("Notes".into()),
        },
    ))
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let (mut selection, secret) = oauth_selection(42, "o/vault", &created.default_branch);
    selection.repo = created;
    let link = super::super::CredentialGate::default()
        .link_oauth(root.path(), &secret, &selection)
        .unwrap();
    assert_eq!(link.branch, "journal");
}
