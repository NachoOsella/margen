use std::collections::{BTreeSet, HashMap};

use crate::Buffer;
use crate::change::{Bias, ChangeSet, Plan};
use crate::command::{Outcome, finish};
use crate::selection::{Selection, Selections};
use crate::text::{Fence, LineStart, ListMarker, classify_fence, parse_line_start};

/// Indent added by [`crate::Command::Indent`] and removed by [`crate::Command::Outdent`].
const INDENT: &str = "  ";

/// Lines a selection touches. A selection that ends at the start of a line does not touch it.
pub(crate) fn touched_lines(buffer: &Buffer, selection: &Selection) -> (usize, usize) {
    let first = buffer.byte_to_line(selection.start());
    let mut last = buffer.byte_to_line(selection.end());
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
    for slice in buffer.line_slices() {
        if !fence_candidate(slice) {
            mask.push(state.is_inside());
            continue;
        }
        let text = slice.to_string();
        let (fence, next) = classify_fence(&text, state);
        mask.push(state.is_inside() || fence.in_code);
        state = next;
    }
    mask
}

/// A cheap pre-check before decoding a line for a fence.
///
/// Most lines are list items or paragraphs and fail after one character lookup. It walks a rope
/// slice directly, so a fence scan over a long note does not allocate or resolve a byte offset
/// per line.
fn fence_candidate(slice: ropey::RopeSlice<'_>) -> bool {
    let chars = slice.len_chars();
    if chars == 0 {
        return false;
    }
    let first = slice
        .chunks()
        .next()
        .and_then(|chunk| chunk.as_bytes().first())
        .copied();
    match first {
        Some(b' ' | b'\t' | b'>' | b'`' | b'~') => {}
        _ => return false,
    }
    let mut at = 0;
    loop {
        let mut spaces = 0;
        while at < chars && spaces < 4 && slice.char(at) == ' ' {
            at += 1;
            spaces += 1;
        }
        if spaces > 3 || at >= chars || slice.char(at) != '>' {
            break;
        }
        at += 1;
        if at < chars && matches!(slice.char(at), ' ' | '\t') {
            at += 1;
        }
    }
    let mut spaces = 0;
    while at < chars && spaces < 4 && slice.char(at) == ' ' {
        at += 1;
        spaces += 1;
    }
    at < chars && matches!(slice.char(at), '`' | '~')
}

/// The newline to use when adding a line at `line`: the file's own style.
fn line_ending(buffer: &Buffer, line: usize) -> &'static str {
    if buffer.line_is_terminated(line) {
        if buffer.char_at(buffer.line_end(line)) == Some('\r') {
            "\r\n"
        } else {
            "\n"
        }
    } else {
        preferred_newline(buffer)
    }
}

pub(crate) fn enter(buffer: &mut Buffer, selections: &Selections) -> Option<Outcome> {
    let fences = fence_mask(buffer);
    let mut changes = ChangeSet::default();
    let mut plans: Vec<Option<(Plan, Plan)>> = vec![None; selections.len()];
    let mut ordered: Vec<PendingSplit> = Vec::new();

    for (owner, selection) in selections.iter().enumerate() {
        let line = buffer.byte_to_line(selection.start());
        let line_start = buffer.line_start(line);
        let line_end = buffer.line_end(line);
        let text = buffer.line(line);
        let newline = line_ending(buffer, line);
        let start = parse_line_start(&text);

        if fences[line] {
            // Code lines never continue a list; keep the quote marker so the line stays inside it.
            let prefix = if start.quotes > 0 {
                &text[..start.quote_end]
            } else {
                ""
            };
            let inserted = format!("{newline}{prefix}");
            changes.replace_for(owner, selection.range(), &inserted);
            let caret = Plan::Inside(selection.start(), inserted.len());
            plans[owner] = Some((caret, caret));
            continue;
        }

        let structural = start.list.is_some() || start.quotes > 0;
        let empty_item =
            selection.is_empty() && structural && text[start.rest_start..].trim().is_empty();

        if empty_item {
            // An empty item ends the list: drop its innermost marker, keep the outer ones.
            let marker = match &start.list {
                Some(list) => list.start,
                None => start.last_quote_start,
            };
            changes.replace_for(owner, line_start + marker..line_end, "");
            let caret = Plan::At(line_start + marker, Bias::Start);
            plans[owner] = Some((caret, caret));
            continue;
        }

        if start
            .list
            .as_ref()
            .is_some_and(|list| list.number.is_some())
        {
            ordered.push(PendingSplit {
                owner,
                line,
                range: selection.range(),
                at: selection.start(),
                text,
                start,
                newline,
            });
            continue;
        }

        let continuation = continuation_text(&text, &start, None);
        let inserted = match continuation.is_empty() {
            true => newline.to_string(),
            false => format!("{newline}{continuation}"),
        };
        changes.replace_for(owner, selection.range(), &inserted);
        let caret = Plan::Inside(selection.start(), inserted.len());
        plans[owner] = Some((caret, caret));
    }

    process_ordered_splits(buffer, &mut changes, &mut plans, &ordered);

    let plans: Vec<(Plan, Plan)> = plans
        .into_iter()
        .enumerate()
        .map(|(index, plan)| {
            plan.unwrap_or_else(|| {
                let caret = Plan::At(
                    selections
                        .get(index)
                        .map_or(0, |selection| selection.start()),
                    Bias::Start,
                );
                (caret, caret)
            })
        })
        .collect();
    finish(buffer, changes, &plans, selections.primary_index())
}

