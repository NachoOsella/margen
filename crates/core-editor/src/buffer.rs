use std::ops::Range;

use ropey::Rope;

/// The note text, held as a rope so inserting into a long note stays cheap.
///
/// Every offset this crate accepts or reports for a position is a **UTF-8 byte offset**, the same
/// unit Rune uses for carets. Byte offsets are always clamped to a character boundary. The buffer
/// also converts to characters, lines and columns for code that needs them. A line is terminated
/// by `\n` or `\r\n`; a file that ends with a newline reports one extra empty line, as text editors
/// do.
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

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Number of lines. A trailing newline starts one final empty line.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Lines as rope slices, terminator included, for scans that must not allocate per line.
    pub(crate) fn line_slices(&self) -> impl Iterator<Item = ropey::RopeSlice<'_>> {
        self.rope.lines()
    }

    /// One line as a rope slice, terminator included.
    pub(crate) fn line_slice(&self, line: usize) -> ropey::RopeSlice<'_> {
        self.rope
            .line(line.min(self.line_count().saturating_sub(1)))
    }

    /// The text in `range`, clamped to character boundaries inside the buffer.
    pub fn slice(&self, range: Range<usize>) -> String {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end).max(start);
        self.rope.byte_slice(start..end).to_string()
    }

    /// The character at `byte`, rounded down when the offset is inside a character.
    pub fn char_at(&self, byte: usize) -> Option<char> {
        if byte > self.len_bytes() {
            return None;
        }
        let char_index = self.rope.try_byte_to_char(byte).ok()?;
        self.rope.get_char(char_index)
    }

    /// Replaces the byte `range` with `text` and returns the characters that were removed.
    pub fn replace(&mut self, range: Range<usize>, text: &str) -> String {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end).max(start);
        let start_char = self.rope.byte_to_char(start);
        let end_char = self.rope.byte_to_char(end);
        let removed = self.rope.slice(start_char..end_char).to_string();
        if start_char < end_char {
            self.rope.remove(start_char..end_char);
        }
        if !text.is_empty() {
            self.rope.insert(start_char, text);
        }
        removed
    }

    /// Rounds `byte` down to the start of the character that contains it.
    pub(crate) fn clamp_boundary(&self, byte: usize) -> usize {
        let mut byte = byte.min(self.len_bytes());
        while byte > 0 {
            let char_index = self.rope.try_byte_to_char(byte).unwrap_or(self.len_chars());
            if self.rope.char_to_byte(char_index) == byte {
                break;
            }
            byte -= 1;
        }
        byte
    }

    /// Number of bytes before `byte`, rounded down when it is inside a character.
    pub fn byte_to_char(&self, byte: usize) -> usize {
        self.rope
            .try_byte_to_char(self.clamp_boundary(byte))
            .unwrap_or_else(|_| self.len_chars())
    }

    pub fn char_to_byte(&self, char_index: usize) -> usize {
        self.rope.char_to_byte(char_index.min(self.len_chars()))
    }

    pub fn byte_to_line(&self, byte: usize) -> usize {
        self.rope.byte_to_line(self.clamp_boundary(byte))
    }

    /// Line and byte column of `byte`. Columns exclude the line terminator.
    pub fn byte_to_line_col(&self, byte: usize) -> (usize, usize) {
        let byte = self.clamp_boundary(byte);
        let line = self.rope.byte_to_line(byte);
        (line, byte - self.line_start(line))
    }

    /// Byte offset of a byte `column` on `line`, clamped to the line content.
    pub fn line_col_to_byte(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        self.line_start(line) + col.min(self.line_len(line))
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope
            .line_to_byte(line.min(self.line_count().saturating_sub(1)))
    }

    /// Byte offset just past the line content, before its `\n` or `\r\n`.
    pub fn line_end(&self, line: usize) -> usize {
        self.line_start(line) + self.line_len(line)
    }

    /// Bytes in the line, excluding its terminator.
    pub fn line_len(&self, line: usize) -> usize {
        let line = line.min(self.line_count().saturating_sub(1));
        let slice = self.rope.line(line);
        let mut bytes = slice.len_bytes();
        if bytes > 0 && slice.char(slice.len_chars() - 1) == '\n' {
            bytes -= 1;
            if slice.len_chars() > 1 && slice.char(slice.len_chars() - 2) == '\r' {
                bytes -= 1;
            }
        }
        bytes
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
        self.slice(self.line_start(line)..self.line_end(line))
    }

    /// Whether the line ends with `\n` or `\r\n` rather than the end of the file.
    pub fn line_is_terminated(&self, line: usize) -> bool {
        let line = line.min(self.line_count().saturating_sub(1));
        matches!(self.char_at(self.line_end(line)), Some('\n' | '\r'))
    }

    /// Last line that holds content. For `"a\n"` this is line 0, not the empty line after it.
    pub fn last_content_line(&self) -> usize {
        if self.is_empty() || self.char_at(self.len_bytes() - 1) != Some('\n') {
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
        assert_eq!(buffer.len_bytes(), 20);
        assert_eq!(buffer.len_chars(), 12);
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line(0), "héllo");
        assert_eq!(buffer.line(1), "世界");
        assert_eq!(buffer.line(2), "🙂x");
        assert_eq!(buffer.line(3), "");
        assert_eq!(buffer.last_content_line(), 2);

        assert_eq!(buffer.byte_to_line_col(0), (0, 0));
        assert_eq!(buffer.byte_to_line_col(7), (1, 0));
        assert_eq!(buffer.byte_to_line_col(14), (2, 0));
        assert_eq!(buffer.line_col_to_byte(2, 4), 18);
        assert_eq!(buffer.line_col_to_byte(2, 99), 19);
        assert_eq!(buffer.line_col_to_byte(99, 0), buffer.len_bytes());

        for byte in [0, 1, 3, 6, 7, 13, 14, 18, 20] {
            let char_index = buffer.byte_to_char(byte);
            assert_eq!(buffer.char_to_byte(char_index), byte);
        }
        assert_eq!(buffer.char_to_byte(6), 7);
        assert_eq!(buffer.byte_to_char(4), 3);
        assert_eq!(buffer.slice(4..5), "l");
        assert_eq!(buffer.slice(7..13), "世界");
        assert_eq!(buffer.char_at(14), Some('🙂'));
        assert_eq!(buffer.char_at(15), Some('🙂'));
        assert_eq!(buffer.char_at(20), None);
    }

    #[test]
    fn replace_returns_the_removed_text() {
        let mut buffer = Buffer::new("un café 🙂");
        let removed = buffer.replace(3..8, "thé");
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
