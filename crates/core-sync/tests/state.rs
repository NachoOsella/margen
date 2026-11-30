use core_sync::{SYNC_STATE_PATH, SyncError, SyncState, blob_sha};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

#[test]
fn hashes_git_blobs() {
    // Values from `git hash-object`, which is what GitHub returns for a blob.
    assert_eq!(blob_sha(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    assert_eq!(
        blob_sha(b"hello\n"),
        "ce013625030ba8dba906f756967f9e9ca394464a"
    );
    assert_eq!(
        blob_sha(b"hello world\n"),
        "3b18e512dba79e4c8300dd08aeb37f8e728b8dad"
    );
    assert_eq!(blob_sha(b"a"), "2e65efe2a145dda7ee51d1741299f848e5bf752e");
    assert_eq!(
        blob_sha(&[0x00, 0x01, 0x02, 0xff]),
        "f971a5e28b6c4cb237ca3c7349e33bb600dbc907"
    );
    assert_eq!(
        blob_sha("nota\n".as_bytes()),
        "3d734bb290aae075784fc367a110de8a35f3a61d"
    );
}

#[test]
fn state_keeps_sorted_blobs() {
    let mut state = SyncState::new();
    assert!(state.is_empty());
    assert_eq!(state.blob(&path("Notes/B.md")), None);

    state.set_blob(&path("Notes/B.md"), "bbb");
    state.set_blob(&path("Notes/A.md"), "aaa");
    assert_eq!(state.len(), 2);
    assert_eq!(state.blob(&path("Notes/A.md")), Some("aaa"));

    let paths: Vec<&str> = state.paths().map(VaultPath::as_str).collect();
    assert_eq!(paths, ["Notes/A.md", "Notes/B.md"]);

    assert_eq!(state.remove(&path("Notes/A.md")), Some("aaa".to_owned()));
    assert_eq!(state.len(), 1);
    assert_eq!(state.remove(&path("Notes/A.md")), None);
}

#[test]
fn state_round_trips_through_json() {
    let mut state = SyncState::new();
    state.set_blob(&path("Notes/B.md"), "bbb");
    state.set_blob(&path("Notes/A.md"), "aaa");

    let json = state.to_json().expect("state serializes");
    assert_eq!(
        json,
        r#"{"version":1,"files":{"Notes/A.md":"aaa","Notes/B.md":"bbb"}}"#
    );
    assert_eq!(SyncState::from_json(&json).unwrap(), state);
    assert_eq!(SYNC_STATE_PATH, ".app/sync-state.json");
}

#[test]
fn state_accepts_a_missing_version_and_files() {
    assert_eq!(SyncState::from_json("{}").unwrap(), SyncState::new());
    assert_eq!(
        SyncState::from_json(r#"{"version":1}"#).unwrap(),
        SyncState::new()
    );

    let state = SyncState::from_json(r#"{"files":{"a.md":"sha"}}"#).unwrap();
    assert_eq!(state.blob(&path("a.md")), Some("sha"));

    let state = SyncState::from_json(r#"{"version":1,"files":{},"future":true}"#).unwrap();
    assert!(state.is_empty());
}

#[test]
fn state_rejects_malformed_json() {
    let error = SyncState::from_json("{not json").unwrap_err();
    assert!(matches!(error, SyncError::State(_)), "{error}");
}

#[test]
fn state_rejects_a_newer_version() {
    let error = SyncState::from_json(r#"{"version":2,"files":{}}"#).unwrap_err();
    match error {
        SyncError::StateVersion { found, supported } => {
            assert_eq!(found, 2);
            assert_eq!(supported, 1);
        }
        other => panic!("expected a version error, got {other}"),
    }
}

#[test]
fn state_rejects_a_path_outside_the_vault() {
    let error =
        SyncState::from_json(r#"{"version":1,"files":{"../escape.md":"sha"}}"#).unwrap_err();
    match error {
        SyncError::StatePath { path, .. } => assert_eq!(path, "../escape.md"),
        other => panic!("expected a path error, got {other}"),
    }
}
