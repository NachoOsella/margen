use core_review::{DailyQueue, QueueConfig, Rating, Record, ReviewLog, Scheduler};
use std::collections::{BTreeMap, BTreeSet};
use time::macros::datetime;

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn shows_due_cards_most_overdue_first() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "Old.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(Record::new(
        "New.md#^c-2",
        datetime!(2025-01-05 09:00 UTC),
        Rating::Again,
        "laptop",
    ));
    let states = log.rebuild(&scheduler);

    let queue = DailyQueue::build(
        &ids(&["New.md#^c-2", "Old.md#^c-1"]),
        &states,
        datetime!(2025-01-10 09:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["Old.md#^c-1", "New.md#^c-2"]));
    assert!(queue.new.is_empty());
    assert_eq!(queue.len(), 2);
}

#[test]
fn a_card_that_is_not_due_yet_stays_out() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    let states = log.rebuild(&scheduler);

    let queue = DailyQueue::build(
        &ids(&["A.md#^c-1"]),
        &states,
        datetime!(2025-01-02 09:00 UTC),
        &QueueConfig::default(),
    );

    assert!(queue.is_empty());
}

#[test]
fn limits_new_cards_to_twenty_by_default() {
    let cards: Vec<String> = (0..25)
        .map(|index| format!("Note{index:02}.md#^c-1"))
        .collect();
    let queue = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-01 09:00 UTC),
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
        datetime!(2025-01-01 09:00 UTC),
        &QueueConfig::default().with_new_limit(3),
    );

    assert_eq!(
        queue.new,
        ids(&["Note00.md#^c-1", "Note01.md#^c-1", "Note02.md#^c-1"])
    );

    let none = DailyQueue::build(
        &cards,
        &BTreeMap::new(),
        datetime!(2025-01-01 09:00 UTC),
        &QueueConfig::default().with_new_limit(0),
    );
    assert!(none.is_empty());
}

#[test]
fn a_filter_restricts_the_session_to_given_cards() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    for card in ["Pitches.md#^c-1", "Intervals.md#^c-2", "Scales.md#^c-3"] {
        log.push(Record::new(
            card,
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            "laptop",
        ));
    }
    let states = log.rebuild(&scheduler);
    let cards = ids(&["Pitches.md#^c-1", "Intervals.md#^c-2", "Scales.md#^c-3"]);
    let filter: BTreeSet<String> = ids(&["Pitches.md#^c-1", "Intervals.md#^c-2"])
        .into_iter()
        .collect();

    let queue = DailyQueue::build(
        &cards,
        &states,
        datetime!(2025-01-10 09:00 UTC),
        &QueueConfig::default().with_filter(filter),
    );
    // Both are due at the same instant, so the id breaks the tie.
    assert_eq!(queue.due, ids(&["Intervals.md#^c-2", "Pitches.md#^c-1"]));

    let elsewhere = BTreeSet::from(["Other.md#^c-9".to_string()]);
    let empty = DailyQueue::build(
        &cards,
        &states,
        datetime!(2025-01-10 09:00 UTC),
        &QueueConfig::default().with_filter(elsewhere),
    );
    assert!(empty.is_empty());
}

#[test]
fn handles_duplicate_ids_and_states_outside_the_scope() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "A.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(Record::new(
        "Gone.md#^c-9",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    let states = log.rebuild(&scheduler);

    let queue = DailyQueue::build(
        &ids(&["A.md#^c-1", "A.md#^c-1"]),
        &states,
        datetime!(2025-01-10 09:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["A.md#^c-1"]));
    assert!(queue.new.is_empty(), "the deleted card is not in scope");
}

#[test]
fn separates_due_cards_from_new_ones_in_one_session() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "Seen.md#^c-1",
        datetime!(2025-01-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    let states = log.rebuild(&scheduler);

    let queue = DailyQueue::build(
        &ids(&["Seen.md#^c-1", "Fresh.md#^c-2"]),
        &states,
        datetime!(2025-01-10 09:00 UTC),
        &QueueConfig::default(),
    );

    assert_eq!(queue.due, ids(&["Seen.md#^c-1"]));
    assert_eq!(queue.new, ids(&["Fresh.md#^c-2"]));
}
