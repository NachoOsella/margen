use core_sync::{BlobCache, SyncState, SyncTarget, blob_sha, stale_cache_blobs};
use core_vault::VaultPath;

fn path(name: &str) -> VaultPath {
    VaultPath::new(name).expect("valid test path")
}

fn cache(contents: &[&str]) -> BlobCache {
    contents
        .iter()
        .map(|content| (blob_sha(content.as_bytes()), content.as_bytes().to_vec()))
        .collect()
}

fn state(entries: &[(&str, &str)]) -> SyncState {
    let mut state = SyncState::new();
    state.set_target(SyncTarget::new("owner/vault", "main"));
    for (name, content) in entries {
        state.set_blob(&path(name), blob_sha(content.as_bytes()));
    }
    state
}

#[test]
fn unreferenced_cache_blobs_are_named_in_sorted_order() {
    let cache = cache(&["one\n", "two\n", "three\n"]);
    let state = state(&[("one.md", "one\n"), ("three.md", "three\n")]);

    assert_eq!(
        stale_cache_blobs(&cache, &state),
        [blob_sha(b"two\n")],
        "only the blob no path names is stale"
    );
}

#[test]
fn a_blob_shared_by_two_paths_is_kept() {
    let cache = cache(&["same\n", "other\n"]);
    let state = state(&[("a.md", "same\n"), ("b.md", "same\n")]);

    assert_eq!(stale_cache_blobs(&cache, &state), [blob_sha(b"other\n")]);
}

#[test]
fn an_empty_state_names_every_cached_blob() {
    let cache = cache(&["one\n", "two\n"]);
    let mut expected: Vec<String> = cache.keys().cloned().collect();
    expected.sort();

    assert_eq!(
        stale_cache_blobs(&cache, &SyncState::new()),
        expected,
        "a state without a target references no base"
    );
}

#[test]
fn an_empty_cache_has_nothing_to_prune() {
    let cache = BlobCache::new();
    let state = state(&[("one.md", "one\n")]);
    assert!(stale_cache_blobs(&cache, &state).is_empty());
}

#[test]
fn names_that_are_not_in_the_state_are_stale() {
    let mut cache = BlobCache::new();
    cache.insert("not-a-blob-sha".to_owned(), Vec::new());
    cache.insert(blob_sha(b"kept\n"), b"kept\n".to_vec());
    let state = state(&[("kept.md", "kept\n")]);

    assert_eq!(stale_cache_blobs(&cache, &state), ["not-a-blob-sha"]);
}

#[test]
fn the_same_state_and_cache_always_produce_the_same_order() {
    let cache = cache(&["a\n", "b\n", "c\n", "d\n"]);
    let state = state(&[("a.md", "a\n")]);
    let first = stale_cache_blobs(&cache, &state);
    let second = stale_cache_blobs(&cache, &state);

    assert_eq!(first, second);
    assert_eq!(first.len(), 3);
    let mut sorted = first.clone();
    sorted.sort();
    assert_eq!(first, sorted, "the cache map already orders by SHA");
}

#[test]
fn a_retargeted_state_drops_the_old_references() {
    let cache = cache(&["old\n", "new\n"]);
    let mut state = state(&[("note.md", "old\n")]);
    state.retarget(SyncTarget::new("owner/other", "main"));
    state.set_blob(&path("note.md"), blob_sha(b"new\n"));

    assert_eq!(stale_cache_blobs(&cache, &state), [blob_sha(b"old\n")]);
}
