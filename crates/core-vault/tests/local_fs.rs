#![cfg(not(target_arch = "wasm32"))]

use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::task::{Context, Poll, Waker};

use core_vault::{LocalFs, ReplaceOutcome, Storage, VaultError, VaultPath};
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

fn trash_buckets(root: &Path) -> Vec<PathBuf> {
    let mut buckets: Vec<PathBuf> = fs::read_dir(root.join(".trash"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    buckets.sort();
    buckets
}

fn temporary_files(directory: &Path) -> usize {
    fs::read_dir(directory)
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        })
        .count()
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
fn write_atomic_does_not_truncate_or_remove_existing_temporary_files() {
    let (directory, storage) = open_vault();
    let notes = directory.path().join("Notes");
    fs::create_dir_all(&notes).unwrap();
    let pid = std::process::id();
    for counter in 0..128 {
        fs::write(notes.join(format!(".margen-{pid}-{counter}.tmp")), "keep").unwrap();
    }

    // The destination is a folder, so the rename fails after the temporary file is written.
    fs::create_dir_all(notes.join("blocked.md")).unwrap();
    assert!(block_on(storage.write_atomic(&path("Notes/blocked.md"), b"new")).is_err());

    for counter in 0..128 {
        let sentinel = notes.join(format!(".margen-{pid}-{counter}.tmp"));
        assert_eq!(fs::read_to_string(sentinel).unwrap(), "keep");
    }
    assert_eq!(temporary_files(&notes), 128);
}

#[test]
fn create_new_writes_complete_contents_and_refuses_to_replace() {
    let (directory, storage) = open_vault();
    let note = path("Notes/first.md");

    block_on(storage.create_new(&note, b"# one")).unwrap();
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "# one");
    assert_eq!(temporary_files(&directory.path().join("Notes")), 0);

    assert!(matches!(
        block_on(storage.create_new(&note, b"# two")),
        Err(VaultError::AlreadyExists { .. })
    ));
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "# one");

    // A folder occupies the name too.
    fs::create_dir_all(directory.path().join("Folder.md")).unwrap();
    assert!(matches!(
        block_on(storage.create_new(&path("Folder.md"), b"data")),
        Err(VaultError::AlreadyExists { .. })
    ));
}