/// One ordered-list item that Enter splits. Its new sibling is numbered after all splits are known.
struct PendingSplit {
    owner: usize,
    line: usize,
    range: std::ops::Range<usize>,
    at: usize,
    text: String,
    start: LineStart,
    newline: &'static str,
}

/// Prefix for the new line: indentation, quote markers, the new list marker and an unchecked box.
///
/// `number` is the already-resolved ordered marker; `None` keeps the original number plus one.
fn continuation_text(text: &str, start: &LineStart, number: Option<u64>) -> String {
    let mut out = String::new();
    out.push_str(&text[..start.quote_end]);
    if let Some(list) = &start.list {
        out.push_str(&text[start.quote_end..list.start]);
        if list.number.is_some() {
            let resolved = number.or_else(|| list.number.and_then(|number| number.checked_add(1)));
            if let Some(resolved) = resolved {
                out.push_str(&resolved.to_string());
                out.push(list.delimiter);
                out.push(' ');
            }
        } else if let Some(bullet) = list.bullet {
            out.push(bullet);
            out.push(' ');
        }
        if list.task.is_some() {
            out.push_str("[ ] ");
        }
    }
    out
}

/// Renumbers once per list after every split, so caret 1 and 2 of a list end up `1..5`, not `1,2,3,3,4`.
///
/// Splits are processed from the first affected item to the end of that list; items before the
/// caret keep their numbers. Nothing scans backward, so splitting the last item of a long list
/// stays proportional to the tail.
fn process_ordered_splits(
    buffer: &Buffer,
    changes: &mut ChangeSet,
    plans: &mut [Option<(Plan, Plan)>],
    splits: &[PendingSplit],
) {
    if splits.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..splits.len()).collect();
    order.sort_by_key(|&index| (splits[index].line, splits[index].at));
    let mut used = vec![false; splits.len()];

    for &first_index in &order {
        if used[first_index] {
            continue;
        }
        let first_line = splits[first_index].line;
        let prototype = &splits[first_index].start;
        let Some(prototype_list) = &prototype.list else {
            continue;
        };
        let run_end = ordered_run_end(buffer, first_line, prototype, prototype_list);
        let mut group: Vec<usize> = Vec::new();
        for &index in &order {
            if used[index] || splits[index].line < first_line || splits[index].line > run_end {
                continue;
            }
            used[index] = true;
            group.push(index);
        }
        renumber_run(buffer, changes, plans, splits, first_line, run_end, &group);
    }
}

/// Last line of the contiguous ordered list run that starts at `line`.
fn ordered_run_end(buffer: &Buffer, line: usize, start: &LineStart, list: &ListMarker) -> usize {
    let mut last = line;
    while last + 1 < buffer.line_count() {
        let text = buffer.line(last + 1);
        let sibling = parse_line_start(&text);
        let is_sibling = sibling.list.as_ref().is_some_and(|sibling_list| {
            sibling.quotes == start.quotes
                && sibling_list.start == list.start
                && sibling_list.delimiter == list.delimiter
                && sibling_list.number.is_some()
        });
        if !is_sibling {
            break;
        }
        last += 1;
    }
    last
}

