use std::collections::BTreeMap;

use sha1::{Digest, Sha1};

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
