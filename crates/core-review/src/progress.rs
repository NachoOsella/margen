use std::collections::{BTreeMap, BTreeSet};

use time::{Date, Duration, OffsetDateTime, UtcOffset};

use crate::CardId;
use crate::log::ReviewLog;
use crate::rating::Rating;
use crate::scheduler::CardState;

/// A card whose interval reached this many days is mature, as in Anki.
pub const MATURE_DAYS: i64 = 21;

/// Days of history that observed retention covers.
pub const RETENTION_DAYS: i64 = 30;

/// What the study history says about a set of cards, for the progress view.
///
/// ```
/// use core_review::{Progress, Rating, Record, ReviewLog, Scheduler};
/// use time::macros::{date, datetime};
///
/// let mut log = ReviewLog::new();
/// for (day, rating, id) in [(1, Rating::Good, "a"), (2, Rating::Again, "b"), (3, Rating::Good, "c")] {
///     let ts = datetime!(2025-01-01 09:00 UTC) + time::Duration::days(day - 1);
///     log.push(Record::new("N.md#^c-1", ts, rating, "laptop", id).unwrap()).unwrap();
/// }
/// let cards = ["N.md#^c-1".to_string(), "N.md#^c-2".to_string()];
/// let states = log.rebuild(&Scheduler::new());
/// let progress = Progress::build(&log, &states, &cards, date!(2025-01-03));
///
/// assert_eq!((progress.new, progress.learning, progress.mature), (1, 1, 0));
/// assert_eq!(progress.streak, 3);
/// assert_eq!(progress.reviews_today, 1);
/// assert_eq!(progress.retention, Some(0.5));
/// assert_eq!(progress.failed, [("N.md#^c-1".to_string(), 1)]);
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// Cards never reviewed.
    pub new: usize,
    /// Reviewed cards whose interval is shorter than [`MATURE_DAYS`].
    pub learning: usize,
    /// Reviewed cards whose interval is at least [`MATURE_DAYS`].
    pub mature: usize,
    /// Consecutive days with at least one review, ending today, or yesterday when today has
    /// none yet.
    pub streak: u32,
    /// Reviews of these cards today.
    pub reviews_today: usize,
    /// Share of reviews in the last [`RETENTION_DAYS`] days, after each card's first, that were
    /// not Again. `None` without such a review.
    pub retention: Option<f64>,
    /// Cards rated Again at least once, most failures first, then by id.
    pub failed: Vec<(CardId, usize)>,
}

impl Progress {
    /// The progress of `cards`, from the log they were rebuilt from. `today` is the user's date.
    /// Reviews of cards outside `cards` are ignored, and a review written twice counts once.
    pub fn build(
        log: &ReviewLog,
        states: &BTreeMap<CardId, CardState>,
        cards: &[CardId],
        today: Date,
    ) -> Self {
        let scope: BTreeSet<&str> = cards.iter().map(String::as_str).collect();
        let mut progress = Self::default();
        for card in &scope {
            match states.get(*card) {
                None => progress.new += 1,
                Some(state) if state.interval_days() >= MATURE_DAYS => progress.mature += 1,
                Some(_) => progress.learning += 1,
            }
        }

        let since = today - Duration::days(RETENTION_DAYS - 1);
        let mut days: BTreeSet<Date> = BTreeSet::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut failed: BTreeMap<&str, usize> = BTreeMap::new();
        let (mut recalled, mut recalls) = (0usize, 0usize);
        let mut replayed = None;
        for record in log.records() {
            if replayed == Some(record) || !scope.contains(record.card_id.as_str()) {
                continue;
            }
            replayed = Some(record);
            let day = record.ts.date();
            days.insert(day);
            if day == today {
                progress.reviews_today += 1;
            }
            if record.rating == Rating::Again {
                *failed.entry(record.card_id.as_str()).or_default() += 1;
            }
            let first = seen.insert(record.card_id.as_str());
            if !first && day >= since && day <= today {
                recalls += 1;
                recalled += usize::from(record.rating != Rating::Again);
            }
        }
        progress.retention = (recalls > 0).then(|| recalled as f64 / recalls as f64);

        let mut day = if days.contains(&today) {
            Some(today)
        } else {
            today.previous_day()
        };
        while let Some(current) = day.filter(|current| days.contains(current)) {
            progress.streak += 1;
            day = current.previous_day();
        }

        let mut failed: Vec<(CardId, usize)> = failed
            .into_iter()
            .map(|(card, count)| (card.to_owned(), count))
            .collect();
        failed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        progress.failed = failed;
        progress
    }
}

