use std::collections::{BTreeSet, HashMap};

use crate::Buffer;
use crate::change::{Bias, ChangeSet, Plan};
use crate::command::{Outcome, finish};
use crate::selection::{Selection, Selections};
use crate::text::{Fence, LineStart, classify_fence, parse_line_start};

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
        // Outside a fence, only marker-like lines can change the state. Inside one, every line
        // must be checked: a line that drops the blockquote depth ends the fence even when it
        // looks like ordinary prose.
        if !state.is_inside() && !fence_candidate(slice) {
            mask.push(false);
            continue;
        }
        let text = slice.to_string();
        let (fence, next) = classify_fence(&text, state);
        // The current line is code only if the classifier says so; a line that drops the
        // blockquote ends the fence before itself.
        mask.push(fence.in_code);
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

    let (runs, marker) = process_ordered_splits(buffer, &mut changes, &mut plans, &ordered);
    let marker = if ordered.len() == selections.len() && runs == 1 {
        marker
    } else {
        None
    };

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
    let mut outcome = finish(buffer, changes, &plans, selections.primary_index())?;
    outcome.marker = marker;
    Some(outcome)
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

/// The structural prefix of a line, parsed from a rope slice without allocating.
struct OrderedPrefix {
    quotes: usize,
    /// Byte offset of the list marker.
    indent: usize,
    /// Byte offset just past the number and delimiter.
    token_end: usize,
    number: Option<u64>,
    delimiter: char,
    /// Byte offset after the quote markers and before the list indentation.
    content_start: usize,
    /// The line starts with a backtick or tilde after its prefix, so it may be a fence marker.
    starts_fence: bool,
}

fn parse_ordered_prefix(slice: ropey::RopeSlice<'_>) -> OrderedPrefix {
    if let Some(chunk) = slice.chunks().next() {
        let bytes = chunk.as_bytes();
        if bytes.len() >= slice.len_bytes() {
            return parse_ordered_prefix_bytes(&bytes[..slice.len_bytes()]);
        }
    }
    parse_ordered_prefix_chars(slice)
}

fn parse_ordered_prefix_bytes(bytes: &[u8]) -> OrderedPrefix {
    let len = bytes.len();
    let mut at = 0;
    while at < len && matches!(bytes[at], b' ' | b'\t') {
        at += 1;
    }
    let mut quotes = 0;
    let mut quote_end = at;
    loop {
        let mut probe = quote_end;
        while probe < len && matches!(bytes[probe], b' ' | b'\t') {
            probe += 1;
        }
        if probe < len && bytes[probe] == b'>' {
            quotes += 1;
            quote_end = probe + 1;
            if quote_end < len && matches!(bytes[quote_end], b' ' | b'\t') {
                quote_end += 1;
            }
        } else {
            break;
        }
    }
    let content_start = quote_end;
    let mut indent = content_start;
    while indent < len && matches!(bytes[indent], b' ' | b'\t') {
        indent += 1;
    }
    let mut digits = 0;
    while indent + digits < len && bytes[indent + digits].is_ascii_digit() {
        digits += 1;
    }
    let mut number = None;
    let mut delimiter = ' ';
    let mut token_end = indent;
    if (1..=9).contains(&digits)
        && indent + digits < len
        && matches!(bytes[indent + digits], b'.' | b')')
    {
        let after = indent + digits + 1;
        if after < len && matches!(bytes[after], b' ' | b'\t') {
            let mut value = 0u64;
            for byte in &bytes[indent..indent + digits] {
                value = value * 10 + u64::from(byte - b'0');
            }
            number = Some(value);
            delimiter = char::from(bytes[indent + digits]);
            token_end = after;
        }
    }
    OrderedPrefix {
        quotes,
        indent,
        token_end,
        number,
        delimiter,
        content_start,
        starts_fence: matches!(bytes.get(indent), Some(b'`' | b'~')),
    }
}

