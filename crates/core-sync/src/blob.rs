use std::collections::{BTreeMap, BTreeSet};

use sha1::{Digest, Sha1};

use crate::state::SyncState;

/// The git blob SHA-1 of `content`, lowercase hexadecimal.
///
/// Git hashes a blob as `"blob <byte length>\0"` followed by the bytes, so the result matches
/// `git hash-object`. GitHub returns the same value for a blob, and the sync state stores it as
/// the last synced version.
pub fn blob_sha(content: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", content.len()).as_bytes());
    hasher.update(content);

    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = hasher.finalize();
    let mut sha = String::with_capacity(40);
    for byte in digest {
        sha.push(char::from(HEX[usize::from(byte >> 4)]));
        sha.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    sha
}

/// File contents by git blob SHA.
///
/// The planner reads the merge base and the remote side from two of these caches. Keying by blob
/// rather than by path means a rename or a stale path cannot supply the wrong version. Both
/// caches may hold only the entries a plan needs.
pub type BlobCache = BTreeMap<String, Vec<u8>>;

/// Blob SHAs present in `cache` that no path in `state` refers to, in sorted order.
///
/// The caller may delete `.app/cache/<sha>` for each returned SHA. Every blob the next three-way
/// merge can ask for is named by the state, so an unreferenced entry only costs disk space. A
/// SHA that several paths share stays when any one of them still records it.
///
/// Run this with the state that is about to be written, after the plan's state updates are
/// applied: pruning with an older state can remove the base of a path that was just recorded,
/// and pruning during a plan can remove a base the plan still reads.
///
/// ```
/// use core_sync::{BlobCache, SyncState, SyncTarget, blob_sha, stale_cache_blobs};
/// use core_vault::VaultPath;
///
/// let note = VaultPath::new("Today.md").unwrap();
/// let mut state = SyncState::new();
/// state.set_target(SyncTarget::new("owner/vault", "main"));
/// state.set_blob(&note, blob_sha(b"kept\n"));
///
/// let mut cache = BlobCache::new();
/// cache.insert(blob_sha(b"kept\n"), b"kept\n".to_vec());
/// cache.insert(blob_sha(b"stale\n"), b"stale\n".to_vec());
/// assert_eq!(stale_cache_blobs(&cache, &state), [blob_sha(b"stale\n")]);
/// ```
pub fn stale_cache_blobs(cache: &BlobCache, state: &SyncState) -> Vec<String> {
    let referenced: BTreeSet<&str> = state.blobs().collect();
    cache
        .keys()
        .filter(|sha| !referenced.contains(sha.as_str()))
        .cloned()
        .collect()
}