/// One UTC day of the activity heatmap.
///
/// The heatmap counts reviews by the UTC date their timestamp names, so a review at 23:59 belongs
/// to that day and one at 00:00 to the next. Ratings other than Again count as passed.
///
/// ```
/// use core_review::{ActivityDay, Rating, Record, ReviewLog};
/// use time::macros::datetime;
///
/// let mut log = ReviewLog::new();
/// for (index, rating) in [Rating::Good, Rating::Again, Rating::Easy].into_iter().enumerate() {
///     let ts = datetime!(2025-01-02 09:00 UTC) + time::Duration::days(index as i64);
///     log.push(Record::new("N.md#^c-1", ts, rating, "laptop", format!("r{index}")).unwrap())
///         .unwrap();
/// }
///
/// let heatmap = ActivityDay::heatmap(&log, 3, datetime!(2025-01-04 20:00 UTC));
/// assert_eq!(heatmap.len(), 3);
/// assert_eq!(heatmap[0].date, time::macros::date!(2025-01-02));
/// assert_eq!((heatmap[0].reviews, heatmap[0].again, heatmap[0].passed), (1, 0, 1));
/// assert_eq!((heatmap[1].reviews, heatmap[1].again, heatmap[1].passed), (1, 1, 0));
/// assert_eq!((heatmap[2].reviews, heatmap[2].again, heatmap[2].passed), (1, 0, 1));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityDay {
    /// The UTC day.
    pub date: Date,
    /// Reviews recorded that day.
    pub reviews: usize,
    /// Reviews rated Again.
    pub again: usize,
    /// Reviews rated Hard, Good or Easy.
    pub passed: usize,
}

impl ActivityDay {
    /// Daily review counts for the trailing `days` days ending on `now`'s UTC date, oldest
    /// first.
    ///
    /// The result holds one entry per day, with zero counts on days without reviews. A window of
    /// zero days is empty. Reviews after today's UTC date, and reviews before the window starts,
    /// are left out. A review written twice counts once, as in [`Progress::build`].
    pub fn heatmap(log: &ReviewLog, days: usize, now: OffsetDateTime) -> Vec<Self> {
        let today = utc_date(now);
        let Some(start) = window_start(today, days) else {
            return Vec::new();
        };

        let mut window = Vec::with_capacity(days);
        let mut date = start;
        while date <= today {
            window.push(Self {
                date,
                reviews: 0,
                again: 0,
                passed: 0,
            });
            match date.next_day() {
                Some(next) => date = next,
                None => break,
            }
        }

        let mut replayed = None;
        for record in log.records() {
            if replayed == Some(record) {
                continue;
            }
            replayed = Some(record);
            let offset = (record.ts.date() - start).whole_days();
            let Ok(offset) = usize::try_from(offset) else {
                continue;
            };
            let Some(day) = window.get_mut(offset) else {
                continue;
            };
            day.reviews += 1;
            if record.rating == Rating::Again {
                day.again += 1;
            } else {
                day.passed += 1;
            }
        }
        window
    }
}

/// The reviews a [`SubjectRetention`] row counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetentionWindow {
    /// Every review in the log.
    AllTime,
    /// The trailing `days` days ending on `today`, both ends included. A window of zero days
    /// holds no review.
    Trailing { today: Date, days: usize },
}

impl RetentionWindow {
    /// Whether a review recorded on `day` belongs to the window.
    fn contains(self, day: Date) -> bool {
        match self {
            Self::AllTime => true,
            Self::Trailing { today, days } => {
                let Some(start) = window_start(today, days) else {
                    return false;
                };
                (start..=today).contains(&day)
            }
        }
    }
}

