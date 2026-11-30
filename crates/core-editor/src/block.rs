use std::collections::{BTreeSet, HashMap};

use crate::Buffer;
use crate::change::{Bias, ChangeSet, Plan};
use crate::command::{Outcome, finish};
use crate::selection::{Selection, Selections};
use crate::text::{Fence, classify_fence, parse_line_start};

/// Indent added by [`crate::Command::Indent`] and removed by [`crate::Command::Outdent`].
const INDENT: &str = "  ";

/// Lines a selection touches. A selection that ends at the start of a line does not touch it.
pub(crate) fn touched_lines(buffer: &Buffer, selection: &Selection) -> (usize, usize) {
    let first = buffer.char_to_line(selection.start());
    let mut last = buffer.char_to_line(selection.end());
    if last > first && selection.end() == buffer.line_start(last) {
        last -= 1;
    }
    (first, last)
}

fn touched_set(buffer: &Buffer, selections: &Selections) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    for selection in selections.iter() {
        let (first, last) = touched_lines(buffer, selection);
        lines.extend(first..=last);
    }
    lines
}

fn fence_mask(buffer: &Buffer) -> Vec<bool> {
    let mut mask = Vec::with_capacity(buffer.line_count());
    let mut state = Fence::default();
    for line in 0..buffer.line_count() {
        let text = buffer.line(line);
        let (is_fence, next) = classify_fence(&text, state);
        mask.push(state.is_inside() || is_fence);
        state = next;
    }
    mask
}

pub(crate) fn enter(buffer: &mut Buffer, selections: &Selections) -> Option<Outcome> {
    let mut changes = ChangeSet::default();
    let mut plans = Vec::with_capacity(selections.len());
    for selection in selections.iter() {
        let line = buffer.char_to_line(selection.start());
        let line_start = buffer.line_start(line);
        let line_end = buffer.line_end(line);
        let text = buffer.line(line);
        let start = parse_line_start(&text);
        let structural = start.list.is_some() || start.quotes > 0;
        let empty_item = selection.is_empty()
            && structural
            && text.chars().skip(start.rest_start).all(char::is_whitespace);

        if empty_item {
            // An empty item ends the list or quote: drop its innermost marker, keep the outer ones.
            let marker = match &start.list {
                Some(list) => list.start,
                None => start.quote_start,
            };
            changes.replace(line_start + marker..line_end, "");
            let caret = Plan::At(line_start + marker, Bias::Start);
            plans.push((caret, caret));
            continue;
        }

        let continuation = continuation_text(&text, &start);
        let inserted = match continuation.is_empty() {
            true => "\n".to_string(),
            false => format!("\n{continuation}"),
        };
        let len = inserted.chars().count();
        changes.replace(selection.range(), &inserted);
        let caret = Plan::Inside(selection.start(), len);
        plans.push((caret, caret));
    }
    finish(buffer, changes, &plans, selections.primary_index())
}

/// Prefix for the new line: indentation, quote markers, the next list marker and an unchecked box.
fn continuation_text(text: &str, start: &crate::text::LineStart) -> String {
    let mut out = String::new();
    out.push_str(&text[..start.quote_end]);
    if let Some(list) = &start.list {
        out.push_str(&text[start.quote_end..list.start]);
        match (list.number, list.bullet) {
            (Some(number), _) => {
                out.push_str(&(number + 1).to_string());
                out.push(list.delimiter);
                out.push(' ');
            }
            (None, Some(bullet)) => {
                out.push(bullet);
                out.push(' ');
            }
            (None, None) => {}
        }
        if list.task.is_some() {
            out.push_str("[ ] ");
        }
    }
    out
}

pub(crate) fn indent(
    buffer: &mut Buffer,
    selections: &Selections,
    outdent: bool,
) -> Option<Outcome> {
    let mut changes = ChangeSet::default();
    for line in touched_set(buffer, selections) {
        let start = buffer.line_start(line);
        let text = buffer.line(line);
        if outdent {
            if text.starts_with('\t') {
                changes.replace(start..start + 1, "");
            } else if text.starts_with(INDENT) {
                changes.replace(start..start + INDENT.chars().count(), "");
            } else if text.starts_with(' ') {
                changes.replace(start..start + 1, "");
            }
        } else if !text.is_empty() {
            changes.insert(start, INDENT);
        }
    }
    let plans: Vec<(Plan, Plan)> = selections
        .iter()
        .map(|selection| {
            (
                Plan::At(selection.anchor, Bias::After),
                Plan::At(selection.head, Bias::After),
            )
        })
        .collect();
    finish(buffer, changes, &plans, selections.primary_index())
}

