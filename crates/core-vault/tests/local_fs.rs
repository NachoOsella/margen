#![cfg(not(target_arch = "wasm32"))]

use std::fs;
use std::future::Future;
use std::task::{Context, Poll, Waker};

use core_vault::{LocalFs, Storage, VaultError, VaultPath};
use tempfile::TempDir;

fn open_vault() -> (TempDir, LocalFs) {
    let directory = TempDir::new().expect("a temporary folder");
    let storage = LocalFs::open(directory.path()).expect("the temporary folder is a vault");
    (directory, storage)
}

/// Polls a future to completion. `LocalFs` never returns `Pending`, so tests need no runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn path(path: &str) -> VaultPath {
    VaultPath::new(path).expect("a valid test path")
}

#[test]
fn write_atomic_replaces_contents_without_leaving_temporary_files() {
    let (directory, storage) = open_vault();
    let note = path("Notes/hello.md");

    block_on(storage.write_atomic(&note, b"# one")).unwrap();
    assert_eq!(block_on(storage.read(&note)).unwrap(), b"# one".to_vec());
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "# one");

    block_on(storage.write_atomic(&note, b"# two")).unwrap();
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "# two");

    let saved: Vec<String> = fs::read_dir(directory.path().join("Notes"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(saved, ["hello.md"]);
}

#[test]
fn read_to_string_reports_invalid_utf8() {
    let (_directory, storage) = open_vault();
    let note = path("binary.md");
    block_on(storage.write_atomic(&note, &[0xff, 0xfe])).unwrap();

    assert!(matches!(
        block_on(storage.read_to_string(&note)),
        Err(VaultError::NotUtf8 { .. })
    ));
}

#[test]
fn rename_moves_a_note_and_refuses_to_overwrite() {
    let (_directory, storage) = open_vault();
    let from = path("Inbox/draft.md");
    let to = path("Archive/2026/draft.md");
    block_on(storage.write_atomic(&from, b"text")).unwrap();

    block_on(storage.rename(&from, &to)).unwrap();
    assert!(matches!(
        block_on(storage.read(&from)),
        Err(VaultError::NotFound { .. })
    ));
    assert_eq!(block_on(storage.read_to_string(&to)).unwrap(), "text");

    let other = path("Inbox/other.md");
    block_on(storage.write_atomic(&other, b"other")).unwrap();
    assert!(matches!(
        block_on(storage.rename(&other, &to)),
        Err(VaultError::AlreadyExists { .. })
    ));
    assert_eq!(block_on(storage.read_to_string(&other)).unwrap(), "other");
    assert_eq!(block_on(storage.read_to_string(&to)).unwrap(), "text");
}

#[test]
fn delete_moves_a_note_to_trash_and_keeps_collisions() {
    let (directory, storage) = open_vault();
    let note = path("Notes/old.md");

    block_on(storage.write_atomic(&note, b"first")).unwrap();
    block_on(storage.delete(&note)).unwrap();
    assert!(matches!(
        block_on(storage.read(&note)),
        Err(VaultError::NotFound { .. })
    ));
    assert_eq!(
        block_on(storage.read_to_string(&path(".trash/Notes/old.md"))).unwrap(),
        "first"
    );

    for (version, trashed) in [
        (b"second".as_slice(), ".trash/Notes/old (1).md"),
        (b"third".as_slice(), ".trash/Notes/old (2).md"),
    ] {
        block_on(storage.write_atomic(&note, version)).unwrap();
        block_on(storage.delete(&note)).unwrap();
        assert_eq!(
            block_on(storage.read_to_string(&path(trashed))).unwrap(),
            std::str::from_utf8(version).unwrap()
        );
    }

    assert!(directory.path().join(".trash/Notes/old.md").is_file());
}

#[test]
fn delete_moves_a_folder_with_its_contents() {
    let (directory, storage) = open_vault();
    let folder = path("Notes/Old");
    block_on(storage.write_atomic(&path("Notes/Old/a.md"), b"a")).unwrap();

    block_on(storage.delete(&folder)).unwrap();

    assert!(matches!(
        block_on(storage.read(&path("Notes/Old/a.md"))),
        Err(VaultError::NotFound { .. })
    ));
    assert_eq!(
        block_on(storage.read_to_string(&path(".trash/Notes/Old/a.md"))).unwrap(),
        "a"
    );
    assert!(directory.path().join("Notes").is_dir());
    assert!(directory.path().join(".trash/Notes/Old").is_dir());
}

#[test]
fn list_ignores_hidden_entries_and_reports_sizes() {
    let (directory, storage) = open_vault();
    for hidden in [".app", ".trash", ".git", ".obsidian"] {
        fs::create_dir_all(directory.path().join(hidden)).unwrap();
        fs::write(directory.path().join(hidden).join("state.md"), "x").unwrap();
    }
    fs::write(directory.path().join(".gitkeep"), "").unwrap();
    fs::write(directory.path().join(".hidden.md"), "x").unwrap();
    fs::create_dir_all(directory.path().join("Notes/UX")).unwrap();
    fs::write(directory.path().join("Notes/UX/a.md"), "note").unwrap();
    fs::write(directory.path().join("Notes/photo.png"), "png").unwrap();
    fs::write(directory.path().join("Welcome.md"), "# hi").unwrap();

    let entries = block_on(storage.list()).unwrap();
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Notes",
            "Notes/UX",
            "Notes/UX/a.md",
            "Notes/photo.png",
            "Welcome.md"
        ]
    );
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].size, 0);
    assert_eq!(entries[3].size, 3);
    assert!(entries[3].modified.is_some());
}

#[test]
fn create_dir_creates_missing_parents() {
    let (_directory, storage) = open_vault();
    let folder = path("Notes/UX");
    block_on(storage.create_dir(&folder)).unwrap();
    block_on(storage.create_dir(&folder)).unwrap();

    let entries = block_on(storage.list()).unwrap();
    let folders: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.is_dir)
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(folders, ["Notes", "Notes/UX"]);
}

#[test]
fn open_requires_a_folder() {
    let directory = TempDir::new().unwrap();
    let file = directory.path().join("note.md");
    fs::write(&file, "x").unwrap();

    assert!(LocalFs::open(&file).is_err());
    assert!(LocalFs::open(directory.path().join("missing")).is_err());
}
