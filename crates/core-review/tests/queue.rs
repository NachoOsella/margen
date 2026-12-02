use core_review::{DailyQueue, QueueConfig, Rating, Record, ReviewLog, Scheduler};
use std::collections::{BTreeMap, BTreeSet};
use time::macros::datetime;

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn reviewed(
    cards: &[&str],
    ts: time::OffsetDateTime,
    rating: Rating,
) -> BTreeMap<String, core_review::CardState> {
    let mut log = ReviewLog::new();
    for (index, card) in cards.iter().enumerate() {
        log.push(
            Record::new(*card, ts, rating, "laptop", format!("id-{index}"))
                .expect("a review this decade"),
        )
        .expect("accepted");
    }
    log.rebuild(&Scheduler::new())
}

#[test]
fn shows_due_cards_most_overdue_first() {
    let mut log = ReviewLog::new();
    log.push(
        Record::new(
            "Old.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
            "aa",
        )
        .expect("a review this decade"),
    )
    .expect("accepted");
    log.push(
        Record::new(
            "New.md#^c-2",
            datetime!(2025-01-05 09:00 UTC),
            Rating::Again,
            "laptop",
            "bb",
        )
        .expect("a review this decade"),
    )
    .expect("accepted");
    let states = log.rebuild(&Scheduler::new());

    let queue = DailyQueue::build(
        &ids(&["New.md#^c-2", "Old.md#^c-1"]),
        &states,
        datetime!(2025-01-11 00:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["Old.md#^c-1", "New.md#^c-2"]));
    assert!(queue.new.is_empty());
    assert_eq!(queue.len(), 2);
}

#[test]
fn a_card_due_later_today_is_in_todays_session() {
    let states = reviewed(
        &["Late.md#^c-1"],
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
    );
    // Good schedules the card three days out, at 09:00.
    assert_eq!(states["Late.md#^c-1"].due, datetime!(2025-01-04 09:00 UTC));

    let morning = DailyQueue::build(
        &ids(&["Late.md#^c-1"]),
        &states,
        datetime!(2025-01-05 00:00 UTC),
        &QueueConfig::default(),
    );
    assert_eq!(
        morning.due,
        ids(&["Late.md#^c-1"]),
        "the session opened before the due time"
    );

    let yesterday = DailyQueue::build(
        &ids(&["Late.md#^c-1"]),
        &states,
        datetime!(2025-01-04 00:00 UTC),
        &QueueConfig::default(),
    );
    assert!(
        yesterday.due.is_empty(),
        "the due time is after that day ended"
    );
}

#[test]
fn the_day_cutoff_is_exclusive() {
    let states = reviewed(
        &["A.md#^c-1"],
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
    );
    assert_eq!(states["A.md#^c-1"].due, datetime!(2025-01-04 09:00 UTC));

    let queue = DailyQueue::build(
        &ids(&["A.md#^c-1"]),
        &states,
        datetime!(2025-01-04 09:00 UTC),
        &QueueConfig::default(),
    );
    assert!(
        queue.due.is_empty(),
        "a card due at the cutoff is not in the day"
    );
}

#[test]
fn limits_new_cards_to_twenty_by_default() {
    let cards: Vec<String> = (0..25)
        .map(|index| format!("Note{index:02}.md#^c-1"))
        .collect();
    let queue = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-02 00:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.new.len(), 20);
    assert_eq!(queue.new[0], "Note00.md#^c-1");
    assert_eq!(queue.new[19], "Note19.md#^c-1");
}

#[test]
fn a_call_can_ask_for_another_new_card_limit() {
    let cards: Vec<String> = (0..25)
        .map(|index| format!("Note{index:02}.md#^c-1"))
        .collect();
    let queue = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-02 00:00 UTC),
        &QueueConfig::default().with_new_limit(3),
    );

    assert_eq!(
        queue.new,
        ids(&["Note00.md#^c-1", "Note01.md#^c-1", "Note02.md#^c-1"])
    );

    let none = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-02 00:00 UTC),
        &QueueConfig::default().with_new_limit(0),
    );
    assert!(none.is_empty());
}

#[test]
fn a_filter_restricts_the_session_to_given_cards() {
    let cards = ["Pitches.md#^c-1", "Intervals.md#^c-2", "Scales.md#^c-3"];
    let states = reviewed(&cards, datetime!(2025-01-01 09:00 UTC), Rating::Good);
    let scope = ids(&cards);
    let filter: BTreeSet<String> = ids(&["Pitches.md#^c-1", "Intervals.md#^c-2"])
        .into_iter()
        .collect();

    let queue = DailyQueue::build(
        &scope,
        &states,
        datetime!(2025-01-11 00:00 UTC),
        &QueueConfig::default().with_filter(filter),
    );
    // Both are due at the same instant, so the id breaks the tie.
    assert_eq!(queue.due, ids(&["Intervals.md#^c-2", "Pitches.md#^c-1"]));

    let elsewhere = BTreeSet::from(["Other.md#^c-9".to_string()]);
    let empty = DailyQueue::build(
        &scope,
        &states,
        datetime!(2025-01-11 00:00 UTC),
        &QueueConfig::default().with_filter(elsewhere),
    );
    assert!(empty.is_empty());
}