pub(crate) fn set_heading(
    buffer: &mut Buffer,
    selections: &Selections,
    level: u8,
) -> Option<Outcome> {
    if level > 6 {
        return None;
    }
    let fences = fence_mask(buffer);
    let mut changes = ChangeSet::default();
    for line in touched_set(buffer, selections) {
        if fences[line] {
            continue;
        }
        let text = buffer.line(line);
        let chars: Vec<char> = text.chars().collect();
        let start = parse_line_start(&text);
        let at = start.content_start;
        let mut hashes = 0;
        while hashes < 7 && at + hashes < chars.len() && chars[at + hashes] == '#' {
            hashes += 1;
        }
        let mut marker_len = None;
        if (1..=6).contains(&hashes) {
            let mut end = at + hashes;
            while end < chars.len() && matches!(chars[end], ' ' | '\t') {
                end += 1;
            }
            // A heading needs a space after the hashes unless it is the whole line.
            if end > at + hashes || end == chars.len() {
                marker_len = Some(end - at);
            }
        }
        if marker_len.is_none() && level == 0 {
            continue;
        }
        if marker_len.is_some_and(|_| hashes as u8 == level) {
            continue;
        }
        let line_start = buffer.line_start(line);
        let range = match marker_len {
            Some(len) => line_start + at..line_start + at + len,
            None => line_start + at..line_start + at,
        };
        let replacement = match level {
            0 => String::new(),
            _ => format!("{} ", "#".repeat(level as usize)),
        };
        changes.replace(range, &replacement);
    }
    let plans: Vec<(Plan, Plan)> = selections
        .iter()
        .map(|selection| {
            (
                Plan::At(selection.anchor, Bias::After),
                Plan::At(selection.head, Bias::After),
            )
        })
        .collect();
    finish(buffer, changes, &plans, selections.primary_index())
}

pub(crate) fn toggle_task(buffer: &mut Buffer, selections: &Selections) -> Option<Outcome> {
    let fences = fence_mask(buffer);
    let mut changes = ChangeSet::default();
    for line in touched_set(buffer, selections) {
        if fences[line] {
            continue;
        }
        let text = buffer.line(line);
        let start = parse_line_start(&text);
        let line_start = buffer.line_start(line);
        match &start.list {
            Some(list) => {
                if let Some(span) = &list.task_span {
                    let checked = matches!(list.task, Some('x' | 'X'));
                    let box_char = line_start + span.start + 1;
                    changes.replace(box_char..box_char + 1, if checked { " " } else { "x" });
                } else {
                    changes.insert(line_start + list.end, "[ ] ");
                }
            }
            None => changes.insert(line_start + start.content_start, "- [ ] "),
        }
    }
    let plans: Vec<(Plan, Plan)> = selections
        .iter()
        .map(|selection| {
            (
                Plan::At(selection.anchor, Bias::After),
                Plan::At(selection.head, Bias::After),
            )
        })
        .collect();
    finish(buffer, changes, &plans, selections.primary_index())
}

/// Line blocks touched by the selections, with adjacent blocks merged so they move together.
fn blocks_of(buffer: &Buffer, selections: &Selections) -> Vec<(usize, usize)> {
    let mut blocks: Vec<(usize, usize)> = selections
        .iter()
        .map(|selection| touched_lines(buffer, selection))
        .collect();
    blocks.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(blocks.len());
    for (first, last) in blocks {
        if let Some(previous) = merged.last_mut()
            && first <= previous.1 + 1
        {
            previous.1 = previous.1.max(last);
            continue;
        }
        merged.push((first, last));
    }
    merged
}

/// End of the line as an offset: after its terminator, or the end of the file.
fn region_end(buffer: &Buffer, line: usize) -> usize {
    if line + 1 < buffer.line_count() {
        buffer.line_start(line + 1)
    } else {
        buffer.len_chars()
    }
}

/// The newline the file uses, preferring `\r\n` when any line has it.
fn preferred_newline(buffer: &Buffer) -> &'static str {
    for line in 0..buffer.line_count() {
        if buffer.line_is_terminated(line) {
            return if buffer.char_at(buffer.line_end(line)) == Some('\r') {
                "\r\n"
            } else {
                "\n"
            };
        }
    }
    "\n"
}

fn join_lines(buffer: &Buffer, order: &[usize], newline: &str, tail: bool) -> String {
    let mut out = String::new();
    for (index, &line) in order.iter().enumerate() {
        if index > 0 {
            out.push_str(newline);
        }
        out.push_str(&buffer.line(line));
    }
    if tail {
        out.push_str(newline);
    }
    out
}

