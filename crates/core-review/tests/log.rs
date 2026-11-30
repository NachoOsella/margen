use core_review::{Rating, Record, ReviewLog, Scheduler};
use time::macros::datetime;

fn good(card: &str, ts: &str, device: &str) -> String {
    format!("{{\"card_id\":\"{card}\",\"ts\":\"{ts}\",\"rating\":3,\"device\":\"{device}\"}}\n")
}

#[test]
fn writes_one_canonical_line_per_review() {
    let plain = Record::new(
        "Note.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    );
    assert_eq!(
        plain.to_jsonl(),
        "{\"card_id\":\"Note.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\"}\n"
    );

    let timed = plain.clone().with_elapsed_ms(4_200);
    assert_eq!(
        timed.to_jsonl(),
        "{\"card_id\":\"Note.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"elapsed_ms\":4200}\n"
    );

    let mut log = ReviewLog::new();
    log.push(plain);
    log.push(timed);
    assert_eq!(
        log.to_jsonl(),
        format!(
            "{}{}",
            log.records()[0].to_jsonl(),
            log.records()[1].to_jsonl()
        )
    );
}

#[test]
fn round_trips_a_log_file() {
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Again,
        "laptop",
    ));
    log.push(
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-02 18:30:15 UTC),
            Rating::Easy,
            "phone",
        )
        .with_elapsed_ms(9_000),
    );

    let (parsed, problems) = ReviewLog::parse(&log.to_jsonl());
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(parsed, log);
}

#[test]
fn reads_another_offset_as_the_same_utc_instant() {
    let text = good("A.md#^c-1", "2025-01-01T10:00:00+01:00", "phone");
    let (log, problems) = ReviewLog::parse(&text);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(log.records()[0].ts, datetime!(2025-01-01 09:00 UTC));
    assert!(log.to_jsonl().contains("\"ts\":\"2025-01-01T09:00:00Z\""));
}

#[test]
fn skips_blank_lines_a_byte_order_mark_and_carriage_returns() {
    let text = format!(
        "\u{feff}{}\r\n\r\n   \n{}",
        good("A.md#^c-1", "2025-01-01T09:00:00Z", "laptop").trim_end(),
        good("A.md#^c-1", "2025-01-02T09:00:00Z", "laptop"),
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(log.len(), 2);
}

#[test]
fn reports_a_malformed_line_and_keeps_the_rest() {
    let text = format!(
        "{}\n{{not json}}\n{}",
        good("A.md#^c-1", "2025-01-01T09:00:00Z", "laptop").trim_end(),
        good("A.md#^c-2", "2025-01-02T09:00:00Z", "laptop"),
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert_eq!(log.len(), 2);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].line, 2);
    assert!(!problems[0].message.is_empty());
    assert!(problems[0].to_string().starts_with("line 2: "));
}

#[test]
fn rejects_a_rating_outside_one_to_four() {
    for level in [0, 5, 200] {
        let text = format!(
            "{{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":{level},\"device\":\"laptop\"}}\n"
        );
        let (log, problems) = ReviewLog::parse(&text);
        assert!(log.is_empty(), "rating {level} must not load");
        assert_eq!(problems.len(), 1, "rating {level}");
    }

    for level in 1..=4 {
        let text = format!(
            "{{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":{level},\"device\":\"laptop\"}}\n"
        );
        let (log, problems) = ReviewLog::parse(&text);
        assert!(problems.is_empty(), "rating {level}");
        assert_eq!(log.records()[0].rating.level(), level);
    }
}

#[test]
fn requires_a_timestamp_with_a_utc_offset() {
    let text = "{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00\",\"rating\":3,\"device\":\"laptop\"}\n";
    let (log, problems) = ReviewLog::parse(text);

    assert!(log.is_empty());
    assert_eq!(
        problems.len(),
        1,
        "a timestamp without an offset is ambiguous"
    );
}

#[test]
fn ignores_unknown_fields_and_accepts_a_missing_duration() {
    let text = "{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":1,\"device\":\"laptop\",\"future\":[1,2]}\n";
    let (log, problems) = ReviewLog::parse(text);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(log.records()[0].elapsed_ms, None);
    assert_eq!(log.records()[0].rating, Rating::Again);
}

#[test]
fn rebuilds_one_state_per_card_and_leaves_new_cards_out() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(Record::new(
        "A.md#^c-1",
        datetime!(2025-01-04 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(Record::new(
        "B.md#^c-2",
        datetime!(2025-01-02 09:00 UTC),
        Rating::Again,
        "phone",
    ));

    let states = log.rebuild(&scheduler);

    let mut expected = scheduler.review(None, Rating::Good, datetime!(2025-01-01 09:00 UTC));
    expected = scheduler.review(
        Some(&expected),
        Rating::Good,
        datetime!(2025-01-04 09:00 UTC),
    );
    assert_eq!(states["A.md#^c-1"], expected);
    assert_eq!(states["B.md#^c-2"].reps, 1);
    assert_eq!(states.len(), 2, "only reviewed cards have a state");
    assert!(!states.contains_key("C.md#^c-3"));
}

#[test]
fn rebuild_ignores_the_order_of_the_file() {
    let scheduler = Scheduler::new();
    let first = good("A.md#^c-1", "2025-01-01T09:00:00Z", "laptop");
    let second = good("A.md#^c-1", "2025-01-05T09:00:00Z", "phone");

    let (forward, _) = ReviewLog::parse(&format!("{first}{second}"));
    let (reversed, _) = ReviewLog::parse(&format!("{second}{first}"));

    assert_eq!(forward, reversed);
    assert_eq!(forward.rebuild(&scheduler), reversed.rebuild(&scheduler));
}
