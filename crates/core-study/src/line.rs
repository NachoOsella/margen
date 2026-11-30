//! Lines of a note, what each line is, and where card syntax may appear in it.

use std::ops::Range;

/// Content ranges of a note's lines, without their endings. A trailing newline does not add an
/// empty line, so every line can receive an id before it.
pub(crate) struct Lines {
    ranges: Vec<Range<usize>>,
    /// One past the end of each line, ending included: the start of the next line.
    starts: Vec<usize>,
}

impl Lines {
    pub(crate) fn new(source: &str) -> Self {
        let mut ranges = Vec::new();
        let mut starts = Vec::new();
        let mut start = 0;
        for segment in source.split_inclusive('\n') {
            let content = segment.strip_suffix('\n').unwrap_or(segment);
            let content = content.strip_suffix('\r').unwrap_or(content);
            ranges.push(start..start + content.len());
            starts.push(start + segment.len());
            start += segment.len();
        }
        Self { ranges, starts }
    }

    pub(crate) fn len(&self) -> usize {
        self.ranges.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub(crate) fn content(&self, index: usize) -> Range<usize> {
        self.ranges[index].clone()
    }

    /// The start of the next line, or the end of the source for the last one.
    pub(crate) fn next(&self, index: usize) -> usize {
        self.starts[index]
    }

    /// The line ending, or `""` when the source ends with the line.
    pub(crate) fn ending<'a>(&self, index: usize, source: &'a str) -> &'a str {
        &source[self.ranges[index].end..self.starts[index]]
    }

    /// The line that holds `offset`. The byte of a line ending belongs to the line it closes.
    pub(crate) fn line_of(&self, offset: usize) -> usize {
        self.ranges
            .partition_point(|range| range.start <= offset)
            .saturating_sub(1)
    }
}

/// What a line is, as far as card syntax and id placement go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    /// Paragraph text outside a list.
    Text,
    /// Paragraph text inside a list item.
    ListText,
    /// An ATX heading line or the text line of a setext heading.
    Heading,
    /// The underline of a setext heading, which is syntax rather than content.
    Underline,
    /// Code, raw HTML, a table or frontmatter.
    Opaque,
}

impl LineKind {
    /// Whether card syntax can start on the line.
    pub(crate) fn is_text(self) -> bool {
        matches!(self, LineKind::Text | LineKind::ListText)
    }
}

/// One line, with the ranges card syntax can use.
///
/// Inline code and math only cover part of a line, so they are subtracted from `visible` rather
/// than blocking it: `a \`x::y\` b :: c` splits at the second `::`, not inside the code span.
pub(crate) struct LineView {
    /// The line content without its ending and without a trailing card id.
    pub(crate) range: Range<usize>,
    /// The parts of `range` outside inline code and math, in source order.
    pub(crate) visible: Vec<Range<usize>>,
    pub(crate) kind: LineKind,
    /// The card id at the end of the line, without `^`.
    pub(crate) id: Option<String>,
}

impl LineView {
    pub(crate) fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.range.clone()]
    }

    pub(crate) fn is_blank(&self, source: &str) -> bool {
        self.text(source).trim().is_empty()
    }

    /// The first offset of `needle` outside inline code and math.
    pub(crate) fn first_position(&self, source: &str, needle: &str) -> Option<usize> {
        self.visible.iter().find_map(|segment| {
            source[segment.clone()]
                .find(needle)
                .map(|at| segment.start + at)
        })
    }
}