fn parse_ordered_prefix_chars(slice: ropey::RopeSlice<'_>) -> OrderedPrefix {
    let chars = slice.len_chars();
    let mut at = 0;
    while at < chars && matches!(slice.char(at), ' ' | '\t') {
        at += 1;
    }
    let mut quotes = 0;
    let mut quote_end = at;
    loop {
        let mut probe = quote_end;
        while probe < chars && matches!(slice.char(probe), ' ' | '\t') {
            probe += 1;
        }
        if probe < chars && slice.char(probe) == '>' {
            quotes += 1;
            quote_end = probe + 1;
            if quote_end < chars && matches!(slice.char(quote_end), ' ' | '\t') {
                quote_end += 1;
            }
        } else {
            break;
        }
    }
    let content_start = quote_end;
    let mut indent = content_start;
    while indent < chars && matches!(slice.char(indent), ' ' | '\t') {
        indent += 1;
    }
    let mut digits = 0;
    while indent + digits < chars && slice.char(indent + digits).is_ascii_digit() {
        digits += 1;
    }
    let mut number = None;
    let mut delimiter = ' ';
    let mut token_end = indent;
    if (1..=9).contains(&digits)
        && indent + digits < chars
        && matches!(slice.char(indent + digits), '.' | ')')
    {
        let after = indent + digits + 1;
        if after < chars && matches!(slice.char(after), ' ' | '\t') {
            let mut value = 0u64;
            for index in 0..digits {
                value =
                    value * 10 + u64::from(slice.char(indent + index).to_digit(10).unwrap_or(0));
            }
            number = Some(value);
            delimiter = slice.char(indent + digits);
            token_end = after;
        }
    }
    OrderedPrefix {
        quotes,
        indent,
        token_end,
        number,
        delimiter,
        content_start,
        starts_fence: indent < chars && matches!(slice.char(indent), '`' | '~'),
    }
}

/// Largest ordered marker CommonMark accepts (nine digits).
const MAX_ORDERED: u64 = 999_999_999;

/// One change inside a list run, in bytes relative to the run's first line.
enum RunEdit {
    Number {
        start: usize,
        end: usize,
        value: u64,
        delimiter: char,
    },
    Insert {
        owner: usize,
        at: usize,
        end: usize,
        text: String,
    },
}

