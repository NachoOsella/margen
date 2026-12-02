use std::collections::{BTreeMap, BTreeSet};

use time::{Date, Duration};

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
}
