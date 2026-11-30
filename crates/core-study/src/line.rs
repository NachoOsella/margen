//! Lines of a note and where card syntax may appear in them.

use std::ops::Range;

/// Content ranges of a note's lines, without their endings. A trailing newline does not add an
/// empty line, so every line can receive an id before it.
pub(crate) struct Lines {
    ranges: Vec<Range<usize>>,
}

impl Lines {
    pub(crate) fn new(source: &str) -> Self {
        let mut ranges = Vec::new();
        let mut start = 0;
        for segment in source.split_inclusive('\n') {
            let content = segment.strip_suffix('\n').unwrap_or(segment);
            let content = content.strip_suffix('\r').unwrap_or(content);
            ranges.push(start..start + content.len());
            start += segment.len();
        }
        Self { ranges }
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

    /// The line that holds `offset`. The byte of a line ending belongs to the line it closes.
    pub(crate) fn line_of(&self, offset: usize) -> usize {
        self.ranges
            .partition_point(|range| range.start <= offset)
            .saturating_sub(1)
    }
}

/// One line, with the ranges card syntax can use.
///
/// Block syntax such as code and tables blocks the whole line. Inline code and math only cover
/// part of it, so they are subtracted from `visible` instead: `a \`x::y\` b :: c` splits at the
/// second `::`, not inside the code span.
pub(crate) struct LineView {
    /// The line content without its ending and without a trailing card id.
    pub(crate) range: Range<usize>,
    /// The parts of `range` outside inline code and math, in source order.
    pub(crate) visible: Vec<Range<usize>>,
    /// Whether the line belongs to code, HTML, a table or a formula, or is a heading.
    pub(crate) blocked: bool,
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

    /// The line with code and math removed. Only used for exact comparisons such as a lone `?`.
    pub(crate) fn visible_text(&self, source: &str) -> String {
        self.visible
            .iter()
            .map(|segment| &source[segment.clone()])
            .collect()
    }

    /// The first offset of `needle` outside code and math.
    pub(crate) fn first_position(&self, source: &str, needle: &str) -> Option<usize> {
        self.visible.iter().find_map(|segment| {
            source[segment.clone()]
                .find(needle)
                .map(|at| segment.start + at)
        })
    }
}
