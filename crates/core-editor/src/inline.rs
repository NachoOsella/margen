use std::ops::Range;

use crate::Buffer;
use crate::change::{Bias, ChangeSet, Plan};
use crate::command::{Outcome, finish};
use crate::selection::Selections;
use crate::text::word_range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Bold,
    Italic,
    Strike,
    Code,
    Highlight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Marker {
    ch: char,
    len: usize,
}

impl Marker {
    fn text(self) -> String {
        std::iter::repeat_n(self.ch, self.len).collect()
    }
}

impl Style {
    /// Markers that wrap this style, most common first. The first one is used when wrapping.
    fn markers(self) -> &'static [(char, usize)] {
        match self {
            Style::Bold => &[('*', 2), ('_', 2)],
            Style::Italic => &[('*', 1), ('_', 1)],
            Style::Strike => &[('~', 2)],
            Style::Code => &[('`', 1)],
            Style::Highlight => &[('=', 2)],
        }
    }
}

enum Wrap {
    /// The markers sit inside the selection; remove the given number of bytes per side.
    Inside { remove: usize },
    /// The markers sit just outside the selection.
    Outside { remove: usize },
}

pub(crate) fn toggle(
    buffer: &mut Buffer,
    selections: &Selections,
    style: Style,
) -> Option<Outcome> {
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for (owner, selection) in selections.iter().enumerate() {
        let collapsed = selection.is_empty();
        let reversed = selection.reversed();
        let range = if collapsed {
            word_range(buffer, selection.head)
        } else {
            selection.range()
        };
        // A collapsed caret stays a caret; a non-empty selection keeps its direction.
        let caret = |anchor: Plan, head: Plan| -> (Plan, Plan) {
            if collapsed {
                let bias = if selection.head >= range.end {
                    Bias::Start
                } else {
                    Bias::After
                };
                let plan = Plan::At(selection.head, bias);
                (plan, plan)
            } else if reversed {
                (head, anchor)
            } else {
                (anchor, head)
            }
        };

        match find_wrap(buffer, &range, style) {
            Some(Wrap::Inside { remove }) => {
                changes.replace_for(owner, range.start..range.start + remove, "");
                changes.replace_for(owner, range.end - remove..range.end, "");
                plans.push(caret(
                    Plan::At(range.start, Bias::After),
                    Plan::At(range.end, Bias::Start),
                ));
            }
            Some(Wrap::Outside { remove }) => {
                changes.replace_for(owner, range.start - remove..range.start, "");
                changes.replace_for(owner, range.end..range.end + remove, "");
                plans.push(caret(
                    Plan::At(range.start, Bias::After),
                    Plan::At(range.end, Bias::Start),
                ));
            }
            None => {
                let (marker, len) = wrapping_marker(buffer, &range, style);
                if range.is_empty() {
                    changes.insert_for(owner, range.start, &format!("{marker}{marker}"));
                    let between = Plan::Inside(range.start, len);
                    plans.push((between, between));
                } else {
                    changes.insert_for(owner, range.start, &marker);
                    changes.insert_for(owner, range.end, &marker);
                    if collapsed {
                        plans.push(caret(
                            Plan::At(range.start, Bias::After),
                            Plan::At(range.end, Bias::Start),
                        ));
                    } else {
                        plans.push(caret(
                            Plan::Inside(range.start, len),
                            Plan::At(range.end, Bias::Start),
                        ));
                    }
                }
            }
        }
    }
    finish(buffer, changes, &plans, selections.primary_index())
}

/// The marker to wrap with and its length in bytes.
///
/// Inline code picks a backtick run longer than any run inside the content, so code that contains
/// backticks stays one span.
fn wrapping_marker(buffer: &Buffer, range: &Range<usize>, style: Style) -> (String, usize) {
    if style == Style::Code {
        let content = buffer.slice(range.clone());
        let longest = content
            .as_bytes()
            .split(|byte| *byte != b'`')
            .map(<[u8]>::len)
            .max()
            .unwrap_or(0);
        let len = longest + 1;
        return ("`".repeat(len), len);
    }
    let marker = Marker {
        ch: style.markers()[0].0,
        len: style.markers()[0].1,
    };
    (marker.text(), marker.len)
}

fn find_wrap(buffer: &Buffer, range: &Range<usize>, style: Style) -> Option<Wrap> {
    for &(ch, len) in style.markers() {
        let marker = Marker { ch, len };
        if let Some(remove) = wrapped_inside(buffer, range, marker, style) {
            return Some(Wrap::Inside { remove });
        }
        if let Some(remove) = wrapped_outside(buffer, range, marker, style) {
            return Some(Wrap::Outside { remove });
        }
    }
    None
}

/// Whether the character at `pos` is escaped by an odd number of backslashes.
fn is_escaped(buffer: &Buffer, pos: usize) -> bool {
    let mut backslashes = 0;
    let mut at = pos;
    while at > 0 && buffer.char_at(at - 1) == Some('\\') {
        backslashes += 1;
        at -= 1;
    }
    backslashes % 2 == 1
}

