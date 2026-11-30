use core_review::{Rating, Record, ReviewLog, Scheduler};
use time::macros::datetime;

fn line(card: &str, ts: &str, rating: u8, device: &str, id: &str, extra: &str) -> String {
    format!(
        "{{\"card_id\":\"{card}\",\"ts\":\"{ts}\",\"rating\":{rating},\"device\":\"{device}\"{extra},\"id\":\"{id}\"}}"
    )
}

fn laptop_again() -> Record {
    Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Again,
        "laptop",
        "0a1b2c3d4e5f60718293a4b5c6d7e8f9",
    )
    .expect("a review this decade")
}

fn phone_good() -> Record {
    Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 21:00 UTC),
        Rating::Good,
        "phone",
        "1f2e3d4c5b6a79880716253443526170",
    )
    .expect("a review this decade")
}

fn log_of(records: impl IntoIterator<Item = Record>) -> ReviewLog {
    let mut log = ReviewLog::new();
    for record in records {
        log.push(record).expect("a review this decade");
    }
    log
}

fn parse(text: &str) -> ReviewLog {
    let (log, problems) = ReviewLog::parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    log
}

#[test]
fn merging_is_commutative() {
    let laptop = log_of([laptop_again(), phone_good()]);
    let phone = parse(&format!(
        "{}\n{}\n",
        line("B.md#^c-2", "2025-01-01T10:00:00Z", 4, "phone", "bb", ""),
        line("A.md#^c-1", "2025-01-02T09:00:00Z", 2, "laptop", "cc", ""),
    ));

    let mut left = laptop.clone();
    left.merge(&phone);
    let mut right = phone.clone();
    right.merge(&laptop);

    assert_eq!(left, right);
    assert_eq!(left.to_jsonl(), right.to_jsonl());
}

#[test]
fn merging_is_idempotent() {
    let mut laptop = log_of([laptop_again(), phone_good()]);
    let once = laptop.clone();

    laptop.merge(&laptop.clone());
    assert_eq!(laptop, once);

    laptop.merge(&once);
    assert_eq!(laptop, once);
    assert_eq!(laptop.len(), 2);
}

#[test]
fn merging_is_associative() {
    let a = log_of([laptop_again()]);
    let b = log_of([phone_good()]);
    let c = log_of([Record::new(
        "C.md#^c-3",
        datetime!(2025-01-03 09:00 UTC),
        Rating::Good,
        "tablet",
        "aa",
    )
    .expect("a review this decade")]);

    let mut left = a.clone();
    left.merge(&b);
    left.merge(&c);

    let mut right = b.clone();
    right.merge(&c);
    let mut right_side = a.clone();
    right_side.merge(&right);

    assert_eq!(left, right_side);
    assert_eq!(left.len(), 3);
}

#[test]
fn keeps_every_record_of_both_devices_unchanged() {
    let laptop = log_of([laptop_again()]);
    let phone = log_of([phone_good()]);

    let mut merged = laptop.clone();
    merged.merge(&phone);

    assert_eq!(merged.len(), laptop.len() + phone.len());
    let records: Vec<&Record> = merged.records().collect();
    assert!(records.contains(&laptop.records().next().expect("one")));
    assert!(records.contains(&phone.records().next().expect("one")));
    assert_eq!(merged.conflicts(), []);
}

#[test]
fn a_retried_review_stays_one_review() {
    // A device that retries a failed sync writes the same id and fields again.
    let retry = phone_good();
    let mut device = log_of([phone_good()]);
    assert!(
        !device.push(retry.clone()).expect("accepted"),
        "the retry is the same event"
    );

    let mut merged = device.clone();
    merged.merge(&log_of([retry]));
    assert_eq!(merged.len(), 1);
}

#[test]
fn a_line_with_an_unknown_field_is_kept_and_replays_once() {
    // One device wrote a field this version does not model. The bytes differ but the review is the
    // same: persistence keeps both lines, replay counts one review.
    let plain = line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa", "");
    let with_future = line(
        "A.md#^c-1",
        "2025-01-01T09:00:00Z",
        3,
        "laptop",
        "aa",
        ",\"future\":42",
    );

    let mut forward = parse(&format!("{plain}\n"));
    forward.merge(&parse(&format!("{with_future}\n")));
    let mut backward = parse(&format!("{with_future}\n"));
    backward.merge(&parse(&format!("{plain}\n")));

    assert_eq!(forward, backward, "merge order does not change the lines");
    assert_eq!(forward.len(), 2, "neither line is dropped");
    let written = forward.to_jsonl();
    assert!(written.contains(&plain));
    assert!(written.contains(&with_future));
    assert_eq!(forward.conflicts(), [], "the known fields agree");

    let states = forward.rebuild(&Scheduler::new());
    assert_eq!(states["A.md#^c-1"].reps, 1, "one review, not two");

    let mut twice = forward.clone();
    twice.merge(&forward);
    assert_eq!(twice, forward, "merging with itself adds nothing");
}

