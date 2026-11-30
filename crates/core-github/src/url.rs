//! Percent-encoding for the URL path segments the client builds.
//!
//! Repository names and branch names are validated, but a branch may still contain characters
//! that mean something in a URL: `#` would start a fragment, so a raw `notes#draft` would poll or
//! move the branch `notes`. Every segment the client puts in a path goes through
//! [`encode_path`], which keeps `/` as the separator and encodes everything else it must.

/// Encodes each `/`-separated segment of a path, preserving the separators.
///
/// Unreserved characters (`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`) stay as they are, which keeps
/// ordinary branch and file names readable in logs and errors.
pub(crate) fn encode_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for (index, segment) in path.split('/').enumerate() {
        if index > 0 {
            encoded.push('/');
        }
        encode_segment(segment, &mut encoded);
    }
    encoded
}

fn encode_segment(segment: &str, encoded: &mut String) {
    use std::fmt::Write as _;

    for byte in segment.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => {
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_are_unchanged() {
        assert_eq!(encode_path("main"), "main");
        assert_eq!(encode_path("feat/sync-github"), "feat/sync-github");
        assert_eq!(encode_path(".app/.keep"), ".app/.keep");
    }

    #[test]
    fn reserved_characters_are_encoded_per_segment() {
        assert_eq!(encode_path("notes#draft"), "notes%23draft");
        assert_eq!(encode_path("feat/one#two"), "feat/one%23two");
        assert_eq!(encode_path("a b"), "a%20b");
        assert_eq!(encode_path("100%/ñ"), "100%25/%C3%B1");
    }
}