fn run_before(buffer: &Buffer, pos: usize, ch: char) -> usize {
    let mut run = 0;
    while pos > run && buffer.char_at(pos - run - 1).is_some_and(|c| c == ch) {
        run += 1;
    }
    run
}

fn run_after(buffer: &Buffer, pos: usize, ch: char) -> usize {
    let mut run = 0;
    while buffer.char_at(pos + run).is_some_and(|c| c == ch) {
        run += 1;
    }
    run
}

/// The run without an escaped first marker, which Markdown treats as literal text.
fn unescaped_run(buffer: &Buffer, pos: usize, ch: char, forward: bool) -> usize {
    let run = if forward {
        run_after(buffer, pos, ch)
    } else {
        run_before(buffer, pos, ch)
    };
    if run == 0 {
        return 0;
    }
    let start = if forward { pos } else { pos - run };
    if is_escaped(buffer, start) {
        run - 1
    } else {
        run
    }
}

/// Whether a marker run of `len` is one that wrapping would remove for this style.
fn is_wrapping_run(style: Style, len: usize, run: usize) -> bool {
    if run < len {
        return false;
    }
    if style == Style::Italic {
        // `*` and `_` stack: a run of three is bold plus italic, so toggling italic removes one.
        run % 2 == 1
    } else {
        true
    }
}

/// How many marker bytes to remove from each side when toggling this style off.
fn removal_len(style: Style, run: usize) -> usize {
    if style == Style::Code {
        // A code span may use any number of backticks; remove the whole run.
        return run;
    }
    if style == Style::Italic { 1 } else { 2 }
}

fn wrapped_inside(
    buffer: &Buffer,
    range: &Range<usize>,
    marker: Marker,
    style: Style,
) -> Option<usize> {
    if range.end - range.start < marker.len * 2 {
        return None;
    }
    let before = unescaped_run(buffer, range.start, marker.ch, true);
    let after = unescaped_run(buffer, range.end, marker.ch, false);
    if !is_wrapping_run(style, marker.len, before) || !is_wrapping_run(style, marker.len, after) {
        return None;
    }
    if marker.ch == '_' {
        let before_start = range.start.checked_sub(1).and_then(|at| buffer.char_at(at));
        let after_end = buffer.char_at(range.end);
        if before_start.is_some_and(char::is_alphanumeric)
            || after_end.is_some_and(char::is_alphanumeric)
        {
            return None;
        }
    }
    let remove = removal_len(style, before.min(after));
    (range.end - range.start >= remove * 2).then_some(remove)
}

fn wrapped_outside(
    buffer: &Buffer,
    range: &Range<usize>,
    marker: Marker,
    style: Style,
) -> Option<usize> {
    let before = unescaped_run(buffer, range.start, marker.ch, false);
    let after = unescaped_run(buffer, range.end, marker.ch, true);
    if !is_wrapping_run(style, marker.len, before) || !is_wrapping_run(style, marker.len, after) {
        return None;
    }
    if marker.ch == '_' {
        let before_start = range
            .start
            .checked_sub(before + 1)
            .and_then(|at| buffer.char_at(at));
        let after_end = buffer.char_at(range.end + after);
        if before_start.is_some_and(char::is_alphanumeric)
            || after_end.is_some_and(char::is_alphanumeric)
        {
            return None;
        }
    }
    Some(removal_len(style, before.min(after)))
}

pub(crate) fn insert_link(buffer: &mut Buffer, selections: &Selections) -> Option<Outcome> {
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for (owner, selection) in selections.iter().enumerate() {
        let reversed = selection.reversed();
        if selection.is_empty() {
            changes.insert_for(owner, selection.head, "[[]]");
            let caret = Plan::Inside(selection.head, 2);
            plans.push((caret, caret));
        } else {
            changes.insert_for(owner, selection.start(), "[[");
            changes.insert_for(owner, selection.end(), "]]");
            let anchor = Plan::Inside(selection.start(), 2);
            let head = Plan::At(selection.end(), Bias::Start);
            if reversed {
                plans.push((head, anchor));
            } else {
                plans.push((anchor, head));
            }
        }
    }
    finish(buffer, changes, &plans, selections.primary_index())
}

#[cfg(test)]
mod tests {
    use super::{Style, is_wrapping_run};

    #[test]
    fn italic_runs_stack_on_bold() {
        assert!(is_wrapping_run(Style::Italic, 1, 1));
        assert!(!is_wrapping_run(Style::Italic, 1, 2));
        assert!(is_wrapping_run(Style::Italic, 1, 3));
        assert!(is_wrapping_run(Style::Bold, 2, 2));
        assert!(is_wrapping_run(Style::Bold, 2, 3));
        assert!(!is_wrapping_run(Style::Bold, 2, 1));
        assert!(is_wrapping_run(Style::Code, 1, 2));
        assert_eq!(Style::Bold.markers()[0], ('*', 2));
    }
}
