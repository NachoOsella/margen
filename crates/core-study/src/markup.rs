//! Where the card syntax lives in the source.
//!
//! Cloze blanks are the one bit of card syntax `core-markdown` does not model, so they are found
//! here: inside the visible part of a line, outside the code and formulas the parser reported.

use std::ops::Range;

use crate::line::LineView;

/// The content ranges of the `==blanks==` on a line, in order. Unclosed and empty blanks are not
/// clozes, so `a == b` and `====` produce none.
pub(crate) fn cloze_spans(source: &str, view: &LineView) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut open: Option<usize> = None;
    for segment in &view.visible {
        let text = &source[segment.clone()];
        let mut offset = 0;
        while let Some(found) = text[offset..].find("==") {
            let at = offset + found;
            let absolute = segment.start + at;
            match open.take() {
                Some(start) if absolute > start => spans.push(start..absolute),
                Some(_) => {}
                None => open = Some(absolute + 2),
            }
            offset = at + 2;
        }
    }
    spans
}

/// The line with the markers of its blanks removed, and one blank replaced by `[...]` when
/// `blank` is set. Inline code and other Markdown are kept as written.
pub(crate) fn render_cloze(
    source: &str,
    content: &Range<usize>,
    spans: &[Range<usize>],
    blank: Option<usize>,
) -> String {
    let mut text = String::new();
    let mut cursor = content.start;
    for (position, span) in spans.iter().enumerate() {
        text.push_str(&source[cursor..span.start - 2]);
        if blank == Some(position) {
            text.push_str("[...]");
        } else {
            text.push_str(&source[span.clone()]);
        }
        cursor = span.end + 2;
    }
    text.push_str(&source[cursor..content.end]);
    text.trim().to_string()
}