fn remap(buffer: &Buffer, pos: usize, permutation: &HashMap<usize, usize>) -> usize {
    let (line, col) = buffer.char_to_line_col(pos);
    let line = permutation.get(&line).copied().unwrap_or(line);
    buffer.line_start(line) + col.min(buffer.line_len(line))
}

pub(crate) fn move_lines(
    buffer: &mut Buffer,
    selections: &Selections,
    up: bool,
) -> Option<Outcome> {
    let blocks = blocks_of(buffer, selections);
    let last_content = buffer.last_content_line();
    let newline = preferred_newline(buffer);
    let mut changes = ChangeSet::default();
    let mut permutation: HashMap<usize, usize> = HashMap::new();
    for &(first, last) in &blocks {
        if first > last_content {
            continue;
        }
        let (region_first, region_last) = if up {
            if first == 0 {
                continue;
            }
            (first - 1, last)
        } else {
            if last >= last_content {
                continue;
            }
            (first, last + 1)
        };
        let region_start = buffer.line_start(region_first);
        let end = region_end(buffer, region_last);
        let tail = buffer.line_is_terminated(region_last);
        let mut order: Vec<usize> = (first..=last).collect();
        if up {
            order.push(region_first);
        } else {
            order.insert(0, region_last);
        }
        changes.replace(
            region_start..end,
            &join_lines(buffer, &order, newline, tail),
        );
        for (index, &old) in order.iter().enumerate() {
            permutation.insert(old, region_first + index);
        }
    }
    if changes.is_empty() {
        return None;
    }
    let positions: Vec<(usize, usize)> = selections
        .iter()
        .map(|selection| (selection.anchor, selection.head))
        .collect();
    let mapping = changes.apply(buffer);
    let items = positions
        .into_iter()
        .map(|(anchor, head)| {
            Selection::new(
                remap(buffer, anchor, &permutation),
                remap(buffer, head, &permutation),
            )
        })
        .collect();
    Some(Outcome {
        changes: mapping.into_changes(),
        after: Selections::with_primary(items, selections.primary_index()),
    })
}

/// Where a line inside a duplicated block lands: the copy that was inserted below it.
fn duplicate_target(line: usize, blocks: &[(usize, usize)]) -> usize {
    let mut shift = 0;
    for &(first, last) in blocks {
        let height = last - first + 1;
        if line > last {
            shift += height;
        } else if line >= first {
            return line + shift + height;
        } else {
            break;
        }
    }
    line + shift
}

pub(crate) fn duplicate_lines(buffer: &mut Buffer, selections: &Selections) -> Option<Outcome> {
    let blocks = blocks_of(buffer, selections);
    let newline = preferred_newline(buffer);
    let mut changes = ChangeSet::default();
    for &(first, last) in &blocks {
        let end = region_end(buffer, last);
        let order: Vec<usize> = (first..=last).collect();
        let tail = buffer.line_is_terminated(last);
        let text = join_lines(buffer, &order, newline, tail);
        if tail {
            changes.insert(end, &text);
        } else {
            changes.insert(end, &format!("{newline}{text}"));
        }
    }
    if changes.is_empty() {
        return None;
    }
    let positions: Vec<(usize, usize)> = selections
        .iter()
        .map(|selection| (selection.anchor, selection.head))
        .collect();
    let mapping = changes.apply(buffer);
    let items = positions
        .into_iter()
        .map(|(anchor, head)| {
            let map = |pos: usize| {
                let (line, col) = buffer.char_to_line_col(pos);
                let target = duplicate_target(line, &blocks);
                buffer.line_start(target) + col.min(buffer.line_len(target))
            };
            Selection::new(map(anchor), map(head))
        })
        .collect();
    Some(Outcome {
        changes: mapping.into_changes(),
        after: Selections::with_primary(items, selections.primary_index()),
    })
}

#[cfg(test)]
mod tests {
    use crate::text::parse_line_start;

    #[test]
    fn continuation_keeps_nested_prefixes() {
        let text = "> 1. item";
        let start = parse_line_start(text);
        assert_eq!(super::continuation_text(text, &start), "> 2. ");
    }

    #[test]
    fn continuation_of_a_task_is_unchecked() {
        let text = "  * [x] hecho";
        let start = parse_line_start(text);
        assert_eq!(super::continuation_text(text, &start), "  * [ ] ");
    }
}
