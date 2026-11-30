use std::ops::Range;

use ropey::Rope;

/// The note text, held as a rope so inserting into a long note stays cheap.
///
/// Every offset this crate accepts or reports is a **character** offset, not a byte offset. The
/// buffer converts to bytes, lines and columns for views that need them. A line is terminated by
/// `\n`; a file that ends with a newline reports one extra empty line, as text editors do.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    rope: Rope,
}

impl Buffer {
    pub fn new(source: &str) -> Self {
        Self {
            rope: Rope::from_str(source),
        }
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_chars() == 0
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Number of lines. A trailing newline starts one final empty line.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// The characters in `range`, clamped to the buffer. Chunks are joined, so `\r\n` stays as is.
    pub fn slice(&self, range: Range<usize>) -> String {
        let start = range.start.min(self.len_chars());
        let end = range.end.min(self.len_chars()).max(start);
        self.rope.slice(start..end).to_string()
    }

    pub fn char_at(&self, pos: usize) -> Option<char> {
        self.rope.get_char(pos)
    }

    /// Replaces `range` with `text` and returns the characters that were removed.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> String {
        let start = range.start.min(self.len_chars());
        let end = range.end.min(self.len_chars()).max(start);
        let removed = self.rope.slice(start..end).to_string();
        if start < end {
            self.rope.remove(start..end);
        }
        if !text.is_empty() {
            self.rope.insert(start, text);
        }
        removed
    }

    pub fn byte_to_char(&self, byte: usize) -> usize {
        self.rope
            .try_byte_to_char(byte.min(self.len_bytes()))
            .unwrap_or_else(|_| self.len_chars())
    }

    pub fn char_to_byte(&self, pos: usize) -> usize {
        self.rope.char_to_byte(pos.min(self.len_chars()))
    }

    pub fn char_to_line(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len_chars()))
    }

    /// Line and character column of `pos`. Columns exclude the line terminator.
    pub fn char_to_line_col(&self, pos: usize) -> (usize, usize) {
        let line = self.char_to_line(pos);
        (line, pos.saturating_sub(self.line_start(line)))
    }

    /// Character offset of `col` on `line`, clamped to the line content (before the terminator).
    pub fn line_col_to_char(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        self.line_start(line) + col.min(self.line_len(line))
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope
            .line_to_char(line.min(self.line_count().saturating_sub(1)))
    }

    /// Character offset just past the line content, before its `\n` or `\r\n`.
    pub fn line_end(&self, line: usize) -> usize {
        self.line_start(line) + self.line_len(line)
    }

    /// Characters in the line, excluding its terminator.
    pub fn line_len(&self, line: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
            if len > 0 && slice.char(len - 1) == '\r' {
                len -= 1;
            }
        }
        len
    }

    /// FNV-1a hash of the line, terminator included, without allocating.
    pub(crate) fn line_hash(&self, line: usize) -> u64 {
        let line = line.min(self.line_count().saturating_sub(1));
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for chunk in self.rope.line(line).chunks() {
            for byte in chunk.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        hash
    }

    /// The line content without its terminator.
    pub fn line(&self, line: usize) -> String {
        let line = line.min(self.line_count().saturating_sub(1));
        let start = self.line_start(line);
        self.slice(start..start + self.line_len(line))
    }

    /// Whether the line ends with `\n` or `\r\n` rather than the end of the file.
    pub fn line_is_terminated(&self, line: usize) -> bool {
        let line = line.min(self.line_count().saturating_sub(1));
        matches!(self.rope.get_char(self.line_end(line)), Some('\n' | '\r'))
    }

    /// Last line that holds content. For `"a\n"` this is line 0, not the empty line after it.
    pub fn last_content_line(&self) -> usize {
        if self.is_empty() || self.rope.get_char(self.len_chars() - 1) != Some('\n') {
            self.line_count() - 1
        } else {
            self.line_count() - 2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Buffer;

    #[test]
    fn offsets_round_trip_across_lines_and_multibyte_text() {
        let buffer = Buffer::new("héllo\n世界\n🙂x\n");
        assert_eq!(buffer.len_chars(), 12);
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line(0), "héllo");
        assert_eq!(buffer.line(1), "世界");
        assert_eq!(buffer.line(2), "🙂x");
        assert_eq!(buffer.line(3), "");
        assert_eq!(buffer.last_content_line(), 2);

        assert_eq!(buffer.char_to_line_col(0), (0, 0));
        assert_eq!(buffer.char_to_line_col(5), (0, 5));
        assert_eq!(buffer.char_to_line_col(6), (1, 0));
        assert_eq!(buffer.char_to_line_col(9), (2, 0));
        assert_eq!(buffer.line_col_to_char(2, 1), 10);
        assert_eq!(buffer.line_col_to_char(2, 99), 11);
        assert_eq!(buffer.line_col_to_char(99, 0), buffer.len_chars());

        for pos in 0..=buffer.len_chars() {
            let byte = buffer.char_to_byte(pos);
            assert_eq!(buffer.byte_to_char(byte), pos);
        }
        assert_eq!(buffer.char_to_byte(6), "héllo\n".len());
    }

    #[test]
    fn replace_returns_the_removed_text() {
        let mut buffer = Buffer::new("un café 🙂");
        let removed = buffer.replace(3..7, "thé");
        assert_eq!(removed, "café");
        assert_eq!(buffer.text(), "un thé 🙂");
    }

    #[test]
    fn line_bounds_exclude_crlf() {
        let buffer = Buffer::new("a\r\nb\r\n");
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line(0), "a");
        assert_eq!(buffer.line_end(0), 1);
        assert!(buffer.line_is_terminated(0));
        assert_eq!(buffer.line_start(1), 3);
        assert!(!buffer.line_is_terminated(2));
    }
}