/// Renumbers once per list after every split.
///
/// The scan walks the parent items of the list, skipping nested blocks and blank lines, and
/// assigns both existing items and new items from one sequence. A run is applied as one edit of
/// the whole list region, so splitting the head of a 12.5k-line list does not create 12.5k
/// changes. A marker never grows past nine digits.
fn process_ordered_splits(
    buffer: &Buffer,
    changes: &mut ChangeSet,
    plans: &mut [Option<(Plan, Plan)>],
    splits: &[PendingSplit],
) -> (usize, Option<crate::change::MarkerEdit>) {
    if splits.is_empty() {
        return (0, None);
    }
    let mut order: Vec<usize> = (0..splits.len()).collect();
    order.sort_by_key(|&index| (splits[index].line, splits[index].at));
    let mut used = vec![false; splits.len()];
    let mut runs = 0usize;
    let mut first_marker = None;

    for &first_index in &order {
        if used[first_index] {
            continue;
        }
        let first_line = splits[first_index].line;
        let prototype = &splits[first_index].start;
        let Some(prototype_list) = &prototype.list else {
            continue;
        };
        let Some(mut next) = prototype_list.number else {
            continue;
        };
        let quotes = prototype.quotes;
        let indent = prototype_list.start;
        let delimiter = prototype_list.delimiter;
        let content_column = prototype_list.token_end + 1;
        let mut cursor = order
            .iter()
            .position(|&index| index == first_index)
            .unwrap_or(0);
        let mut line = first_line;
        let mut line_start = buffer.line_start(first_line);
        let region_start = line_start;
        let mut last_line = first_line;
        let mut fence = Fence::default();
        let mut edits: Vec<RunEdit> =
            Vec::with_capacity(buffer.line_count().saturating_sub(first_line));
        let mut ordered_ok = true;
        let mut run_splits: Vec<usize> = Vec::new();
        let mut widened: Vec<(usize, usize)> = Vec::new();
        runs += 1;

        while line < buffer.line_count() {
            while cursor < order.len() && used[order[cursor]] {
                cursor += 1;
            }
            let slice = buffer.line_slice(line);
            let prefix = parse_ordered_prefix(slice);
            if fence.is_inside() || prefix.starts_fence {
                let text = slice.to_string();
                let (fence_line, after) = classify_fence(&text, fence);
                if fence.is_inside() {
                    fence = after;
                    if fence_line.in_code {
                        line_start += slice.len_bytes();
                        line += 1;
                        continue;
                    }
                    // The quote depth dropped: this line is not code and falls through.
                } else if fence_line.is_fence {
                    let nested = prefix.quotes > quotes
                        || (prefix.quotes == quotes && prefix.content_start >= content_column);
                    if !nested {
                        // A top-level fence is a new block; the list run ends here.
                        break;
                    }
                    fence = after;
                    line_start += slice.len_bytes();
                    line += 1;
                    continue;
                }
            }

            if line != first_line {
                let sibling = prefix.quotes == quotes
                    && prefix.number.is_some()
                    && prefix.indent == indent
                    && prefix.delimiter == delimiter;
                if !sibling {
                    let blank = slice.chars().all(char::is_whitespace);
                    let nested = prefix.quotes > quotes
                        || (prefix.quotes == quotes && prefix.content_start >= content_column);
                    if blank || nested {
                        line_start += slice.len_bytes();
                        line += 1;
                        continue;
                    }
                    break;
                }
            }

            let Some(number) = prefix.number else {
                break;
            };
            if next > MAX_ORDERED {
                // Never emit a ten-digit marker: give the new items the largest valid number,
                // then leave the rest of the list as it is.
                let mut capped = MAX_ORDERED;
                process_run_line(
                    splits,
                    &mut used,
                    &order,
                    &mut cursor,
                    line,
                    line_start,
                    region_start,
                    &prefix,
                    &mut capped,
                    &mut edits,
                    &mut ordered_ok,
                    &mut run_splits,
                );
                last_line = line;
                break;
            }
            if number != next {
                let old_width = decimal_digits(number);
                let new_width = decimal_digits(next);
                if old_width != new_width {
                    widened.push((line, prefix.indent + new_width + 1));
                }
                edits.push(RunEdit::Number {
                    start: line_start - region_start + prefix.indent,
                    end: line_start - region_start + prefix.token_end,
                    value: next,
                    delimiter: prefix.delimiter,
                });
            }
            next = next.checked_add(1).unwrap_or(MAX_ORDERED + 1);
            process_run_line(
                splits,
                &mut used,
                &order,
                &mut cursor,
                line,
                line_start,
                region_start,
                &prefix,
                &mut next,
                &mut edits,
                &mut ordered_ok,
                &mut run_splits,
            );
            last_line = line;
            line_start += slice.len_bytes();
            line += 1;
        }

        let region = region_start..region_end(buffer, last_line);
        // A split in a nested list shares the region but is handled as its own run; keep this run
        // as per-line changes so the two never overlap.
        let nested_split = splits.iter().enumerate().any(|(index, split)| {
            !used[index] && split.line > first_line && split.line <= last_line
        });
        if ordered_ok && !nested_split && !changes.has_edit_in(&region) {
            apply_run_as_one(buffer, changes, plans, region, &edits);
        } else {
            apply_run_per_line(changes, plans, region_start, &edits);
        }
        if runs == 1 {
            first_marker = Some(marker_edit(
                buffer,
                splits,
                &run_splits,
                &widened,
                first_line,
                last_line,
            ));
        } else {
            first_marker = None;
        }
    }
    (runs, first_marker)
}

