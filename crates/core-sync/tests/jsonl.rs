use core_sync::{EXAMS_LOG_PATH, REVIEWS_LOG_PATH, is_study_log, merge_jsonl};
use core_vault::VaultPath;

fn merge(ours: &str, theirs: &str) -> String {
    String::from_utf8(merge_jsonl(ours.as_bytes(), theirs.as_bytes()))
        .expect("the test input is UTF-8")
}

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

#[test]
fn concurrent_appends_keep_both_devices_events() {
    let base = "{\"id\":\"base\"}\n";
    let ours = format!("{base}{{\"id\":\"laptop\"}}\n");
    let theirs = format!("{base}{{\"id\":\"phone\"}}\n");

    let merged = merge(&ours, &theirs);
    assert_eq!(
        lines(&merged),
        [
            "{\"id\":\"base\"}",
            "{\"id\":\"laptop\"}",
            "{\"id\":\"phone\"}"
        ]
    );
    assert!(merged.ends_with('\n'));
}

#[test]
fn a_retried_line_is_kept_once() {
    let ours = "{\"id\":\"a\"}\n{\"id\":\"b\"}\n";
    let theirs = "{\"id\":\"a\"}\n{\"id\":\"b\"}\n";
    assert_eq!(merge(ours, theirs), ours);

    let with_retry = "{\"id\":\"a\"}\n{\"id\":\"b\"}\n{\"id\":\"a\"}\n";
    assert_eq!(merge(with_retry, theirs), ours);
}

#[test]
fn malformed_and_unknown_lines_survive_untouched() {
    let ours = "{\"id\":\"a\"}\n{\"future\":42,\"id\":\"b\"}\n";
    let theirs = "not json at all\n{\"id\":\"a\"}\n";
    let merged = merge(ours, theirs);

    assert!(merged.contains("not json at all"));
    assert!(merged.contains("{\"future\":42,\"id\":\"b\"}"));
    assert_eq!(lines(&merged).len(), 3);
}

#[test]
fn crlf_and_lf_copies_of_a_line_are_one_event() {
    let ours = "{\"id\":\"a\"}\r\n{\"id\":\"b\"}\r\n";
    let theirs = "{\"id\":\"a\"}\n{\"id\":\"c\"}\n";
    let merged = merge(ours, theirs);

    assert!(!merged.contains('\r'));
    assert_eq!(
        lines(&merged),
        ["{\"id\":\"a\"}", "{\"id\":\"b\"}", "{\"id\":\"c\"}"]
    );
}

#[test]
fn a_byte_order_mark_is_metadata_and_not_an_event() {
    let ours = "\u{feff}{\"id\":\"a\"}\n";
    let theirs = "{\"id\":\"a\"}\n{\"id\":\"b\"}\n";
    assert_eq!(
        lines(&merge(ours, theirs)),
        ["{\"id\":\"a\"}", "{\"id\":\"b\"}"]
    );
}

#[test]
fn blank_lines_are_not_events() {
    let ours = "\n{\"id\":\"a\"}\n\n";
    let theirs = "  \r\n{\"id\":\"b\"}\n";
    assert_eq!(
        lines(&merge(ours, theirs)),
        ["{\"id\":\"a\"}", "{\"id\":\"b\"}"]
    );
}

#[test]
fn empty_and_missing_final_newlines_are_handled() {
    assert_eq!(merge("", ""), "");
    assert_eq!(merge("\n\n", ""), "");
    assert_eq!(
        merge("{\"id\":\"a\"}", ""),
        "{\"id\":\"a\"}\n",
        "the merged log ends with a newline"
    );
    assert_eq!(
        merge("{\"id\":\"a\"}", "{\"id\":\"a\"}"),
        "{\"id\":\"a\"}\n"
    );
}

#[test]
fn a_single_side_keeps_its_order() {
    let ours = "c\na\nb\n";
    assert_eq!(merge(ours, ""), ours);
    assert_eq!(merge("", ours), ours);
}

