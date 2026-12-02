//! Lossless reconciliation of the append-only study logs.
//!
//! `.app/study/reviews.jsonl` and `.app/study/exams.jsonl` are append-only: a review adds one
//! line, editing an exam appends a new line for its id, and removing one appends a deletion line.
//! A note merge is wrong for them, because two devices appending different lines must keep both.
//! [`merge_jsonl`] unions the lines of two versions and drops only lines that are byte for byte
//! the same, which is a retry of one event.
//!
//! Lines keep the bytes they were read with, including fields this version does not know and
//! lines that are not valid JSON, so a sync never loses history. Line endings are normalized:
//! `\r\n` and `\n` both end a line, and the merged log uses `\n`. Blank lines are not events and
//! are not written back.
//!
//! The merge is commutative and idempotent. Past lines stay in their recorded order; the lines
//! two devices appended concurrently are ordered deterministically, so both devices write the
//! same bytes and a later sync does not flip the order back and forth. Merging a log with the
//! merge of that log and another version returns the merged log unchanged.

use std::collections::{BTreeMap, BTreeSet};

use core_vault::VaultPath;

/// Review history, one JSON object per line.
pub const REVIEWS_LOG_PATH: &str = ".app/study/reviews.jsonl";

/// Exam definitions and edits, one JSON object per line.
pub const EXAMS_LOG_PATH: &str = ".app/study/exams.jsonl";

/// Whether `path` is one of the append-only study logs.
///
/// The comparison ignores ASCII case, like the reserved-folder rules, so a vault on a
/// case-insensitive file system still recognises its log.
///
/// ```
/// use core_sync::{REVIEWS_LOG_PATH, is_study_log};
/// use core_vault::VaultPath;
///
/// assert!(is_study_log(&VaultPath::new(REVIEWS_LOG_PATH).unwrap()));
/// assert!(!is_study_log(&VaultPath::new("notes/reviews.jsonl").unwrap()));
/// ```
pub fn is_study_log(path: &VaultPath) -> bool {
    let raw = path.as_str();
    [REVIEWS_LOG_PATH, EXAMS_LOG_PATH]
        .iter()
        .any(|known| raw.eq_ignore_ascii_case(known))
}

/// Merges two versions of an append-only JSONL log without dropping an event.
///
/// The result holds every distinct line of both inputs once, each followed by `\n`; it is empty
/// when both inputs hold no non-blank line. A line that does not parse is kept as it was: this
/// function never parses JSON, so unknown fields and malformed lines survive. Two lines are the
/// same event only when their bytes match after line-ending normalization, which is the identity
/// a retry needs and the only one that does not also merge two distinct exam edits that share an
/// id.
///
/// ```
/// use core_sync::merge_jsonl;
///
/// let laptop = b"{\"id\":\"a\"}\n{\"id\":\"laptop\"}\n";
/// let phone = b"{\"id\":\"a\"}\n{\"id\":\"phone\"}\n";
/// let merged = merge_jsonl(laptop, phone);
///
/// let text = String::from_utf8(merged).unwrap();
/// assert_eq!(text.lines().count(), 3);
/// assert!(text.contains("\"laptop\""));
/// assert!(text.contains("\"phone\""));
/// ```
pub fn merge_jsonl(ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    let ours = split_lines(ours);
    let theirs = split_lines(theirs);
    let merged = merge_lines(&ours, &theirs);

    let mut text = Vec::new();
    for line in merged {
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    text
}

/// Splits a log into lines without their terminators, skipping a byte-order mark and blank lines.
fn split_lines(text: &[u8]) -> Vec<&[u8]> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut lines = Vec::new();
    for raw in text.split(|byte| *byte == b'\n') {
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        if line.iter().all(|byte| byte.is_ascii_whitespace()) {
            continue;
        }
        lines.push(line);
    }
    lines
}

/// Unions two deduplicated line sequences in an order both sides compute identically.
///
/// Each input's order is kept wherever the two do not disagree. A line that comes before another
/// in either input keeps that precedence; lines with no precedence between them are taken in
/// byte order. A cycle, which only a rewritten log with conflicting orders can create, is broken
/// at the byte-wise smallest remaining line.
fn merge_lines<'a>(ours: &[&'a [u8]], theirs: &[&'a [u8]]) -> Vec<&'a [u8]> {
    let ours = unique_lines(ours);
    let theirs = unique_lines(theirs);

    let mut nodes: Vec<&'a [u8]> = Vec::new();
    let mut node_of: BTreeMap<&'a [u8], usize> = BTreeMap::new();
    for &line in ours.iter().chain(theirs.iter()) {
        if !node_of.contains_key(line) {
            node_of.insert(line, nodes.len());
            nodes.push(line);
        }
    }

    let mut successors: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nodes.len()];
    let mut indegree = vec![0usize; nodes.len()];
    for sequence in [&ours, &theirs] {
        for pair in sequence.windows(2) {
            let from = node_of[pair[0]];
            let to = node_of[pair[1]];
            if from != to && successors[from].insert(to) {
                indegree[to] += 1;
            }
        }
    }

    let mut available: BTreeSet<&[u8]> = BTreeSet::new();
    for (index, degree) in indegree.iter().enumerate() {
        if *degree == 0 {
            available.insert(nodes[index]);
        }
    }
    let mut unprocessed: BTreeSet<&[u8]> = nodes.iter().copied().collect();
    let mut processed = vec![false; nodes.len()];
    let mut merged = Vec::with_capacity(nodes.len());

    while !unprocessed.is_empty() {
        let next = match available.pop_first() {
            Some(line) => line,
            None => {
                // Every remaining line waits on another; break the cycle deterministically.
                *unprocessed
                    .first()
                    .expect("the loop runs only while lines remain")
            }
        };
        if !unprocessed.remove(&next) {
            continue;
        }

        let index = node_of[&next];
        processed[index] = true;
        merged.push(next);

        for &successor in &successors[index] {
            if processed[successor] {
                continue;
            }
            indegree[successor] = indegree[successor].saturating_sub(1);
            if indegree[successor] == 0 {
                available.insert(nodes[successor]);
            }
        }
    }

    merged
}

fn unique_lines<'a>(lines: &[&'a [u8]]) -> Vec<&'a [u8]> {
    let mut seen: BTreeSet<&[u8]> = BTreeSet::new();
    let mut unique = Vec::new();
    for &line in lines {
        if seen.insert(line) {
            unique.push(line);
        }
    }
    unique
}
