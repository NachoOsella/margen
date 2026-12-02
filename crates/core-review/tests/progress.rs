use core_review::{
    ActivityDay, CardId, Rating, Record, RetentionWindow, ReviewLog, SubjectRetention,
};
use std::collections::BTreeMap;
use time::macros::{date, datetime};
use time::{Duration, OffsetDateTime, UtcOffset};

fn log(reviews: &[(&str, OffsetDateTime, Rating)]) -> ReviewLog {
    let mut log = ReviewLog::new();
    for (index, (card, ts, rating)) in reviews.iter().enumerate() {
        let record = Record::new(*card, *ts, *rating, "laptop", format!("r{index}"))
            .expect("a review this decade");
        log.push(record).expect("accepted");
    }
    log
}

fn subjects(entries: &[(&str, &[&str])]) -> BTreeMap<CardId, Vec<String>> {
    entries
        .iter()
        .map(|(card, names)| {
            (
                (*card).to_owned(),
                names.iter().map(|name| (*name).to_owned()).collect(),
            )
        })
        .collect()
}

#[test]
fn the_heatmap_covers_the_window_and_ignores_future_and_old_reviews() {
    let log = log(&[
        ("a", datetime!(2025-02-28 23:59 UTC), Rating::Good),
        ("a", datetime!(2025-03-01 00:00 UTC), Rating::Again),
        ("b", datetime!(2025-03-03 12:00 UTC), Rating::Hard),
        ("a", datetime!(2025-03-07 23:59 UTC), Rating::Easy),
        ("a", datetime!(2025-03-08 00:00 UTC), Rating::Good),
    ]);

    let heatmap = ActivityDay::heatmap(&log, 7, datetime!(2025-03-07 23:59 UTC));

    assert_eq!(heatmap.len(), 7);
    assert_eq!(heatmap[0].date, date!(2025 - 03 - 01));
    assert_eq!(
        (heatmap[0].reviews, heatmap[0].again, heatmap[0].passed),
        (1, 1, 0)
    );
    assert_eq!(
        (heatmap[2].reviews, heatmap[2].again, heatmap[2].passed),
        (1, 0, 1)
    );
    assert_eq!(
        (heatmap[6].date, heatmap[6].reviews, heatmap[6].passed),
        (date!(2025 - 03 - 07), 1, 1)
    );
    assert_eq!(
        heatmap.iter().map(|day| day.reviews).sum::<usize>(),
        3,
        "the review before the window and the one after today stay out"
    );

    assert!(ActivityDay::heatmap(&log, 0, datetime!(2025-03-07 23:59 UTC)).is_empty());
}

#[test]
fn the_heatmap_ends_on_the_utc_date_of_now() {
    let log = log(&[("a", datetime!(2025-03-06 04:00 UTC), Rating::Good)]);
    // 23:00 on the fifth in UTC-5 is already the sixth in UTC.
    let now = datetime!(2025-03-06 04:00 UTC).to_offset(UtcOffset::from_hms(-5, 0, 0).unwrap());

    let heatmap = ActivityDay::heatmap(&log, 1, now);
    assert_eq!(heatmap[0].date, date!(2025 - 03 - 06));
    assert_eq!(heatmap[0].reviews, 1);
}

#[test]
fn subject_retention_groups_by_subject_and_sorts_by_name() {
    let log = log(&[
        ("bio#^c-1", datetime!(2025-03-01 09:00 UTC), Rating::Good),
        ("bio#^c-1", datetime!(2025-03-02 09:00 UTC), Rating::Again),
        ("chem#^c-2", datetime!(2025-03-02 10:00 UTC), Rating::Easy),
        ("loose#^c-3", datetime!(2025-03-03 09:00 UTC), Rating::Again),
    ]);
    let attributed = subjects(&[
        ("bio#^c-1", &["Biology", "Science"]),
        ("chem#^c-2", &["Chemistry"]),
    ]);

    let rows = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);

    assert_eq!(
        rows.iter()
            .map(|row| row.subject.as_str())
            .collect::<Vec<_>>(),
        ["Biology", "Chemistry", "Science"]
    );
    assert_eq!(
        (
            rows[0].reviews,
            rows[0].again,
            rows[0].passed,
            rows[0].retention
        ),
        (2, 1, 1, Some(0.5))
    );
    assert_eq!(
        (rows[1].reviews, rows[1].passed, rows[1].retention),
        (1, 1, Some(1.0))
    );
    assert_eq!(
        (rows[2].reviews, rows[2].passed, rows[2].retention),
        (2, 1, Some(0.5))
    );
}

