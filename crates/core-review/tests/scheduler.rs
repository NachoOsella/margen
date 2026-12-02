use core_review::{
    CardState, MAX_INTERVAL_DAYS, MAX_STABILITY_DAYS, MIN_STABILITY_DAYS, Rating, Scheduler,
};
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

/// Absolute tolerance; FSRS states are small numbers of days and difficulties.
const EPSILON: f64 = 1e-9;

#[track_caller]
fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= EPSILON * expected.abs().max(1.0),
        "expected {expected}, got {actual}"
    );
}

#[test]
fn replays_a_scripted_sequence_like_fsrs_5_reference() {
    // Expected values come from py-fsrs 5.1.3 with the default weights, learning steps cleared and
    // fuzzing off, which is the same simplification this crate makes.
    let scheduler = Scheduler::new();
    let steps = [
        (
            datetime!(2025-01-01 09:00 UTC),
            Rating::Good,
            3.173,
            5.282434422319005,
            datetime!(2025-01-04 09:00 UTC),
        ),
        (
            datetime!(2025-01-04 09:00 UTC),
            Rating::Good,
            10.73892584613159,
            5.272967931287446,
            datetime!(2025-01-15 09:00 UTC),
        ),
        (
            datetime!(2025-01-12 09:00 UTC),
            Rating::Again,
            2.0665855355371843,
            6.790567694566929,
            datetime!(2025-01-14 09:00 UTC),
        ),
        (
            datetime!(2025-01-13 09:00 UTC),
            Rating::Hard,
            2.541357902160907,
            7.292552066720332,
            datetime!(2025-01-16 09:00 UTC),
        ),
        (
            datetime!(2025-01-13 11:00 UTC),
            Rating::Good,
            3.577650501007909,
            7.273839034524527,
            datetime!(2025-01-17 11:00 UTC),
        ),
        (
            datetime!(2025-02-02 11:00 UTC),
            Rating::Easy,
            70.6233345096067,
            6.814881908854592,
            datetime!(2025-04-14 11:00 UTC),
        ),
    ];

    let mut state: Option<CardState> = None;
    for (index, (ts, rating, stability, difficulty, due)) in steps.into_iter().enumerate() {
        let next = scheduler.review(state.as_ref(), rating, ts);
        assert_close(next.stability, stability);
        assert_close(next.difficulty, difficulty);
        assert_eq!(next.due, due, "due after step {index}");
        assert_eq!(next.last_review, ts);
        assert_eq!(next.reps, index as u32 + 1);
        state = Some(next);
    }

    let final_state = state.expect("six reviews");
    assert_eq!(
        final_state.lapses, 1,
        "only the review after the lapse failed"
    );
}

#[test]
fn previews_new_cards_and_shortens_projections_at_exam_retention() {
    let now = datetime!(2025-01-01 09:00 UTC);
    let daily = Scheduler::new();
    let exam = daily.with_desired_retention(0.95);
    assert_eq!(daily.preview_intervals(None, now), [1, 1, 3, 16]);
    assert_eq!(exam.preview_intervals(None, now), [1, 1, 1, 7]);
}

#[test]
fn previews_the_next_review_of_a_learned_card_including_a_lapse() {
    let now = datetime!(2025-01-01 09:00 UTC);
    let scheduler = Scheduler::new();
    let first = scheduler.review(None, Rating::Good, now);
    let learned = scheduler.review(Some(&first), Rating::Good, first.due);
    let [again, hard, good, easy] = scheduler.preview_intervals(Some(&learned), learned.due);
    assert!(u32::try_from(learned.interval_days()).unwrap() > again);
    assert!(again < hard && hard < good && good < easy);
    assert_eq!(
        scheduler
            .review(Some(&learned), Rating::Again, learned.due)
            .interval_days(),
        i64::from(again)
    );
    let exam = scheduler.with_desired_retention(0.95);
    assert!(exam.preview_intervals(Some(&learned), learned.due)[2] < good);
}

#[test]
fn a_first_rating_sets_the_initial_stability_and_difficulty() {
    let scheduler = Scheduler::new();
    let now = datetime!(2025-03-01 12:00 UTC);
    let expected = [
        (Rating::Again, 0.40255, 7.1949, 1),
        (Rating::Hard, 1.18385, 6.488305268471453, 1),
        (Rating::Good, 3.173, 5.282434422319005, 3),
        (Rating::Easy, 15.69105, 3.2245015893713678, 16),
    ];

    for (rating, stability, difficulty, interval) in expected {
        let state = scheduler.review(None, rating, now);
        assert_close(state.stability, stability);
        assert_close(state.difficulty, difficulty);
        assert_eq!(state.interval_days(), interval, "{rating:?}");
        assert_eq!(state.due, now + Duration::days(interval));
        assert_eq!(state.reps, 1);
        assert_eq!(state.lapses, 0, "a first rating is never a lapse");
    }
}

#[test]
fn a_second_review_on_the_same_day_uses_the_short_term_branch() {
    let scheduler = Scheduler::new();
    let now = datetime!(2025-01-01 09:00 UTC);
    let first = scheduler.review(None, Rating::Good, now);
    let later = scheduler.review(Some(&first), Rating::Good, now + Duration::hours(2));

    assert_close(later.stability, 4.466858064362218);
    assert_eq!(later.interval_days(), 4);
    assert_eq!(later.due, now + Duration::hours(2) + Duration::days(4));
    assert_eq!(later.reps, 2);
}