/// Describes a marker-only run edit for the decoration cache.
fn decimal_digits(mut value: u64) -> usize {
    let mut digits = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

fn marker_edit(
    buffer: &Buffer,
    splits: &[PendingSplit],
    run_splits: &[usize],
    widened: &[(usize, usize)],
    first_line: usize,
    run_end: usize,
) -> crate::change::MarkerEdit {
    let mut inserted = Vec::with_capacity(run_splits.len());
    let mut changed = Vec::new();
    let mut extra = 0usize;
    let mut current = None;
    let mut on_line = 0usize;
    for &index in run_splits {
        let split = &splits[index];
        if current != Some(split.line) {
            if current.is_some() {
                extra += on_line;
                on_line = 0;
            }
            current = Some(split.line);
        }
        let new_line = split.line + extra;
        inserted.push(new_line + 1 + on_line);
        if (!split.range.is_empty() || split.at != buffer.line_end(split.line))
            && !changed.contains(&new_line)
        {
            changed.push(new_line);
        }
        on_line += 1;
    }
    let widened = widened
        .iter()
        .map(|&(line, token_end)| {
            let extra = run_splits
                .iter()
                .filter(|&&index| splits[index].line < line)
                .count();
            (line + extra, token_end)
        })
        .collect();
    crate::change::MarkerEdit {
        first_line,
        last_line: run_end + run_splits.len(),
        inserted,
        changed,
        widened,
    }
}

/// Handles the new items on one list line, appending their insert edits.
#[allow(clippy::too_many_arguments)]
fn process_run_line(
    splits: &[PendingSplit],
    used: &mut [bool],
    order: &[usize],
    cursor: &mut usize,
    line: usize,
    line_start: usize,
    region_start: usize,
    prefix: &OrderedPrefix,
    next: &mut u64,
    edits: &mut Vec<RunEdit>,
    ordered_ok: &mut bool,
    run_splits: &mut Vec<usize>,
) {
    while *cursor < order.len() {
        let index = order[*cursor];
        if splits[index].line != line {
            break;
        }
        if used[index] {
            *cursor += 1;
            continue;
        }
        let split = &splits[index];
        let assigned = (*next).min(MAX_ORDERED);
        let continuation = continuation_text(&split.text, &split.start, Some(assigned));
        let text = format!("{}{continuation}", split.newline);
        if split.at < line_start + prefix.token_end || !split.range.is_empty() {
            *ordered_ok = false;
        }
        edits.push(RunEdit::Insert {
            owner: split.owner,
            at: split.at - region_start,
            end: split.range.end - region_start,
            text,
        });
        used[index] = true;
        run_splits.push(index);
        *next = next.checked_add(1).unwrap_or(MAX_ORDERED + 1);
        *cursor += 1;
    }
}

/// Rewrites the whole list region once, writing new numbers and new items into one string.
fn apply_run_as_one(
    buffer: &Buffer,
    changes: &mut ChangeSet,
    plans: &mut [Option<(Plan, Plan)>],
    region: std::ops::Range<usize>,
    edits: &[RunEdit],
) {
    let original = buffer.slice(region.clone());
    let extra = edits
        .iter()
        .map(|edit| match edit {
            RunEdit::Insert { text, .. } => text.len(),
            RunEdit::Number { .. } => 0,
        })
        .sum::<usize>();
    let mut new_text = String::with_capacity(original.len() + extra);
    let mut cursor = 0;
    let mut previous = 0;
    let mut ordered = true;
    for edit in edits {
        let start = match edit {
            RunEdit::Number { start, .. } | RunEdit::Insert { at: start, .. } => *start,
        };
        if let RunEdit::Insert { at, end, .. } = edit
            && at != end
        {
            ordered = false;
            break;
        }
        if start < previous {
            ordered = false;
            break;
        }
        previous = start;
        match edit {
            RunEdit::Number {
                start,
                end,
                value,
                delimiter,
            } => {
                new_text.push_str(&original[cursor..*start]);
                push_number(&mut new_text, *value, *delimiter);
                cursor = *end;
            }
            RunEdit::Insert {
                owner, at, text, ..
            } => {
                new_text.push_str(&original[cursor..*at]);
                new_text.push_str(text);
                let caret = Plan::Inside(region.start, new_text.len());
                plans[*owner] = Some((caret, caret));
                cursor = *at;
            }
        }
    }
    if !ordered {
        apply_run_per_line(changes, plans, region.start, edits);
        return;
    }
    new_text.push_str(&original[cursor..]);
    changes.replace_owned(region, new_text);
}

/// Appends an ordered marker without going through formatting machinery.
fn push_number(out: &mut String, mut value: u64, delimiter: char) {
    let mut digits = [0u8; 20];
    let mut len = 0;
    loop {
        digits[digits.len() - 1 - len] = b'0' + (value % 10) as u8;
        value /= 10;
        len += 1;
        if value == 0 {
            break;
        }
    }
    let start = digits.len() - len;
    out.push_str(std::str::from_utf8(&digits[start..]).expect("digits are ASCII"));
    out.push(delimiter);
}

/// Fallback for runs that overlap another edit or have a caret inside a marker.
fn apply_run_per_line(
    changes: &mut ChangeSet,
    plans: &mut [Option<(Plan, Plan)>],
    region_start: usize,
    edits: &[RunEdit],
) {
    for edit in edits {
        match edit {
            RunEdit::Number {
                start,
                end,
                value,
                delimiter,
            } => {
                changes.replace_owned(
                    region_start + start..region_start + end,
                    format!("{value}{delimiter}"),
                );
            }
            RunEdit::Insert {
                owner,
                at,
                end,
                text,
            } => {
                let caret = Plan::Inside(region_start + at, text.len());
                plans[*owner] = Some((caret, caret));
                changes.replace_for(*owner, region_start + at..region_start + end, text);
            }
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
        marker: None,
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
        marker: None,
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
