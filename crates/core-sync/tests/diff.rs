use core_sync::{DiffLine, diff_lines};

/// A line diff is valid when every numbered line names the same text in its source.
fn assert_consistent(old: &str, new: &str, diff: &core_sync::TextDiff) {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    for hunk in &diff.hunks {
        assert!(hunk.old_start >= 1);
        assert!(hunk.new_start >= 1);
        for line in &hunk.lines {
            if let Some(number) = line.old_line() {
                assert_eq!(
                    old_lines.get(number - 1).copied(),
                    Some(line.text()),
                    "old line {number} does not match the source"
                );
            }
            if let Some(number) = line.new_line() {
                assert_eq!(
                    new_lines.get(number - 1).copied(),
                    Some(line.text()),
                    "new line {number} does not match the source"
                );
            }
        }
    }
}

fn edit_distance(old: &str, new: &str) -> usize {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut previous = vec![0usize; new_lines.len() + 1];
    for left in &old_lines {
        let mut current = vec![0usize; new_lines.len() + 1];
        for (index, right) in new_lines.iter().enumerate() {
            current[index + 1] = if left == right {
                previous[index] + 1
            } else {
                current[index].max(previous[index + 1])
            };
        }
        previous = current;
    }
    let common = previous[new_lines.len()];
    old_lines.len() + new_lines.len() - 2 * common
}

#[test]
fn empty_and_identical_texts_have_no_hunks() {
    let empty = diff_lines("", "", 3);
    assert!(empty.is_empty());
    assert_eq!(empty.added, 0);
    assert_eq!(empty.removed, 0);

    let identical = diff_lines("one\ntwo\nthree\n", "one\ntwo\nthree\n", 3);
    assert!(identical.is_empty());
    assert_eq!(identical.hunks, []);
    assert_eq!(identical.added, 0);
    assert_eq!(identical.removed, 0);
}

#[test]
fn an_added_file_reports_added_lines_from_line_one() {
    let diff = diff_lines("", "one\ntwo\n", 3);
    assert_eq!(diff.added, 2);
    assert_eq!(diff.removed, 0);
    assert_eq!(diff.hunks.len(), 1);
    let hunk = &diff.hunks[0];
    assert_eq!((hunk.old_start, hunk.old_lines), (1, 0));
    assert_eq!((hunk.new_start, hunk.new_lines), (1, 2));
    assert_eq!(
        hunk.lines,
        [
            DiffLine::Added {
                new_line: 1,
                text: "one".to_owned(),
            },
            DiffLine::Added {
                new_line: 2,
                text: "two".to_owned(),
            },
        ]
    );
}

#[test]
fn a_deleted_file_reports_removed_lines_from_line_one() {
    let diff = diff_lines("one\ntwo\n", "", 3);
    assert_eq!(diff.added, 0);
    assert_eq!(diff.removed, 2);
    let hunk = &diff.hunks[0];
    assert_eq!((hunk.old_start, hunk.old_lines), (1, 2));
    assert_eq!((hunk.new_start, hunk.new_lines), (1, 0));
    assert!(matches!(
        hunk.lines[1],
        DiffLine::Removed {
            old_line: 2,
            ref text,
        } if text == "two"
    ));
}

#[test]
fn a_replacement_lists_removed_lines_before_added_lines() {
    let diff = diff_lines("one\ntwo\nthree\n", "one\nTWO\nthree\n", 1);
    assert_eq!(diff.added, 1);
    assert_eq!(diff.removed, 1);
    let hunk = &diff.hunks[0];
    assert_eq!(
        hunk.lines,
        [
            DiffLine::Context {
                old_line: 1,
                new_line: 1,
                text: "one".to_owned(),
            },
            DiffLine::Removed {
                old_line: 2,
                text: "two".to_owned(),
            },
            DiffLine::Added {
                new_line: 2,
                text: "TWO".to_owned(),
            },
            DiffLine::Context {
                old_line: 3,
                new_line: 3,
                text: "three".to_owned(),
            },
        ]
    );
    assert_consistent("one\ntwo\nthree\n", "one\nTWO\nthree\n", &diff);
}

#[test]
fn separated_changes_become_separate_hunks_with_their_own_context() {
    let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    let new = "1\nTWO\n3\n4\n5\n6\n7\nEIGHT\n9\n";
    let diff = diff_lines(old, new, 1);
    assert_eq!(diff.hunks.len(), 2);
    assert_eq!((diff.hunks[0].old_start, diff.hunks[0].new_start), (1, 1));
    assert_eq!((diff.hunks[1].old_start, diff.hunks[1].new_start), (7, 7));
    assert_eq!(diff.hunks[0].lines.len(), 4);
    assert_eq!(diff.hunks[1].lines.len(), 4);
    assert_consistent(old, new, &diff);
}

#[test]
fn nearby_changes_share_one_hunk() {
    let old = "1\n2\n3\n4\n5\n";
    let new = "1\nTWO\n3\nFOUR\n5\n";
    let diff = diff_lines(old, new, 1);
    assert_eq!(diff.hunks.len(), 1, "one context line joins the changes");
    assert_consistent(old, new, &diff);

    let diff = diff_lines(old, new, 0);
    assert_eq!(diff.hunks.len(), 2, "without context the changes are apart");
}