#[test]
fn forgetting_after_a_day_stops_the_interval_from_growing() {
    let scheduler = Scheduler::new();
    let first = scheduler.review(None, Rating::Easy, datetime!(2025-01-01 09:00 UTC));
    let lapsed = scheduler.review(Some(&first), Rating::Again, datetime!(2025-01-02 09:00 UTC));

    assert!(lapsed.stability < first.stability);
    assert!(lapsed.interval_days() < first.interval_days());
    assert_eq!(lapsed.lapses, 1);
}

#[test]
fn a_higher_retention_target_shortens_every_interval() {
    let base = Scheduler::new();
    let intensive = base.with_desired_retention(0.95);
    let now = datetime!(2025-01-01 09:00 UTC);

    assert_eq!(base.desired_retention(), 0.9);
    assert_eq!(intensive.desired_retention(), 0.95);
    assert_eq!(base.interval_days(10.0), 10);
    assert_eq!(intensive.interval_days(10.0), 5);

    let calm = base.review(None, Rating::Good, now);
    let pressed = intensive.review(None, Rating::Good, now);
    assert_eq!(calm.interval_days(), 3);
    assert_eq!(pressed.interval_days(), 1);
}

#[test]
fn retention_is_clamped_to_the_supported_range() {
    let scheduler = Scheduler::new();
    assert_eq!(
        scheduler.with_desired_retention(4.0).desired_retention(),
        0.99
    );
    assert_eq!(
        scheduler.with_desired_retention(0.10).desired_retention(),
        0.70
    );
    assert_eq!(
        scheduler
            .with_desired_retention(f64::NAN)
            .desired_retention(),
        0.9
    );
}

#[test]
fn retrievability_is_one_at_the_review_and_the_target_at_the_due_date() {
    let scheduler = Scheduler::new();
    let now = datetime!(2025-01-01 09:00 UTC);
    let mut state = scheduler.review(None, Rating::Good, now);

    assert_eq!(state.retrievability(now), 1.0);
    // The interval is rounded to whole days, so the due date lands near, not on, the target.
    assert!((state.retrievability(state.due) - 0.9).abs() < 0.01);
    assert!(state.retrievability(state.due + Duration::days(30)) < 0.6);
    assert!(state.retrievability(state.due + Duration::days(365)) < 0.2);

    // A card reviewed before its due date is more likely to be known than the target.
    state = scheduler.review(Some(&state), Rating::Good, now + Duration::days(1));
    assert_close(state.retrievability(now + Duration::days(1)), 1.0);
    assert!(state.retrievability(now + Duration::days(2)) > 0.9);
}

#[test]
fn intervals_stay_within_one_day_and_the_cap() {
    let scheduler = Scheduler::new();
    assert_eq!(scheduler.interval_days(0.0), 1);
    assert_eq!(scheduler.interval_days(-5.0), 1);
    assert_eq!(scheduler.interval_days(f64::NAN), 1);
    assert_eq!(scheduler.interval_days(1e12), MAX_INTERVAL_DAYS);

    let state = scheduler.review(None, Rating::Again, datetime!(2025-01-01 09:00 UTC));
    assert!(
        state.due > state.last_review,
        "a card is never due immediately"
    );
}

#[test]
fn difficulty_stays_between_one_and_ten_over_a_long_history() {
    let scheduler = Scheduler::new();
    let mut state: Option<CardState> = None;
    let mut ts: OffsetDateTime = datetime!(2024-01-01 09:00 UTC);

    for index in 0..200 {
        let rating = if index % 3 == 0 {
            Rating::Again
        } else {
            Rating::Easy
        };
        ts += Duration::days(1);
        let next = scheduler.review(state.as_ref(), rating, ts);
        assert!(
            (1.0..=10.0).contains(&next.difficulty),
            "difficulty {} after {index} reviews",
            next.difficulty
        );
        assert!(next.stability > 0.0);
        state = Some(next);
    }
}

#[test]
fn repeated_failures_never_push_stability_below_the_floor() {
    let scheduler = Scheduler::new();
    let mut state: Option<CardState> = None;
    let mut ts = datetime!(2025-01-01 09:00 UTC);

    for review in 0..200 {
        ts += Duration::days(1);
        let next = scheduler.review(state.as_ref(), Rating::Again, ts);
        assert!(
            next.stability >= MIN_STABILITY_DAYS,
            "stability {} after {review} failures",
            next.stability
        );
        assert!(next.stability <= MAX_STABILITY_DAYS);
        assert_eq!(next.interval_days(), 1);
        assert!(
            (0.0..=1.0).contains(&next.retrievability(ts + Duration::days(30))),
            "retrievability stays a probability"
        );
        state = Some(next);
    }

    let final_state = state.expect("200 reviews");
    assert_eq!(final_state.reps, 200);
    assert_eq!(final_state.lapses, 199);
}

#[test]
fn a_review_at_the_end_of_the_clock_does_not_panic() {
    let scheduler = Scheduler::new();
    let last = datetime!(9999-12-31 23:59:59 UTC);
    let state = scheduler.review(None, Rating::Easy, last);

    assert_eq!(state.last_review, last);
    assert!(
        state.due > last,
        "the due date saturates at the last instant"
    );
    assert_eq!(state.interval_days(), 0);

    // A timestamp whose UTC form leaves `time`'s range is not a stored record, but the scheduler
    // still has to answer instead of panicking.
    let boundary =
        OffsetDateTime::parse("9999-12-31T23:00:00-02:00", &Rfc3339).expect("valid RFC 3339");
    let state = scheduler.review(Some(&state), Rating::Good, boundary);
    assert_eq!(state.last_review, boundary);
    assert!(state.retrievability(boundary) <= 1.0);
}
