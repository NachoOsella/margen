//! Case folding that keeps byte offsets intact.
//!
//! Search reports byte ranges into the source it was given, so the haystack it scans must have the
//! same layout as the source. A character whose lowercase form changes its UTF-8 length, such as
//! `İ`, is kept as written: matching it case-insensitively is less important than a range that
//! slices the note correctly.

/// Lowercase `text` without changing its byte length.
pub(crate) fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for character in text.chars() {
        let mut lower = character.to_lowercase();
        match (lower.next(), lower.next()) {
            (Some(single), None) if single.len_utf8() == character.len_utf8() => {
                folded.push(single)
            }
            _ => folded.push(character),
        }
    }
    debug_assert_eq!(folded.len(), text.len());
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercases_without_moving_offsets() {
        let text = "Árbol LOCAL ñandú";
        let folded = fold(text);
        assert_eq!(folded, "árbol local ñandú");
        assert_eq!(folded.len(), text.len());
    }

    #[test]
    fn keeps_characters_whose_lowercase_changes_length() {
        // `İ` lowercases to two code points in total, so folding it would shift every later byte.
        let text = "İstanbul";
        let folded = fold(text);
        assert_eq!(folded.len(), text.len());
        assert!(folded.starts_with('İ'));
        assert!(folded.ends_with("stanbul"));
    }
}