fn renumber_run(
    buffer: &Buffer,
    changes: &mut ChangeSet,
    plans: &mut [Option<(Plan, Plan)>],
    splits: &[PendingSplit],
    first_line: usize,
    run_end: usize,
    group: &[usize],
) {
    let first_text = buffer.line(first_line);
    let first_start = parse_line_start(&first_text);
    let Some(mut next) = first_start.list.as_ref().and_then(|list| list.number) else {
        return;
    };
    let mut split_position = 0;
    for line in first_line..=run_end {
        let text = buffer.line(line);
        let start = parse_line_start(&text);
        let Some(list) = &start.list else {
            continue;
        };
        if list.number.is_none() {
            continue;
        }
        let line_start = buffer.line_start(line);
        if list.number != Some(next) {
            changes.replace(
                line_start + list.start..line_start + list.token_end,
                &format!("{next}{}", list.delimiter),
            );
        }
        next = next.checked_add(1).unwrap_or(next);
        while split_position < group.len() && splits[group[split_position]].line == line {
            let split = &splits[group[split_position]];
            let continuation = continuation_text(&split.text, &split.start, Some(next));
            let inserted = format!("{}{continuation}", split.newline);
            changes.replace_for(split.owner, split.range.clone(), &inserted);
            let caret = Plan::Inside(split.at, inserted.len());
            plans[split.owner] = Some((caret, caret));
            next = next.checked_add(1).unwrap_or(next);
            split_position += 1;
        }
    }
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
                changes.replace(start..start + INDENT.len(), "");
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
        let bytes = text.as_bytes();
        let start = parse_line_start(&text);
        let at = start.content_start;
        let mut hashes = 0;
        while hashes < 7 && at + hashes < bytes.len() && bytes[at + hashes] == b'#' {
            hashes += 1;
        }
        let mut marker_len = None;
        if (1..=6).contains(&hashes) {
            let mut end = at + hashes;
            while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
                end += 1;
            }
            // A heading needs a space after the hashes unless it is the whole line.
            if end > at + hashes || end == bytes.len() {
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
        buffer.len_bytes()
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

/// A position captured before a line move, keeping whether it sat just past a line terminator.
#[derive(Clone, Copy)]
struct Captured {
    line: usize,
    col: usize,
    past_end: bool,
}

/// Decodes a position before mutating. A selection end at the start of the next line belongs to
/// the end of the previous line, terminator included, so moving that line keeps the selection on
/// the moved block.
fn capture(buffer: &Buffer, pos: usize, selection_end: bool) -> Captured {
    let (line, col) = buffer.byte_to_line_col(pos);
    if selection_end && col == 0 && line > 0 {
        let previous = line - 1;
        Captured {
            line: previous,
            col: buffer.line_len(previous),
            past_end: true,
        }
    } else {
        Captured {
            line,
            col,
            past_end: false,
        }
    }
}

/// Puts a captured position back on its line after the buffer changed.
fn remap_captured(buffer: &Buffer, captured: Captured, line_for: impl Fn(usize) -> usize) -> usize {
    let line = line_for(captured.line);
    if captured.past_end {
        let end = buffer.line_end(line);
        end + region_end(buffer, line).saturating_sub(end)
    } else {
        buffer.line_start(line) + captured.col.min(buffer.line_len(line))
    }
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
    // Decode the old positions before the buffer changes; line lengths in the block may differ.
    let positions: Vec<(Captured, Captured, bool)> = selections
        .iter()
        .map(|selection| {
            let start = capture(buffer, selection.start(), false);
            let end = capture(buffer, selection.end(), selection.end() > selection.start());
            (start, end, selection.reversed())
        })
        .collect();
    let mapping = changes.apply(buffer);
    let items = positions
        .into_iter()
        .map(|(start, end, reversed)| {
            let (anchor, head) = if reversed { (end, start) } else { (start, end) };
            let line_for = |line: usize| permutation.get(&line).copied().unwrap_or(line);
            Selection::new(
                remap_captured(buffer, anchor, line_for),
                remap_captured(buffer, head, line_for),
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
    // Decode the old positions before the buffer grows; the old offsets are not valid after it.
    let positions: Vec<(usize, usize, usize, usize)> = selections
        .iter()
        .map(|selection| {
            let (anchor_line, anchor_col) = buffer.byte_to_line_col(selection.anchor);
            let (head_line, head_col) = buffer.byte_to_line_col(selection.head);
            (anchor_line, anchor_col, head_line, head_col)
        })
        .collect();
    let mapping = changes.apply(buffer);
    let items = positions
        .into_iter()
        .map(|(anchor_line, anchor_col, head_line, head_col)| {
            let map = |line: usize, col: usize| {
                let target = duplicate_target(line, &blocks);
                buffer.line_start(target) + col.min(buffer.line_len(target))
            };
            Selection::new(map(anchor_line, anchor_col), map(head_line, head_col))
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
        assert_eq!(super::continuation_text(text, &start, None), "> 2. ");
    }

    #[test]
    fn continuation_of_a_task_is_unchecked() {
        let text = "  * [x] hecho";
        let start = parse_line_start(text);
        assert_eq!(super::continuation_text(text, &start, None), "  * [ ] ");
    }
}
