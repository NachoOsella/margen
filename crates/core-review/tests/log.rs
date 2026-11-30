use core_review::{Rating, Record, ReviewLog, Scheduler};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;

fn review(card: &str, ts: &str, rating: u8, device: &str, id: &str) -> String {
    format!(
        "{{\"card_id\":\"{card}\",\"ts\":\"{ts}\",\"rating\":{rating},\"device\":\"{device}\",\"id\":\"{id}\"}}"
    )
}

fn record(card: &str, ts: OffsetDateTime, rating: Rating, device: &str) -> Record {
    Record::new(
        card,
        ts,
        rating,
        device,
        format!("{card}-{device}-{rating:?}"),
    )
}

#[test]
fn writes_one_canonical_line_per_review() {
    let plain = Record::new(
        "Note.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
        "9f2c4b1e8a7d6350c1b2a3d4e5f60718",
    );
    assert_eq!(
        plain.to_jsonl(),
        "{\"card_id\":\"Note.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"id\":\"9f2c4b1e8a7d6350c1b2a3d4e5f60718\"}\n"
    );

    let timed = plain.clone().with_elapsed_ms(4_200);
    assert_eq!(
        timed.to_jsonl(),
        "{\"card_id\":\"Note.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"elapsed_ms\":4200,\"id\":\"9f2c4b1e8a7d6350c1b2a3d4e5f60718\"}\n"
    );

    let mut log = ReviewLog::new();
    log.push(plain);
    log.push(timed);
    assert_eq!(
        log.to_jsonl(),
        format!(
            "{}{}",
            log.records().next().expect("first").to_jsonl(),
            log.records().nth(1).expect("second").to_jsonl()
        )
    );
}

#[test]
fn round_trips_a_log_file() {
    let mut log = ReviewLog::new();
    log.push(record(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Again,
        "laptop",
    ));
    log.push(
        record(
            "A.md#^c-1",
            datetime!(2025-01-02 18:30:15 UTC),
            Rating::Easy,
            "phone",
        )
        .with_elapsed_ms(9_000),
    );

    let written = log.to_jsonl();
    let (parsed, problems) = ReviewLog::parse(&written);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(parsed, log);
    assert_eq!(parsed.to_jsonl(), written);
}

#[test]
fn writes_parsed_lines_back_byte_for_byte() {
    // Unknown fields, an id and a CRLF line ending all survive a writeback.
    let text = format!(
        "\u{feff}{}\r\n{}\r\n",
        "{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":3,\"device\":\"laptop\",\"id\":\"aa\",\"future\":{\"nested\":[1,2]}}",
        "{\"card_id\":\"A.md#^c-2\",\"ts\":\"2025-01-02T09:00:00Z\",\"rating\":1,\"device\":\"phone\",\"id\":\"bb\"}",
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(log.to_jsonl(), text);
    assert!(log.to_jsonl().contains("\"future\":{\"nested\":[1,2]}"));
}

#[test]
fn keeps_a_malformed_line_and_reports_it() {
    let text = format!(
        "{}\n{{not json}}\n{}\n",
        review("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa"),
        review("A.md#^c-2", "2025-01-02T09:00:00Z", 1, "laptop", "bb"),
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert_eq!(log.len(), 2);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].line, 2);
    assert!(problems[0].to_string().starts_with("line 2: "));
    assert_eq!(log.unparsed().collect::<Vec<_>>(), ["{not json}"]);

    // The line is kept where the log writes it, and a second read reports it again.
    let written = log.to_jsonl();
    assert!(written.contains("{not json}"));
    let (again, problems) = ReviewLog::parse(&written);
    assert_eq!(again, log);
    assert_eq!(problems.len(), 1);
}

#[test]
fn skips_blank_lines() {
    let text = format!(
        "\n\n{}\n   \n\n",
        review("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa")
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(log.len(), 1);
    assert_eq!(log.to_jsonl().lines().count(), 1);
}

#[test]
fn reads_another_offset_as_the_same_utc_instant() {
    let text = review("A.md#^c-1", "2025-01-01T10:00:00+01:00", 3, "phone", "aa");
    let (log, problems) = ReviewLog::parse(&text);

    assert!(problems.is_empty(), "{problems:?}");
    let ts = log.records().next().expect("one record").ts;
    assert_eq!(ts, datetime!(2025-01-01 09:00 UTC));
    assert_eq!(ts.offset(), time::UtcOffset::UTC);
}

#[test]
fn rejects_an_offset_that_utc_cannot_express_without_panicking() {
    // Converting this instant to UTC would leave `time`'s range. The line is kept untouched and
    // the records around it still load.
    let text = format!(
        "{}\n{}\n{}\n",
        review("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa"),
        review("A.md#^c-2", "9999-12-31T23:00:00-02:00", 3, "laptop", "bb"),
        review("A.md#^c-3", "2025-01-03T09:00:00Z", 3, "laptop", "cc"),
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert_eq!(log.len(), 2);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].line, 2);
    assert!(log.to_jsonl().contains("9999-12-31T23:00:00-02:00"));
    assert_eq!(
        log.records()
            .map(|record| record.card_id.as_str())
            .collect::<Vec<_>>(),
        ["A.md#^c-1", "A.md#^c-3"]
    );
}

#[test]
fn a_boundary_timestamp_from_the_clock_still_writes_a_line() {
    let ts = OffsetDateTime::parse("9999-12-31T23:00:00-02:00", &Rfc3339).expect("valid RFC 3339");
    let record = Record::new("A.md#^c-1", ts, Rating::Good, "laptop", "aa");

    assert_eq!(record.ts, ts, "the offset is kept when UTC cannot hold it");
    assert!(record.to_jsonl().contains("9999-12-31T23:00:00-02:00"));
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
        assert_eq!(log.unparsed().count(), 1, "rating {level} keeps its line");
    }

    for level in 1..=4 {
        let text = format!(
            "{{\"card_id\":\"A.md#^c-1\",\"ts\":\"2025-01-01T09:00:00Z\",\"rating\":{level},\"device\":\"laptop\"}}\n"
        );
        let (log, problems) = ReviewLog::parse(&text);
        assert!(problems.is_empty(), "rating {level}");
        assert_eq!(log.records().next().expect("one").rating.level(), level);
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
    let record = log.records().next().expect("one record");
    assert_eq!(record.elapsed_ms, None);
    assert_eq!(record.rating, Rating::Again);
    assert_eq!(record.review_id(), None, "a record without an id is legacy");
}

#[test]
fn rebuilds_one_state_per_card_and_leaves_new_cards_out() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(record(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(record(
        "A.md#^c-1",
        datetime!(2025-01-04 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(record(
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
    let first = review("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa");
    let second = review("A.md#^c-1", "2025-01-05T09:00:00Z", 3, "phone", "bb");

    let (forward, _) = ReviewLog::parse(&format!("{first}\n{second}\n"));
    let (reversed, _) = ReviewLog::parse(&format!("{second}\n{first}\n"));

    assert_eq!(forward, reversed);
    assert_eq!(forward.rebuild(&scheduler), reversed.rebuild(&scheduler));
}