#[test]
fn merging_is_commutative() {
    let ours = "{\"id\":\"a\"}\n{\"id\":\"z\"}\n{\"id\":\"m\"}\n";
    let theirs = "{\"id\":\"a\"}\n{\"id\":\"y\"}\n{\"id\":\"m\"}\n";
    assert_eq!(merge(ours, theirs), merge(theirs, ours));
}

#[test]
fn merging_is_idempotent_and_absorbing() {
    let ours = "{\"id\":\"a\"}\n{\"id\":\"z\"}\n";
    let theirs = "{\"id\":\"a\"}\n{\"id\":\"y\"}\n";

    assert_eq!(merge(ours, ours), ours);
    let merged = merge(ours, theirs);
    assert_eq!(merge(&merged, &merged), merged);
    assert_eq!(merge(&merged, ours), merged);
    assert_eq!(merge(&merged, theirs), merged);
}

#[test]
fn our_shared_history_keeps_its_order_while_new_lines_are_deterministic() {
    let ours = "one\ntwo\nthree\n";
    let theirs = "one\ntwo\nfour\n";
    let first = merge(ours, theirs);
    let second = merge(theirs, ours);

    assert_eq!(first, second);
    let merged = lines(&first);
    assert_eq!(merged.len(), 4);
    assert_eq!(
        &merged[..2],
        ["one", "two"],
        "shared history keeps its order"
    );
    assert!(merged.contains(&"three"));
    assert!(merged.contains(&"four"));
}

#[test]
fn conflicting_orders_keep_every_line_and_stay_stable() {
    // A rewritten log can hold two lines in opposite orders. The cycle must not drop either line
    // or make the merge depend on which side is read first.
    let ours = "b\na\n";
    let theirs = "a\nb\n";
    let merged = merge(ours, theirs);
    assert_eq!(lines(&merged).len(), 2);
    assert_eq!(merge(theirs, ours), merged);
    assert_eq!(merge(&merged, ours), merged);
    assert_eq!(merge(ours, &merged), merged);
}

#[test]
fn random_logs_are_commutative_and_absorb_their_own_merge() {
    let alphabet = ["a", "b", "c", "d"];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    for _ in 0..500 {
        let mut ours = String::new();
        let mut theirs = String::new();
        for _ in 0..(next() % 6) {
            ours.push_str(alphabet[(next() % alphabet.len() as u64) as usize]);
            ours.push('\n');
        }
        for _ in 0..(next() % 6) {
            theirs.push_str(alphabet[(next() % alphabet.len() as u64) as usize]);
            theirs.push('\n');
        }

        let merged = merge(&ours, &theirs);
        assert_eq!(merged, merge(&theirs, &ours), "merge is commutative");
        assert_eq!(merged, merge(&merged, &ours), "a merge absorbs ours");
        assert_eq!(merged, merge(&ours, &merged), "a merge absorbs ours");
        assert_eq!(merged, merge(&merged, &theirs), "a merge absorbs theirs");

        let mut expected: Vec<&str> = lines(&ours);
        expected.extend(lines(&theirs));
        expected.sort_unstable();
        expected.dedup();
        let mut actual: Vec<&str> = lines(&merged);
        actual.sort_unstable();
        actual.dedup();
        assert_eq!(actual, expected, "the union has every distinct line once");
    }
}

#[test]
fn a_study_log_path_is_recognised_case_insensitively() {
    assert!(is_study_log(
        &VaultPath::new(REVIEWS_LOG_PATH).expect("a valid path")
    ));
    assert!(is_study_log(
        &VaultPath::new(EXAMS_LOG_PATH).expect("a valid path")
    ));
    assert!(is_study_log(
        &VaultPath::new(".APP/Study/Reviews.JSONL").expect("a valid path")
    ));
    assert!(!is_study_log(
        &VaultPath::new(".app/study/cards.tsv").expect("a valid path")
    ));
    assert!(!is_study_log(
        &VaultPath::new("notes/reviews.jsonl").expect("a valid path")
    ));
}
