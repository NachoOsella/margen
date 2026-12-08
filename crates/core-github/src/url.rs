//! Percent-encoding for the URL segments and query values the client builds.
//!
//! Repository names and branch names are validated, but a branch may still contain characters
//! that mean something in a URL: `#` would start a fragment, so a raw `notes#draft` would poll or
//! move the branch `notes`. Every segment the client puts in a path goes through
//! [`encode_path`], which keeps `/` as the separator and encodes everything else it must. Query
//! values go through [`encode_query`], which encodes `/` as well so one value cannot look like
//! two.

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

/// Encodes one query value.
///
/// A query separates parameters with `&` and `=` and has no path segments, so `/` is encoded
/// here too: a branch such as `feat/sync` must arrive as one value, not two path-looking pieces
/// that a proxy or log could confuse. Everything [`encode_path`] keeps, minus `/`, stays
/// readable.
pub(crate) fn encode_query(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    encode_segment(value, &mut encoded);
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

/// The origin and original authority boundary of a strict absolute HTTP(S) URL.
/// Reject credentials and ambiguous separators before passing a URL to a transport.
pub(crate) fn http_origin(url: &str) -> Option<(&str, &str, u16, usize)> {
    if url.contains(['\\', '#']) || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        80
    } else {
        return None;
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let (host, port) = if let Some(ipv6) = authority.strip_prefix('[') {
        let (address, suffix) = ipv6.split_once(']')?;
        address.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if suffix.is_empty() {
            None
        } else {
            Some(suffix.strip_prefix(':')?)
        };
        (address, port)
    } else {
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        {
            return None;
        }
        (host, port)
    };
    let port = match port {
        Some(port) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            port.parse().ok()?
        }
        Some(_) => return None,
        None => default_port,
    };
    Some((scheme, host, port, scheme.len() + 3 + end))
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

    #[test]
    fn query_values_encode_the_separators_and_keep_them_in_one_value() {
        assert_eq!(encode_query("main"), "main");
        assert_eq!(encode_query("feat/sync#1"), "feat%2Fsync%231");
        assert_eq!(encode_query("Notes/Two words.md"), "Notes%2FTwo%20words.md");
        assert_eq!(encode_query("a&b=c"), "a%26b%3Dc");
        assert_eq!(encode_query("100%/ñ"), "100%25%2F%C3%B1");
    }
}