#[test]
fn zero_context_shows_only_the_changed_lines() {
    let diff = diff_lines("one\ntwo\n", "one\nTWO\n", 0);
    assert_eq!(diff.hunks.len(), 1);
    assert_eq!((diff.hunks[0].old_start, diff.hunks[0].new_start), (2, 2));
    assert_eq!(
        diff.hunks[0].lines,
        [
            DiffLine::Removed {
                old_line: 2,
                text: "two".to_owned(),
            },
            DiffLine::Added {
                new_line: 2,
                text: "TWO".to_owned(),
            },
        ]
    );
}

#[test]
fn an_insertion_at_the_start_keeps_the_next_old_line_as_its_start() {
    let diff = diff_lines("one\n", "zero\none\n", 0);
    assert_eq!(diff.hunks.len(), 1);
    let hunk = &diff.hunks[0];
    assert_eq!((hunk.old_start, hunk.old_lines), (1, 0));
    assert_eq!((hunk.new_start, hunk.new_lines), (1, 1));
    assert_eq!(
        hunk.lines,
        [DiffLine::Added {
            new_line: 1,
            text: "zero".to_owned(),
        }]
    );
}

#[test]
fn an_insertion_at_the_end_starts_after_the_last_old_line() {
    let diff = diff_lines("one\n", "one\ntwo\n", 0);
    let hunk = &diff.hunks[0];
    assert_eq!((hunk.old_start, hunk.old_lines), (2, 0));
    assert_eq!((hunk.new_start, hunk.new_lines), (2, 1));
}

#[test]
fn crlf_and_lf_compare_as_the_same_lines() {
    let diff = diff_lines("one\r\ntwo\r\n", "one\ntwo\n", 3);
    assert!(diff.is_empty());
    assert_eq!(diff.added, 0);
    assert_eq!(diff.removed, 0);

    let changed = diff_lines("one\r\ntwo\r\n", "one\r\nTWO\r\n", 1);
    assert_eq!(changed.added, 1);
    assert_eq!(changed.removed, 1);
    assert_eq!(changed.hunks[0].lines[1].text(), "two");
    assert_eq!(changed.hunks[0].lines[2].text(), "TWO");
}

#[test]
fn multi_byte_utf8_lines_never_split_a_character() {
    let old = "café\n日本語\n🙂\n";
    let new = "café\n日本語です\n🙂\n";
    let diff = diff_lines(old, new, 1);
    assert_eq!(diff.added, 1);
    assert_eq!(diff.removed, 1);
    assert_eq!(diff.hunks[0].lines[1].text(), "日本語");
    assert_eq!(diff.hunks[0].lines[2].text(), "日本語です");
    assert_consistent(old, new, &diff);
}

#[test]
fn a_missing_final_newline_is_not_a_change() {
    let diff = diff_lines("one\ntwo", "one\ntwo\n", 3);
    assert!(diff.is_empty());
}

#[test]
fn empty_lines_count_as_lines() {
    let old = "a\n\nb\n";
    let new = "a\n\n\nb\n";
    let diff = diff_lines(old, new, 1);
    assert_eq!(diff.added, 1);
    assert_eq!(diff.removed, 0);
    assert_eq!(diff.hunks[0].lines[1].text(), "");
    assert_consistent(old, new, &diff);
}

#[test]
fn a_long_unchanged_text_ignores_the_context_beyond_its_ends() {
    let old = "a\nb\nc\n";
    let new = "A\nb\nc\n";
    let diff = diff_lines(old, new, 100);
    assert_eq!(diff.hunks.len(), 1);
    assert_eq!(diff.hunks[0].lines.len(), 4);
    assert_consistent(old, new, &diff);
}

#[test]
fn the_diff_is_a_shortest_edit_script() {
    let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
    let new = "a\nc\nb\nd\nf\nF\ng\nh\nj\ni\n";
    let diff = diff_lines(old, new, 100);
    assert_eq!(diff.added + diff.removed, edit_distance(old, new));
    assert_consistent(old, new, &diff);
}

#[test]
fn random_texts_agree_with_an_lcs_edit_distance() {
    let alphabet = ["a", "b", "c", "d", "e"];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    for _ in 0..300 {
        let old_len = (next() % 10) as usize;
        let new_len = (next() % 10) as usize;
        let mut old = String::new();
        let mut new = String::new();
        for _ in 0..old_len {
            old.push_str(alphabet[(next() % alphabet.len() as u64) as usize]);
            old.push('\n');
        }
        for _ in 0..new_len {
            new.push_str(alphabet[(next() % alphabet.len() as u64) as usize]);
            new.push('\n');
        }

        let diff = diff_lines(&old, &new, 2);
        assert_eq!(
            diff.added + diff.removed,
            edit_distance(&old, &new),
            "old={old:?} new={new:?}"
        );
        assert_consistent(&old, &new, &diff);
    }
}

#[test]
fn a_large_fully_changed_text_does_not_panic() {
    let old: String = (0..400).map(|line| format!("old-{line}\n")).collect();
    let new: String = (0..400).map(|line| format!("new-{line}\n")).collect();
    let diff = diff_lines(&old, &new, 3);
    assert_eq!(diff.added, 400);
    assert_eq!(diff.removed, 400);
    assert_eq!(diff.hunks.len(), 1);
    assert_consistent(&old, &new, &diff);
}