/// Observed retention of one subject: the share of its reviews that were not Again.
///
/// Cards are attributed to subjects by the caller. A card can belong to more than one subject and
/// then counts for each of them once; a card without an attribution counts for none. The rows are
/// sorted by subject name, and a subject named in the attribution appears even before it has a
/// review, with `retention` left `None` instead of dividing by zero.
///
/// Unlike [`Progress::retention`], every review counts, including each card's first.
///
/// ```
/// use core_review::{Rating, Record, RetentionWindow, ReviewLog, SubjectRetention};
/// use std::collections::BTreeMap;
/// use time::macros::datetime;
///
/// let mut log = ReviewLog::new();
/// let cards = [
///     ("Bio/Cells.md#^c-1", Rating::Good),
///     ("Bio/Cells.md#^c-1", Rating::Again),
///     ("Chem/Atoms.md#^c-2", Rating::Easy),
/// ];
/// for (index, (card, rating)) in cards.into_iter().enumerate() {
///     let ts = datetime!(2025-01-01 09:00 UTC) + time::Duration::days(index as i64);
///     log.push(Record::new(card, ts, rating, "laptop", format!("r{index}")).unwrap())
///         .unwrap();
/// }
///
/// let subjects = BTreeMap::from([
///     ("Bio/Cells.md#^c-1".to_string(), vec!["Biology".to_string()]),
///     ("Chem/Atoms.md#^c-2".to_string(), vec!["Chemistry".to_string()]),
/// ]);
/// let rows = SubjectRetention::build(&log, &subjects, RetentionWindow::AllTime);
/// assert_eq!(rows.len(), 2);
/// assert_eq!((rows[0].subject.as_str(), rows[0].retention), ("Biology", Some(0.5)));
/// assert_eq!(
///     (rows[1].subject.as_str(), rows[1].retention),
///     ("Chemistry", Some(1.0))
/// );
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SubjectRetention {
    /// The subject the caller attributed cards to.
    pub subject: String,
    /// Reviews of the subject's cards in the window.
    pub reviews: usize,
    /// Those rated Again.
    pub again: usize,
    /// Those rated Hard, Good or Easy.
    pub passed: usize,
    /// `passed / reviews`, or `None` when the subject has no review in the window.
    pub retention: Option<f64>,
}

impl SubjectRetention {
    /// Build one row per subject named in `subjects`.
    ///
    /// `subjects` maps each card to the subjects it belongs to, as the caller resolved them from
    /// the card's note. Reviews of cards missing from the map are ignored. A review written twice
    /// counts once, as in [`Progress::build`].
    pub fn build(
        log: &ReviewLog,
        subjects: &BTreeMap<CardId, Vec<String>>,
        window: RetentionWindow,
    ) -> Vec<Self> {
        let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for subject in subjects.values().flatten() {
            counts.entry(subject.as_str()).or_default();
        }

        let mut replayed = None;
        for record in log.records() {
            if replayed == Some(record) {
                continue;
            }
            replayed = Some(record);
            if !window.contains(record.ts.date()) {
                continue;
            }
            let Some(subjects) = subjects.get(&record.card_id) else {
                continue;
            };
            let mut counted: BTreeSet<&str> = BTreeSet::new();
            for subject in subjects {
                if !counted.insert(subject.as_str()) {
                    continue;
                }
                let Some((reviews, passed)) = counts.get_mut(subject.as_str()) else {
                    continue;
                };
                *reviews += 1;
                *passed += usize::from(record.rating != Rating::Again);
            }
        }

        counts
            .into_iter()
            .map(|(subject, (reviews, passed))| Self {
                subject: subject.to_owned(),
                reviews,
                again: reviews - passed,
                passed,
                retention: (reviews > 0).then(|| passed as f64 / reviews as f64),
            })
            .collect()
    }
}

/// The UTC date of `now`. The log and the scheduler store UTC, so a window ends on that day.
fn utc_date(now: OffsetDateTime) -> Date {
    now.checked_to_offset(UtcOffset::UTC).unwrap_or(now).date()
}

