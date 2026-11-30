use core_review::{Rating, Record, ReviewLog, Scheduler};
use time::macros::datetime;

fn laptop_again() -> Record {
    Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Again,
        "laptop",
    )
}

fn phone_good() -> Record {
    Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 21:00 UTC),
        Rating::Good,
        "phone",
    )
}

fn log_of(records: impl IntoIterator<Item = Record>) -> ReviewLog {
    let mut log = ReviewLog::new();
    for record in records {
        log.push(record);
    }
    log
}

#[test]
fn merging_is_commutative() {
    let laptop = log_of([laptop_again(), phone_good()]);
    let phone = log_of([
        Record::new(
            "B.md#^c-2",
            datetime!(2025-01-01 10:00 UTC),
            Rating::Easy,
            "phone",
        ),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-02 09:00 UTC),
            Rating::Hard,
            "laptop",
        ),
    ]);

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
    )]);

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
    assert!(merged.records().contains(laptop.records().first().unwrap()));
    assert!(merged.records().contains(phone.records().first().unwrap()));
    assert_eq!(merged.conflicts(), []);
}

#[test]
fn a_retried_record_stays_one_record() {
    // A device that retries a failed sync writes the same line again.
    let retry = phone_good();
    let mut device = log_of([phone_good()]);
    assert!(!device.push(retry.clone()), "the retry is the same event");

    let mut merged = device.clone();
    merged.merge(&log_of([retry]));
    assert_eq!(merged.len(), 1);
}

#[test]
fn keeps_records_in_canonical_order() {
    let mut log = log_of([
        Record::new(
            "B.md#^c-2",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
        ),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-02 09:00 UTC),
            Rating::Good,
            "laptop",
        ),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "tablet",
        ),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
        ),
    ]);

    let order: Vec<_> = log
        .records()
        .iter()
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

    // Pushing the same records in another order produces the same log.
    let mut reversed = ReviewLog::new();
    for record in log.records().iter().rev() {
        reversed.push(record.clone());
    }
    assert_eq!(reversed, log);

    log.merge(&reversed);
    assert_eq!(log, reversed);
}

#[test]
fn reports_a_same_instant_conflict_and_keeps_both_ratings() {
    let answered_again = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Again,
        "laptop",
    );
    let answered_good = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    );

    let mut merged = log_of([answered_again.clone()]);
    merged.merge(&log_of([answered_good.clone()]));

    assert_eq!(merged.len(), 2, "no record is dropped");
    let conflicts = merged.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].card_id, "A.md#^c-1");
    assert_eq!(conflicts[0].device, "laptop");
    assert_eq!(conflicts[0].ts, datetime!(2025-01-01 09:00 UTC));
    assert_eq!(conflicts[0].records, [answered_again, answered_good]);
}

#[test]
fn two_devices_reviewing_seconds_apart_are_two_events() {
    let laptop = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00:00 UTC),
        Rating::Good,
        "laptop",
    );
    let phone = Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00:01 UTC),
        Rating::Again,
        "phone",
    );

    let mut merged = log_of([laptop]);
    merged.merge(&log_of([phone]));

    assert_eq!(merged.len(), 2);
    assert_eq!(merged.conflicts(), []);
    assert!(merged.records()[0].ts < merged.records()[1].ts);
}

#[test]
fn merging_offline_logs_gives_both_devices_the_same_schedule() {
    let scheduler = Scheduler::new();
    let laptop = log_of([
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
        ),
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-03 09:00 UTC),
            Rating::Again,
            "laptop",
        ),
    ]);
    let phone = log_of([Record::new(
        "A.md#^c-1",
        datetime!(2025-01-02 20:00 UTC),
        Rating::Hard,
        "phone",
    )]);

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
