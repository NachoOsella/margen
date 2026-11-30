//! The native watcher against real files and a real folder.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::fs;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use core_vault::Storage;
use core_workspace::watch::{WatchOptions, Watcher};
use core_workspace::{Change, Workspace};
use support::{block_on, path};
use tempfile::TempDir;

fn start(root: &Path) -> (Watcher, Receiver<Vec<Change>>) {
    Watcher::spawn(
        root,
        WatchOptions {
            debounce: Duration::from_millis(100),
        },
    )
    .expect("the watcher starts")
}

fn wait_for(receiver: &Receiver<Vec<Change>>, expected: impl Fn(&[Change]) -> bool) -> Vec<Change> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "the watcher never reported the expected change"
        );
        match receiver.recv_timeout(remaining) {
            Ok(batch) if expected(&batch) => return batch,
            Ok(_) => {}
            Err(error) => panic!("no watcher batch: {error}"),
        }
    }
}

#[test]
fn an_atomic_save_is_one_modified_event() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("Note.md"), "first\n").unwrap();

    let (_watcher, receiver) = start(root);
    let storage = core_vault::LocalFs::open(root).unwrap();
    block_on(storage.write_atomic(&path("Note.md"), b"second\n")).unwrap();

    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Modified(path("Note.md")))
    });
    assert_eq!(batch, vec![Change::Modified(path("Note.md"))]);
}

#[test]
fn reports_created_and_deleted_files() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    let (_watcher, receiver) = start(root);

    fs::write(root.join("New.md"), "x\n").unwrap();
    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Created(path("New.md")))
    });
    assert_eq!(batch, vec![Change::Created(path("New.md"))]);

    fs::remove_file(root.join("New.md")).unwrap();
    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Deleted(path("New.md")))
    });
    assert_eq!(batch, vec![Change::Deleted(path("New.md"))]);
}

#[test]
fn pairs_a_rename_and_keeps_tracking_the_new_path() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("Old.md"), "first\n").unwrap();
    let (_watcher, receiver) = start(root);

    fs::rename(root.join("Old.md"), root.join("New.md")).unwrap();
    let old = path("Old.md");
    let new = path("New.md");
    let batch = wait_for(&receiver, |batch| {
        batch.iter().any(|change| {
            matches!(
                change,
                Change::Renamed { from, to } if from == &old && to == &new
            )
        }) || (batch.contains(&Change::Deleted(old.clone()))
            && batch.contains(&Change::Created(new.clone())))
    });
    let renamed = batch.iter().any(|change| {
        matches!(
            change,
            Change::Renamed { from, to } if from == &old && to == &new
        )
    });
    if cfg!(target_os = "linux") {
        assert!(renamed, "inotify reports both ends of a rename: {batch:?}");
    }

    let storage = core_vault::LocalFs::open(root).unwrap();
    block_on(storage.write_atomic(&new, b"second\n")).unwrap();
    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Modified(new.clone()))
    });
    assert!(batch.contains(&Change::Modified(new)));
}

#[test]
fn a_watched_batch_updates_the_workspace_index() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("Note.md"), "first\n").unwrap();
    let (_watcher, receiver) = start(root);
    let storage = core_vault::LocalFs::open(root).unwrap();
    let mut workspace = block_on(Workspace::load(storage)).unwrap();

    fs::write(root.join("Note.md"), "Body #tagged\n").unwrap();
    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Modified(path("Note.md")))
    });
    block_on(workspace.apply(&batch)).unwrap();
    assert_eq!(
        workspace.index().note(&path("Note.md")).unwrap().tags,
        ["tagged"]
    );

    fs::write(root.join("New.md"), "See [[Note]].\n").unwrap();
    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Created(path("New.md")))
    });
    block_on(workspace.apply(&batch)).unwrap();
    assert_eq!(workspace.index().backlink_count(&path("Note.md")), 1);
}

#[test]
fn ignores_hidden_folders_and_temporary_files() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("Note.md"), "first\n").unwrap();
    let (_watcher, receiver) = start(root);

    fs::create_dir_all(root.join(".app")).unwrap();
    fs::write(root.join(".app/settings.toml"), "").unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/config"), "").unwrap();
    fs::write(root.join("Note.md.tmp"), "temporary").unwrap();

    let storage = core_vault::LocalFs::open(root).unwrap();
    block_on(storage.write_atomic(&path("Note.md"), b"second\n")).unwrap();

    let batch = wait_for(&receiver, |batch| {
        batch.contains(&Change::Modified(path("Note.md")))
    });
    assert_eq!(batch, vec![Change::Modified(path("Note.md"))]);
}