#[test]
fn subject_retention_reports_a_subject_without_reviews_without_nan() {
    let log = log(&[("bio#^c-1", datetime!(2025-03-01 09:00 UTC), Rating::Good)]);
    let attributed = subjects(&[("bio#^c-1", &["Biology"]), ("chem#^c-2", &["Chemistry"])]);

    let rows = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].subject, "Biology");
    assert_eq!(rows[0].retention, Some(1.0));
    assert_eq!(rows[1].subject, "Chemistry");
    assert_eq!(rows[1].reviews, 0);
    assert_eq!(rows[1].retention, None);
    assert!(!rows[1].retention.is_some_and(f64::is_nan));
}

#[test]
fn subject_retention_counts_a_repeated_subject_on_a_card_once() {
    let log = log(&[("bio#^c-1", datetime!(2025-03-01 09:00 UTC), Rating::Again)]);
    let attributed = subjects(&[("bio#^c-1", &["Biology", "Biology"])]);

    let rows = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);
    assert_eq!((rows[0].reviews, rows[0].again), (1, 1));
}

#[test]
fn subject_retention_honors_a_trailing_window_or_all_time() {
    let log = log(&[
        ("a#^c-1", datetime!(2025-01-01 09:00 UTC), Rating::Again),
        ("a#^c-1", datetime!(2025-01-31 09:00 UTC), Rating::Good),
        ("a#^c-1", datetime!(2025-02-01 09:00 UTC), Rating::Good),
    ]);
    let attributed = subjects(&[("a#^c-1", &["Biology"])]);

    let all = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);
    assert_eq!(
        (all[0].reviews, all[0].passed, all[0].retention),
        (3, 2, Some(2.0 / 3.0))
    );

    let recent = SubjectRetention::build(
        &log,
        &attributed,
        RetentionWindow::Trailing {
            today: date!(2025 - 02 - 01),
            days: 2,
        },
    );
    assert_eq!(
        (recent[0].reviews, recent[0].passed, recent[0].retention),
        (2, 2, Some(1.0))
    );

    let none = SubjectRetention::build(
        &log,
        &attributed,
        RetentionWindow::Trailing {
            today: date!(2025 - 02 - 01),
            days: 0,
        },
    );
    assert_eq!(none[0].reviews, 0);
    assert_eq!(none[0].retention, None);
}

#[test]
fn subject_retention_drops_a_review_written_twice() {
    let mut log = log(&[("a#^c-1", datetime!(2025-01-01 09:00 UTC), Rating::Again)]);
    let record = log.records().next().expect("one review").clone();
    log.push(record).expect("accepted");

    let rows = SubjectRetention::build(
        &log,
        &subjects(&[("a#^c-1", &["Biology"])]),
        RetentionWindow::AllTime,
    );
    assert_eq!((rows[0].reviews, rows[0].again), (1, 1));
}

#[test]
fn an_empty_attribution_has_no_rows() {
    let log = log(&[("a#^c-1", datetime!(2025-01-01 09:00 UTC), Rating::Good)]);
    let rows = SubjectRetention::build(&log, &BTreeMap::new(), RetentionWindow::AllTime);
    assert!(rows.is_empty());
}

#[test]
fn a_heatmap_review_at_utc_midnight_starts_its_day() {
    let log = log(&[
        ("a", datetime!(2025-03-02 23:59 UTC), Rating::Good),
        ("a", datetime!(2025-03-03 00:00 UTC), Rating::Again),
    ]);
    let heatmap = ActivityDay::heatmap(&log, 1, datetime!(2025-03-02 23:59 UTC));
    assert_eq!((heatmap[0].reviews, heatmap[0].passed), (1, 1));

    let next = ActivityDay::heatmap(&log, 1, datetime!(2025-03-03 00:00 UTC));
    assert_eq!((next[0].reviews, next[0].again), (1, 1));
}

#[test]
fn the_heatmap_does_not_depend_on_the_wall_clock() {
    let log = log(&[("a", datetime!(2025-03-01 09:00 UTC), Rating::Good)]);
    let early = ActivityDay::heatmap(&log, 3, datetime!(2025-03-05 00:00 UTC));
    let late = ActivityDay::heatmap(&log, 3, datetime!(2025-03-05 23:59 UTC));
    assert_eq!(early, late);

    // A window longer than the log's history is still one entry per day.
    let long = ActivityDay::heatmap(&log, 400, datetime!(2025-03-05 00:00 UTC));
    assert_eq!(long.len(), 400);
    assert_eq!(long[0].date + Duration::days(399), date!(2025 - 03 - 05));
}