#[test]
fn keeps_records_in_timestamp_order() {
    let log = log_of([
        Record::new(
            "B.md#^c-2",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
            "aa",
        )
        .expect("a review this decade"),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-02 09:00 UTC),
            Rating::Good,
            "laptop",
            "bb",
        )
        .expect("a review this decade"),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "tablet",
            "cc",
        )
        .expect("a review this decade"),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
            "dd",
        )
        .expect("a review this decade"),
    ]);

    let order: Vec<_> = log
        .records()
        .map(|record| (record.ts, record.card_id.as_str(), record.device.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            (datetime!(2025-01-01 09:00 UTC), "A.md#^c-1", "laptop"),
            (datetime!(2025-01-01 09:00 UTC), "A.md#^c-1", "tablet"),
            (datetime!(2025-01-01 09:00 UTC), "B.md#^c-2", "laptop"),
            (datetime!(2025-01-02 09:00 UTC), "A.md#^c-1", "laptop"),
        ]
    );
}

#[test]
fn reports_the_same_id_with_different_content_and_keeps_both() {
    let answered_again = line("A.md#^c-1", "2025-01-01T09:00:00Z", 1, "laptop", "aa", "");
    let answered_good = line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa", "");

    let mut merged = parse(&answered_again);
    merged.merge(&parse(&format!("{answered_good}\n")));

    assert_eq!(merged.len(), 2, "no record is dropped");
    let conflicts = merged.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].id, "aa");
    assert_eq!(conflicts[0].card_id, "A.md#^c-1");
    assert_eq!(conflicts[0].device, "laptop");
    assert_eq!(conflicts[0].ts, datetime!(2025-01-01 09:00 UTC));
    assert_eq!(conflicts[0].records.len(), 2);
    assert_eq!(
        conflicts[0]
            .records
            .iter()
            .map(|record| record.rating)
            .collect::<Vec<_>>(),
        [Rating::Again, Rating::Good]
    );
}

#[test]
fn legacy_records_cannot_collide() {
    // Two legacy records for the same card, instant and device but different ratings are two
    // reviews: without an id the whole record is the identity.
    let again = line("A.md#^c-1", "2025-01-01T09:00:00Z", 1, "laptop", "", "");
    let good = line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "", "");

    let mut merged = parse(&again);
    merged.merge(&parse(&good));

    assert_eq!(merged.len(), 2);
    assert_eq!(merged.conflicts(), []);
    let ids: Vec<_> = merged.records().map(|record| record.review_id()).collect();
    assert_eq!(ids, [None, None]);
}

#[test]
fn two_devices_reviewing_seconds_apart_are_two_events() {
    let laptop = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00:00 UTC),
        Rating::Good,
        "laptop",
        "aa",
    )
    .expect("a review this decade");
    let phone = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00:01 UTC),
        Rating::Again,
        "phone",
        "bb",
    )
    .expect("a review this decade");

    let mut merged = log_of([laptop]);
    merged.merge(&log_of([phone]));

    assert_eq!(merged.len(), 2);
    assert_eq!(merged.conflicts(), []);
}

#[test]
fn merge_keeps_lines_that_do_not_parse() {
    let laptop = ReviewLog::parse(&format!(
        "{}\n{{broken}} A\n",
        line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa", "")
    ))
    .0;
    let phone = ReviewLog::parse(&format!(
        "{}\n{{broken}} B\n",
        line("A.md#^c-1", "2025-01-02T09:00:00Z", 3, "phone", "bb", "")
    ))
    .0;

    let mut forward = laptop.clone();
    forward.merge(&phone);
    let mut backward = phone.clone();
    backward.merge(&laptop);

    assert_eq!(forward, backward);
    assert_eq!(forward.len(), 2);
    assert_eq!(
        forward.unparsed().collect::<Vec<_>>(),
        ["{broken} A", "{broken} B"]
    );
    let written = forward.to_jsonl();
    assert!(written.contains("{broken} A"));
    assert!(written.contains("{broken} B"));
}

#[test]
fn a_malformed_line_shared_by_both_devices_stays_one_line() {
    let text = format!(
        "{}\nnot json\nnot json\n",
        line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa", "")
    );
    let (log, problems) = ReviewLog::parse(&text);

    assert_eq!(problems.len(), 2, "each bad line is reported once");
    assert_eq!(log.unparsed().count(), 1, "identical bytes are one line");
    assert_eq!(log.to_jsonl().lines().count(), 2);
}

#[test]
fn merging_offline_logs_gives_both_devices_the_same_schedule() {
    let scheduler = Scheduler::new();
    let laptop = parse(&format!(
        "{}\n{}\n",
        line("A.md#^c-1", "2025-01-01T09:00:00Z", 3, "laptop", "aa", ""),
        line("A.md#^c-1", "2025-01-03T09:00:00Z", 1, "laptop", "cc", ""),
    ));
    let phone = parse(&format!(
        "{}\n",
        line("A.md#^c-1", "2025-01-02T20:00:00Z", 2, "phone", "bb", "")
    ));

    let mut on_laptop = laptop.clone();
    on_laptop.merge(&phone);
    let mut on_phone = phone.clone();
    on_phone.merge(&laptop);

    assert_eq!(on_laptop, on_phone);
    assert_eq!(
        on_laptop.rebuild(&scheduler),
        on_phone.rebuild(&scheduler),
        "the schedule comes from the instants, not the merge order"
    );
    assert_eq!(on_laptop.rebuild(&scheduler)["A.md#^c-1"].reps, 3);
}
