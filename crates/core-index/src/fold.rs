//! Case folding for matching and for stable identity keys.
//!
//! Two jobs need different output. Identity keys (tags, paths, link targets) only need a canonical
//! spelling, so [`fold`] returns a lowercase copy. Search needs to report byte ranges into the
//! source it scanned, and folding can change a character's byte length (`K` U+212A becomes `k`),
//! so [`Folded`] keeps a sparse map from the folded text back to the source. Both use the same
//! per-character mapping: `str::to_lowercase` applies the Greek final sigma rule to a whole string,
//! which would fold the query differently from the character-by-character haystack.

use std::ops::Range;

use crate::text::{ceil_boundary, floor_boundary};

/// Case fold one character. The final sigma maps to the medial one, as Unicode case folding does,
/// so `ΟΣ`, `Ος` and `ος` all compare equal.
fn fold_char(character: char) -> impl Iterator<Item = char> {
    let character = if character == 'ς' { 'σ' } else { character };
    character.to_lowercase()
}

/// Case fold `text` for identity comparisons and queries.
pub(crate) fn fold(text: &str) -> String {
    text.chars().flat_map(fold_char).collect()
}

/// Lowercase text plus the map needed to report offsets in the source.
#[derive(Clone, Debug)]
pub(crate) struct Folded {
    text: String,
    /// Folded byte offset where the length delta changes, and the new delta.
    ///
    /// The delta is `source bytes - folded bytes` after the character ending at that offset.
    /// Entries exist only where the delta changes, which is rare: most characters fold in place.
    deltas: Vec<(u32, i32)>,
}

impl Folded {
    pub(crate) fn new(source: &str) -> Self {
        let mut text = String::with_capacity(source.len());
        let mut deltas = Vec::new();
        let mut source_len = 0;
        for character in source.chars() {
            for lower in fold_char(character) {
                text.push(lower);
            }
            source_len += character.len_utf8();
            let delta = source_len as i64 - text.len() as i64;
            if deltas
                .last()
                .is_none_or(|(_, previous): &(u32, i32)| *previous as i64 != delta)
            {
                deltas.push((text.len() as u32, delta as i32));
            }
        }
        Folded { text, deltas }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Map a byte range in the folded text to the source it came from.
    ///
    /// Lowercasing one character can produce several, so the ends of the range are moved to the
    /// nearest character boundary in `source`.
    pub(crate) fn source_range(&self, source: &str, range: Range<usize>) -> Range<usize> {
        let start = floor_boundary(source, self.source_offset(source.len(), range.start));
        let end = ceil_boundary(source, self.source_offset(source.len(), range.end));
        start..end.max(start)
    }

    fn source_offset(&self, source_len: usize, folded: usize) -> usize {
        let folded = folded.min(self.text.len());
        let delta = match self
            .deltas
            .partition_point(|(at, _)| *at as usize <= folded)
        {
            0 => 0,
            count => self.deltas[count - 1].1,
        };
        (folded as i64 + delta as i64).clamp(0, source_len as i64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_normalizes_kelvin_and_accented_letters() {
        assert_eq!(fold("AUDIO \u{212A}"), "audio k");
        assert_eq!(fold("Árbol"), "árbol");
        assert_eq!(fold("\u{212A}"), "k");
    }

    #[test]
    fn folds_all_sigma_variants_the_same_way() {
        assert_eq!(fold("ΟΣ"), "οσ");
        assert_eq!(fold("Ος"), "οσ");
        assert_eq!(fold("ος"), "οσ");
        assert_eq!(fold("οσ"), "οσ");

        let source = "ΟΣ";
        let folded = Folded::new(source);
        assert_eq!(folded.text(), "οσ");
        assert_eq!(folded.source_range(source, 0..4), 0..4);
    }

    #[test]
    fn folded_maps_offsets_back_to_the_source() {
        let source = "Árbol \u{212A}";
        let folded = Folded::new(source);
        assert_eq!(folded.text(), "árbol k");
        assert_eq!(folded.source_range(source, 0..6), 0..6);
        // `K` (U+212A) is three bytes in the source and one byte folded.
        let start = folded.text().find('k').unwrap();
        assert_eq!(folded.source_range(source, start..start + 1), 7..10);
        assert_eq!(&source[7..10], "\u{212A}");
    }

    #[test]
    fn folded_expands_characters_that_lowercase_to_several() {
        let source = "aİb";
        let folded = Folded::new(source);
        assert_eq!(folded.text(), "ai̇b");
        assert_eq!(folded.source_range(source, 1..4), 1..3);
        assert_eq!(folded.source_range(source, 4..5), 3..4);
    }
}