/// The first day of the trailing `days` days ending on `today`, or `None` for an empty window.
fn window_start(today: Date, days: usize) -> Option<Date> {
    let span = i64::try_from(days.checked_sub(1)?).ok()?;
    today.checked_sub(Duration::days(span))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Record, Scheduler};
    use time::macros::{date, datetime};

    fn log(reviews: &[(&str, i64, Rating)]) -> ReviewLog {
        let mut log = ReviewLog::new();
        for (index, (card, day, rating)) in reviews.iter().enumerate() {
            let ts = datetime!(2025-03-01 10:00 UTC) + Duration::days(*day);
            let record = Record::new(*card, ts, *rating, "test", format!("r{index}")).unwrap();
            log.push(record).unwrap();
        }
        log
    }

    fn build(log: &ReviewLog, cards: &[&str], today: Date) -> Progress {
        let cards: Vec<CardId> = cards.iter().map(|card| (*card).to_owned()).collect();
        Progress::build(log, &log.rebuild(&Scheduler::new()), &cards, today)
    }

    #[test]
    fn the_streak_tolerates_a_day_not_yet_studied_but_stops_at_a_gap() {
        let log = log(&[
            ("a", 0, Rating::Good),
            ("a", 2, Rating::Good),
            ("a", 3, Rating::Good),
        ]);
        assert_eq!(build(&log, &["a"], date!(2025 - 03 - 04)).streak, 2);
        assert_eq!(build(&log, &["a"], date!(2025 - 03 - 05)).streak, 2);
        assert_eq!(build(&log, &["a"], date!(2025 - 03 - 06)).streak, 0);
    }

    #[test]
    fn cards_outside_the_scope_and_repeated_lines_do_not_count() {
        let mut log = log(&[("a", 0, Rating::Again), ("b", 0, Rating::Again)]);
        let again = log.records().next().unwrap().clone();
        log.push(again).unwrap();
        let progress = build(&log, &["a", "c"], date!(2025 - 03 - 01));
        assert_eq!(progress.reviews_today, 1);
        assert_eq!(progress.failed, [("a".to_owned(), 1)]);
        assert_eq!((progress.new, progress.learning), (1, 1));
        assert_eq!(progress.retention, None, "a first review is not a recall");
    }

    #[test]
    fn mature_cards_and_old_recalls() {
        let log = log(&[
            ("a", 0, Rating::Easy),
            ("a", 15, Rating::Easy),
            ("a", 80, Rating::Again),
            ("a", 81, Rating::Good),
        ]);
        let progress = build(&log, &["a"], date!(2025 - 05 - 21));
        assert_eq!(
            progress.retention,
            Some(0.5),
            "the day-15 recall is too old"
        );
        assert_eq!(
            build(&log, &["a"], date!(2025 - 03 - 16)).retention,
            Some(1.0)
        );

        let mature = super::tests::log(&[("a", 0, Rating::Easy), ("a", 15, Rating::Easy)]);
        let progress = build(&mature, &["a"], date!(2025 - 03 - 16));
        assert_eq!((progress.learning, progress.mature), (0, 1));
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
    fn the_heatmap_fills_a_trailing_window_oldest_first() {
        let log = log(&[
            ("a", 0, Rating::Good),
            ("a", 1, Rating::Again),
            ("b", 1, Rating::Easy),
            ("a", 3, Rating::Hard),
        ]);
        let heatmap = ActivityDay::heatmap(&log, 3, datetime!(2025-03-04 20:00 UTC));

        assert_eq!(heatmap.len(), 3);
        assert_eq!(heatmap[0].date, date!(2025 - 03 - 02));
        assert_eq!(
            (heatmap[0].reviews, heatmap[0].again, heatmap[0].passed),
            (2, 1, 1)
        );
        assert_eq!(heatmap[1].date, date!(2025 - 03 - 03));
        assert_eq!((heatmap[1].reviews, heatmap[1].again), (0, 0));
        assert_eq!(heatmap[2].date, date!(2025 - 03 - 04));
        assert_eq!(
            (heatmap[2].reviews, heatmap[2].again, heatmap[2].passed),
            (1, 0, 1)
        );
    }

    #[test]
    fn the_heatmap_is_empty_for_no_days_and_ignores_reviews_outside_the_window() {
        let log = log(&[("a", 0, Rating::Good), ("a", 40, Rating::Again)]);
        assert!(ActivityDay::heatmap(&log, 0, datetime!(2025-03-01 12:00 UTC)).is_empty());

        let heatmap = ActivityDay::heatmap(&log, 1, datetime!(2025-03-01 23:59 UTC));
        assert_eq!(heatmap.len(), 1);
        assert_eq!(heatmap[0].reviews, 1);

        let before = ActivityDay::heatmap(&log, 2, datetime!(2025-02-28 12:00 UTC));
        assert_eq!(
            before,
            [
                ActivityDay {
                    date: date!(2025 - 02 - 27),
                    reviews: 0,
                    again: 0,
                    passed: 0,
                },
                ActivityDay {
                    date: date!(2025 - 02 - 28),
                    reviews: 0,
                    again: 0,
                    passed: 0,
                }
            ]
        );
    }

    #[test]
    fn a_midnight_review_belongs_to_the_day_it_starts() {
        let log = log(&[("a", 2, Rating::Good)]);
        let late = datetime!(2025-03-02 23:59 UTC);
        let midnight = datetime!(2025-03-03 00:00 UTC);

        assert_eq!(ActivityDay::heatmap(&log, 1, late)[0].reviews, 0);
        let next = ActivityDay::heatmap(&log, 1, midnight);
        assert_eq!(next[0].date, date!(2025 - 03 - 03));
        assert_eq!(next[0].reviews, 1);
    }

    #[test]
    fn the_heatmap_window_ends_on_the_utc_date_of_now() {
        let log = log(&[("a", 3, Rating::Good)]);
        let instant = datetime!(2025-03-04 02:00 UTC);
        let local = instant.to_offset(time::UtcOffset::from_hms(-5, 0, 0).unwrap());
        assert_eq!(local.date(), date!(2025 - 03 - 03));

        let heatmap = ActivityDay::heatmap(&log, 1, local);
        assert_eq!(heatmap[0].date, date!(2025 - 03 - 04));
        assert_eq!(heatmap[0].reviews, 1);
    }

    #[test]
    fn a_repeated_line_counts_once_in_the_heatmap() {
        let mut log = log(&[("a", 0, Rating::Good)]);
        let record = log.records().next().unwrap().clone();
        log.push(record).unwrap();

        let heatmap = ActivityDay::heatmap(&log, 1, datetime!(2025-03-01 12:00 UTC));
        assert_eq!((heatmap[0].reviews, heatmap[0].passed), (1, 1));
    }

    #[test]
    fn subject_retention_counts_each_subject_of_a_card_once() {
        let log = log(&[
            ("a", 0, Rating::Good),
            ("a", 1, Rating::Again),
            ("b", 1, Rating::Easy),
            ("c", 2, Rating::Hard),
        ]);
        let attributed = subjects(&[
            ("a", &["Biology", "Biology", "Science"]),
            ("b", &["Biology"]),
            ("gone", &["Biology"]),
        ]);

        let rows = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);
        assert_eq!(
            rows.iter()
                .map(|row| row.subject.as_str())
                .collect::<Vec<_>>(),
            ["Biology", "Science"]
        );
        assert_eq!(
            (
                rows[0].reviews,
                rows[0].again,
                rows[0].passed,
                rows[0].retention
            ),
            (3, 1, 2, Some(2.0 / 3.0))
        );
        assert_eq!(
            (
                rows[1].reviews,
                rows[1].again,
                rows[1].passed,
                rows[1].retention
            ),
            (2, 1, 1, Some(0.5))
        );
        assert_eq!(
            rows.iter().map(|row| row.reviews).sum::<usize>(),
            5,
            "the card outside the map and the unknown subject are ignored"
        );
    }

    #[test]
    fn subject_retention_is_none_without_reviews() {
        let log = log(&[("a", 0, Rating::Good)]);
        let attributed = subjects(&[("a", &["Biology"]), ("b", &["Chemistry"])]);

        let rows = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);
        assert_eq!(rows[1].subject, "Chemistry");
        assert_eq!(rows[1].reviews, 0);
        assert_eq!(rows[1].retention, None);
        assert!(!rows[1].retention.is_some_and(f64::is_nan));
    }

    #[test]
    fn subject_retention_honors_a_trailing_window() {
        let log = log(&[
            ("a", 0, Rating::Again),
            ("a", 5, Rating::Good),
            ("a", 6, Rating::Good),
        ]);
        let attributed = subjects(&[("a", &["Biology"])]);

        let all = SubjectRetention::build(&log, &attributed, RetentionWindow::AllTime);
        assert_eq!(all[0].retention, Some(2.0 / 3.0));

        let recent = SubjectRetention::build(
            &log,
            &attributed,
            RetentionWindow::Trailing {
                today: date!(2025 - 03 - 07),
                days: 2,
            },
        );
        assert_eq!(
            (recent[0].reviews, recent[0].passed, recent[0].retention),
            (2, 2, Some(1.0))
        );

        let empty = SubjectRetention::build(
            &log,
            &attributed,
            RetentionWindow::Trailing {
                today: date!(2025 - 03 - 07),
                days: 0,
            },
        );
        assert_eq!(empty[0].reviews, 0);
        assert_eq!(empty[0].retention, None);
    }

    #[test]
    fn subject_retention_drops_a_review_written_twice() {
        let mut log = log(&[("a", 0, Rating::Again)]);
        let record = log.records().next().unwrap().clone();
        log.push(record).unwrap();

        let rows = SubjectRetention::build(
            &log,
            &subjects(&[("a", &["Biology"])]),
            RetentionWindow::AllTime,
        );
        assert_eq!((rows[0].reviews, rows[0].again), (1, 1));
    }
}