#[test]
fn handles_duplicate_ids_and_states_outside_the_scope() {
    let mut log = ReviewLog::new();
    log.push(
        Record::new(
            "A.md#^c-1",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
            "aa",
        )
        .expect("a review this decade"),
    )
    .expect("accepted");
    log.push(
        Record::new(
            "Gone.md#^c-9",
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
            "bb",
        )
        .expect("a review this decade"),
    )
    .expect("accepted");
    let states = log.rebuild(&Scheduler::new());

    let queue = DailyQueue::build(
        &ids(&["A.md#^c-1", "A.md#^c-1"]),
        &states,
        datetime!(2025-01-11 00:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["A.md#^c-1"]));
    assert!(queue.new.is_empty(), "the deleted card is not in scope");
}

#[test]
fn separates_due_cards_from_new_ones_in_one_session() {
    let states = reviewed(
        &["Seen.md#^c-1"],
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
    );

    let queue = DailyQueue::build(
        &ids(&["Seen.md#^c-1", "Fresh.md#^c-2"]),
        &states,
        datetime!(2025-01-11 00:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["Seen.md#^c-1"]));
    assert_eq!(queue.new, ids(&["Fresh.md#^c-2"]));
}

fn state(due: time::OffsetDateTime) -> core_review::CardState {
    core_review::CardState {
        stability: 1.0,
        difficulty: 5.0,
        reps: 1,
        lapses: 0,
        due,
        last_review: due - time::Duration::days(1),
    }
}

#[test]
fn priority_cards_come_first_and_keep_the_due_order_within_each_tier() {
    let states = BTreeMap::from([
        (
            "A.md#^c-1".to_string(),
            state(datetime!(2025-01-02 09:00 UTC)),
        ),
        (
            "B.md#^c-2".to_string(),
            state(datetime!(2025-01-03 09:00 UTC)),
        ),
        (
            "P.md#^c-3".to_string(),
            state(datetime!(2025-01-04 09:00 UTC)),
        ),
        (
            "Q.md#^c-4".to_string(),
            state(datetime!(2025-01-05 09:00 UTC)),
        ),
    ]);
    let cards = ids(&["Q.md#^c-4", "A.md#^c-1", "P.md#^c-3", "B.md#^c-2"]);
    let cutoff = datetime!(2025-01-11 00:00 UTC);

    let plain = DailyQueue::build(&cards, &states, cutoff, &QueueConfig::default());
    assert_eq!(
        plain.due,
        ids(&["A.md#^c-1", "B.md#^c-2", "P.md#^c-3", "Q.md#^c-4"])
    );

    let prioritized = DailyQueue::build(
        &cards,
        &states,
        cutoff,
        &QueueConfig::default().with_priority(ids(&["Q.md#^c-4", "P.md#^c-3"])),
    );
    assert_eq!(
        prioritized.due,
        ids(&["P.md#^c-3", "Q.md#^c-4", "A.md#^c-1", "B.md#^c-2"])
    );
}

#[test]
fn priority_new_cards_come_first_before_the_limit_truncates() {
    let cards = ids(&["A.md#^c-1", "B.md#^c-2", "C.md#^c-3", "P.md#^c-4"]);
    let config = QueueConfig::default()
        .with_new_limit(3)
        .with_priority(ids(&["P.md#^c-4"]));

    let queue = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-02 00:00 UTC),
        &config,
    );
    assert_eq!(queue.new, ids(&["P.md#^c-4", "A.md#^c-1", "B.md#^c-2"]));
}

#[test]
fn an_empty_or_missing_priority_set_keeps_the_plain_order() {
    let cards = ids(&["B.md#^c-1", "A.md#^c-2"]);
    let cutoff = datetime!(2025-01-02 00:00 UTC);
    let plain = DailyQueue::build(&cards, &BTreeMap::new(), cutoff, &QueueConfig::default());

    let empty = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        cutoff,
        &QueueConfig::default().with_priority(Vec::new()),
    );
    assert_eq!(empty, plain);
    assert_eq!(empty.new, ids(&["A.md#^c-2", "B.md#^c-1"]));
}

#[test]
fn a_priority_card_outside_the_filter_or_scope_does_not_appear() {
    let cards = ids(&["A.md#^c-1", "B.md#^c-2"]);
    let filter = BTreeSet::from(["A.md#^c-1".to_string()]);
    let config = QueueConfig::default()
        .with_filter(filter)
        .with_priority(ids(&["B.md#^c-2"]));

    let queue = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-02 00:00 UTC),
        &config,
    );
    assert_eq!(queue.new, ids(&["A.md#^c-1"]));
}
