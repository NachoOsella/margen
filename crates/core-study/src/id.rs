//! Stable block ids for card lines.

use std::collections::HashSet;

/// Shortest and longest generated id, in hex digits after the `c-` prefix.
const MIN_LENGTH: usize = 4;
const MAX_LENGTH: usize = 6;

/// The card id at the end of `line`, as its byte offset and the id without `^`.
///
/// Only Margen's `^c-xxxx` form counts. A narrower rule than Obsidian's free-form block ids keeps
/// prose such as `mc^2` from looking like a card, even when it ends a line.
pub(crate) fn trailing_id(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_end();
    let at = trimmed.rfind('^')?;
    let reference = &trimmed[at + 1..];
    let hex = reference.strip_prefix("c-")?;
    if !(MIN_LENGTH..=MAX_LENGTH).contains(&hex.len())
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    // A block id is a separate word, so `x^c-1234` stays prose.
    if at > 0
        && !trimmed[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        return None;
    }
    Some((at, reference))
}

/// A fresh id that `taken` does not hold.
///
/// The id comes from `seed`, which is the note path and the card text, so the same source always
/// produces the same ids and re-inserting after an edit keeps them. A collision lengthens the
/// digest to six digits and then salts it, which keeps ids unique across a vault without needing a
/// random source the wasm build does not have.
pub(crate) fn generate(seed: &str, taken: &HashSet<String>) -> String {
    let mut salt = 0u32;
    loop {
        let digest = format!("{:08x}", fnv1a(seed.as_bytes(), salt));
        for length in [MIN_LENGTH, MAX_LENGTH] {
            let candidate = format!("c-{}", &digest[..length]);
            if !taken.contains(&candidate) {
                return candidate;
            }
        }
        salt = salt.wrapping_add(1);
    }
}

/// FNV-1a over the seed and the salt. Stable across platforms and Rust versions, unlike the
/// standard library's hasher.
fn fnv1a(seed: &[u8], salt: u32) -> u32 {
    const OFFSET: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;

    let mut hash = OFFSET;
    for byte in seed.iter().copied().chain(salt.to_be_bytes()) {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| (*id).to_string()).collect()
    }

    #[test]
    fn reads_the_id_at_the_end_of_a_line() {
        assert_eq!(trailing_id("A card ^c-3f9a"), Some((7, "c-3f9a")));
        assert_eq!(trailing_id("A card ^c-3f9a  "), Some((7, "c-3f9a")));
        assert_eq!(trailing_id("^c-abcdef"), Some((0, "c-abcdef")));
        assert_eq!(trailing_id("A card ^c-3F9A"), Some((7, "c-3F9A")));
    }

    #[test]
    fn ignores_prose_and_other_block_ids() {
        assert_eq!(trailing_id("Energy is mc^2"), None);
        assert_eq!(trailing_id("A card ^3f9a"), None);
        assert_eq!(trailing_id("A card ^c-3f9"), None);
        assert_eq!(trailing_id("A card ^c-3f9a7b1"), None);
        assert_eq!(trailing_id("A card ^c-3f9g"), None);
        assert_eq!(trailing_id("A card ^C-3f9a"), None);
        assert_eq!(trailing_id("x^c-3f9a"), None);
    }

    #[test]
    fn generates_four_hex_digits_and_lengthens_on_a_collision() {
        let id = generate("Notes/A.md\nfront", &HashSet::new());
        assert_eq!(id.len(), 6);
        assert!(id.starts_with("c-"));

        let longer = generate("Notes/A.md\nfront", &taken(&[&id]));
        assert_eq!(longer.len(), 8);
        assert_ne!(longer, id);

        let salted = generate("Notes/A.md\nfront", &taken(&[&longer, &id]));
        assert_ne!(salted, id);
        assert_ne!(salted, longer);
        assert!(salted.len() <= 8);
    }

    #[test]
    fn the_same_seed_produces_the_same_id() {
        assert_eq!(
            generate("Notes/A.md\nfront", &HashSet::new()),
            generate("Notes/A.md\nfront", &HashSet::new())
        );
        assert_ne!(
            generate("Notes/A.md\nfront", &HashSet::new()),
            generate("Notes/B.md\nfront", &HashSet::new())
        );
    }
}
