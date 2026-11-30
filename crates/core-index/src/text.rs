//! Line lookup and snippet windows over a note's source.

use std::ops::Range;

/// Byte offsets of the first character of every line.
pub(crate) fn line_starts(source: &str) -> Vec<u32> {
    let mut starts = vec![0];
    for (index, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push((index + 1) as u32);
        }
    }
    starts
}

/// 1-based line that contains `offset`.
pub(crate) fn line_of(starts: &[u32], offset: usize) -> usize {
    starts
        .partition_point(|start| *start as usize <= offset)
        .max(1)
}

/// Byte range of `line`, newline and carriage return excluded.
pub(crate) fn line_span(source: &str, starts: &[u32], line: usize) -> Range<usize> {
    let start = starts
        .get(line.saturating_sub(1))
        .copied()
        .unwrap_or_default() as usize;
    let mut end = starts
        .get(line)
        .map_or(source.len(), |next| *next as usize)
        .min(source.len());
    end = end.max(start);
    while end > start && matches!(source.as_bytes()[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    start..end
}

/// A trimmed, length-limited slice of a line and where it came from.
pub(crate) struct Window {
    /// The text to display. Leading and trailing `...` mark a clipped line.
    pub text: String,
    /// Bytes of the line the window covers, before trimming or clipping.
    pub span: Range<usize>,
    /// Byte offset of the window's first byte inside `text`; `...` adds a prefix.
    pub offset: usize,
}

impl Window {
    /// Map a byte range in the line into the displayed text.
    pub fn map(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.end < self.span.start || range.start > self.span.end {
            return None;
        }
        let start = range.start.max(self.span.start).min(self.span.end);
        let end = range.end.min(self.span.end).max(start);
        Some(start - self.span.start + self.offset..end - self.span.start + self.offset)
    }
}

/// Trim a line and keep at most `max` bytes around `focus`.
pub(crate) fn clip(line: &str, focus: Range<usize>, max: usize) -> Window {
    let start = line.len() - line.trim_start().len();
    let end = line.trim_end().len();
    if end <= start {
        return Window {
            text: String::new(),
            span: start..start,
            offset: 0,
        };
    }
    let focus_start = focus.start.clamp(start, end);
    if end - start <= max {
        return Window {
            text: line[start..end].to_string(),
            span: start..end,
            offset: 0,
        };
    }

    let latest_start = end.saturating_sub(max).max(start);
    let mut window_start = latest_start
        .min(focus_start.saturating_sub(max / 3))
        .max(start);
    window_start = floor_boundary(line, window_start);
    let mut window_end = ceil_boundary(line, (window_start + max).min(end));
    if window_end <= window_start {
        window_start = floor_boundary(line, latest_start);
        window_end = ceil_boundary(line, (window_start + max).min(end));
    }

    let mut text = String::new();
    if window_start > start {
        text.push_str("...");
    }
    let offset = text.len();
    text.push_str(&line[window_start..window_end]);
    if window_end < end {
        text.push_str("...");
    }
    Window {
        text,
        span: window_start..window_end,
        offset,
    }
}

pub(crate) fn floor_boundary(line: &str, mut index: usize) -> usize {
    index = index.min(line.len());
    while index > 0 && !line.is_char_boundary(index) {
        index -= 1;
    }
    index
}

pub(crate) fn ceil_boundary(line: &str, mut index: usize) -> usize {
    index = index.min(line.len());
    while index < line.len() && !line.is_char_boundary(index) {
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_line_that_holds_an_offset() {
        let source = "first\nsecond\n\nfourth";
        let starts = line_starts(source);
        assert_eq!(line_of(&starts, 0), 1);
        assert_eq!(line_of(&starts, 5), 1);
        assert_eq!(line_of(&starts, 6), 2);
        assert_eq!(line_of(&starts, source.len()), 4);
        assert_eq!(line_span(source, &starts, 2), 6..12);
        assert_eq!(line_span(source, &starts, 3), 13..13);
    }

    #[test]
    fn trims_a_short_line_and_keeps_the_focus() {
        let line = "  See [[Note]] and more  ";
        let window = clip(line, 7..13, 200);
        assert_eq!(window.text, "See [[Note]] and more");
        assert_eq!(window.map(7..13), Some(5..11));
        assert_eq!(&window.text[5..11], "[Note]");
    }

    #[test]
    fn clips_a_long_line_around_the_focus() {
        let line = format!("{}TARGET{}", "a".repeat(300), "b".repeat(300));
        let window = clip(&line, 300..306, 120);
        assert!(window.text.starts_with("..."));
        assert!(window.text.ends_with("..."));
        let mapped = window
            .map(300..306)
            .expect("the focus is inside the window");
        assert_eq!(&window.text[mapped.clone()], "TARGET");
    }

    #[test]
    fn maps_part_of_a_range_that_crosses_the_line() {
        let line = "alpha beta";
        let window = clip(line, 0..5, 200);
        assert_eq!(window.map(3..40), Some(3..10));
    }
}