#[test]
fn create_new_creates_missing_parent_folders() {
    let (directory, storage) = open_vault();

    block_on(storage.create_new(&path("Deep/New/note.md"), b"x")).unwrap();

    assert_eq!(
        fs::read_to_string(directory.path().join("Deep/New/note.md")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn create_new_creates_an_owner_only_file_and_refuses_a_dangling_symlink() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let (directory, storage) = open_vault();
    block_on(storage.create_new(&path("note.md"), b"x")).unwrap();
    let mode = fs::metadata(directory.path().join("note.md"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    symlink("gone", directory.path().join("linked.md")).unwrap();
    assert!(matches!(
        block_on(storage.create_new(&path("linked.md"), b"x")),
        Err(VaultError::Symlink { .. })
    ));
    assert!(!directory.path().join("gone").exists());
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

#[cfg(unix)]
#[test]
fn rename_refuses_a_dangling_symlink_destination() {
    use std::os::unix::fs::symlink;

    let (directory, storage) = open_vault();
    let note = path("a.md");
    block_on(storage.write_atomic(&note, b"a")).unwrap();
    symlink("missing.md", directory.path().join("b.md")).unwrap();

    assert!(matches!(
        block_on(storage.rename(&note, &path("b.md"))),
        Err(VaultError::Symlink { .. })
    ));
    assert!(
        fs::symlink_metadata(directory.path().join("b.md"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "a");
}

#[cfg(unix)]
#[test]
fn explicit_operations_refuse_symlinked_components() {
    use std::os::unix::fs::symlink;

    let (directory, storage) = open_vault();
    let outside = TempDir::new().unwrap();
    fs::write(outside.path().join("secret.md"), "secret").unwrap();
    fs::create_dir_all(directory.path().join("Notes")).unwrap();
    symlink(outside.path(), directory.path().join("Notes/link")).unwrap();
    symlink(
        outside.path().join("secret.md"),
        directory.path().join("Notes/secret.md"),
    )
    .unwrap();

    let through_folder = path("Notes/link/secret.md");
    assert!(matches!(
        block_on(storage.read(&through_folder)),
        Err(VaultError::Symlink { .. })
    ));
    assert!(matches!(
        block_on(storage.write_atomic(&through_folder, b"changed")),
        Err(VaultError::Symlink { .. })
    ));
    assert!(matches!(
        block_on(storage.create_dir(&through_folder)),
        Err(VaultError::Symlink { .. })
    ));
    assert!(matches!(
        block_on(storage.rename(&through_folder, &path("Notes/out.md"))),
        Err(VaultError::Symlink { .. })
    ));
    assert!(matches!(
        block_on(storage.delete(&through_folder)),
        Err(VaultError::Symlink { .. })
    ));
    assert!(matches!(
        block_on(storage.read(&path("Notes/secret.md"))),
        Err(VaultError::Symlink { .. })
    ));

    let entries = block_on(storage.list()).unwrap();
    let listed: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(listed, ["Notes"]);
    assert_eq!(
        fs::read_to_string(outside.path().join("secret.md")).unwrap(),
        "secret"
    );
}

#[test]
fn delete_moves_a_note_into_its_own_trash_bucket() {
    let (directory, storage) = open_vault();
    let note = path("Notes/old.md");

    block_on(storage.write_atomic(&note, b"first")).unwrap();
    block_on(storage.delete(&note)).unwrap();
    assert!(matches!(
        block_on(storage.read(&note)),
        Err(VaultError::NotFound { .. })
    ));
    let first = trash_buckets(directory.path());
    assert_eq!(first.len(), 1);
    assert_eq!(
        fs::read_to_string(first[0].join("Notes/old.md")).unwrap(),
        "first"
    );

    // The same path deleted again keeps both versions instead of colliding.
    block_on(storage.write_atomic(&note, b"second")).unwrap();
    block_on(storage.delete(&note)).unwrap();
    let buckets = trash_buckets(directory.path());
    assert_eq!(buckets.len(), 2);
    let contents: Vec<String> = buckets
        .iter()
        .map(|bucket| fs::read_to_string(bucket.join("Notes/old.md")).unwrap())
        .collect();
    assert!(contents.contains(&"first".to_owned()));
    assert!(contents.contains(&"second".to_owned()));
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
    let buckets = trash_buckets(directory.path());
    assert_eq!(buckets.len(), 1);
    assert_eq!(
        fs::read_to_string(buckets[0].join("Notes/Old/a.md")).unwrap(),
        "a"
    );
    assert!(directory.path().join("Notes").is_dir());
}

#[test]
fn trash_handles_a_previous_entry_with_the_same_name() {
    let (directory, storage) = open_vault();

    // Trash a top-level file named Notes: the bucket holds a file at its root.
    block_on(storage.write_atomic(&path("Notes"), b"a file")).unwrap();
    block_on(storage.delete(&path("Notes"))).unwrap();

    // A real Notes folder can still be trashed even though the bucket already has a file there.
    block_on(storage.write_atomic(&path("Notes/a.md"), b"a folder")).unwrap();
    block_on(storage.delete(&path("Notes"))).unwrap();

    let buckets = trash_buckets(directory.path());
    assert_eq!(buckets.len(), 2);
    assert!(buckets.iter().any(|bucket| bucket.join("Notes").is_file()));
    assert!(
        buckets
            .iter()
            .any(|bucket| bucket.join("Notes/a.md").is_file())
    );
}

#[cfg(unix)]
#[test]
fn delete_refuses_a_symlinked_trash_folder() {
    use std::os::unix::fs::symlink;

    let (directory, storage) = open_vault();
    let outside = TempDir::new().unwrap();
    symlink(outside.path(), directory.path().join(".trash")).unwrap();
    block_on(storage.write_atomic(&path("a.md"), b"a")).unwrap();

    assert!(matches!(
        block_on(storage.delete(&path("a.md"))),
        Err(VaultError::Symlink { .. })
    ));
    assert!(directory.path().join("a.md").is_file());
    assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
}

#[cfg(unix)]
#[test]
fn write_atomic_preserves_existing_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let (directory, storage) = open_vault();
    let note = path("Notes/private.md");
    block_on(storage.write_atomic(&note, b"old")).unwrap();
    let file = directory.path().join("Notes/private.md");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();

    block_on(storage.write_atomic(&note, b"new")).unwrap();

    assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
}

#[cfg(unix)]
#[test]
fn write_atomic_creates_owner_only_files() {
    use std::os::unix::fs::PermissionsExt;

    let (directory, storage) = open_vault();
    block_on(storage.write_atomic(&path("new.md"), b"text")).unwrap();

    let mode = fs::metadata(directory.path().join("new.md"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode & 0o077, 0, "group and other bits should be clear");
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

#[test]
fn open_stores_an_absolute_canonical_root() {
    let directory = TempDir::new().unwrap();
    let storage = LocalFs::open(directory.path()).unwrap();

    assert!(storage.root().is_absolute());
    assert_eq!(storage.root(), directory.path().canonicalize().unwrap());
}

#[cfg(unix)]
#[test]
fn open_resolves_a_symlinked_root() {
    use std::os::unix::fs::symlink;

    let vault = TempDir::new().unwrap();
    let parent = TempDir::new().unwrap();
    let link = parent.path().join("vault");
    symlink(vault.path(), &link).unwrap();

    let storage = LocalFs::open(&link).unwrap();
    assert_eq!(storage.root(), vault.path().canonicalize().unwrap());
}

#[test]
fn replace_if_writes_only_when_the_contents_still_match() {
    let (directory, storage) = open_vault();
    let note = path("Notes/note.md");
    block_on(storage.write_atomic(&note, b"old")).unwrap();

    let outcome = block_on(storage.replace_if(&note, b"wrong", b"new")).unwrap();
    assert_eq!(outcome, ReplaceOutcome::Changed);
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "old");
    assert_eq!(temporary_files(&directory.path().join("Notes")), 0);

    let outcome = block_on(storage.replace_if(&note, b"old", b"new")).unwrap();
    assert_eq!(outcome, ReplaceOutcome::Replaced);
    assert_eq!(block_on(storage.read_to_string(&note)).unwrap(), "new");
    assert_eq!(temporary_files(&directory.path().join("Notes")), 0);

    let missing = path("Notes/missing.md");
    assert_eq!(
        block_on(storage.replace_if(&missing, b"old", b"new")).unwrap(),
        ReplaceOutcome::Changed
    );
    assert!(!directory.path().join("Notes/missing.md").exists());
}

#[cfg(unix)]
#[test]
fn replace_if_keeps_the_existing_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let (directory, storage) = open_vault();
    let note = path("note.md");
    block_on(storage.write_atomic(&note, b"old")).unwrap();
    fs::set_permissions(
        directory.path().join("note.md"),
        fs::Permissions::from_mode(0o640),
    )
    .unwrap();

    assert_eq!(
        block_on(storage.replace_if(&note, b"old", b"new")).unwrap(),
        ReplaceOutcome::Replaced
    );
    let mode = fs::metadata(directory.path().join("note.md"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o640);
}
