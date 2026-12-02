//! The workload forecast: how many cards fall due on each of the coming days.

use std::collections::{BTreeMap, BTreeSet};

use time::{Date, OffsetDateTime, UtcOffset};

use crate::CardId;
use crate::scheduler::CardState;

/// Days of workload a forecast covers when the caller does not ask for another number, as in the
/// PRD.
pub const FORECAST_DAYS: usize = 30;

/// One UTC day of the workload forecast.
///
/// A card due before the day starts is overdue and is rolled onto the first day, where it is
/// counted apart from the cards scheduled for that day. A card whose due time lies on a later day
/// of the window is counted on that day. A card due at or after the end of the window is left out.
///
/// ```
/// use core_review::{ForecastDay, Rating, Record, ReviewLog, Scheduler};
/// use time::macros::{date, datetime};
///
/// let mut log = ReviewLog::new();
/// log.push(
///     Record::new(
///         "A.md#^c-1",
///         datetime!(2025-01-01 09:00 UTC),
///         Rating::Again,
///         "laptop",
///         "aa",
///     )
///     .unwrap(),
/// )
/// .unwrap();
/// let states = log.rebuild(&Scheduler::new());
/// let cards = ["A.md#^c-1".to_string()];
///
/// let forecast = ForecastDay::build(&cards, &states, datetime!(2025-01-05 12:00 UTC), 7);
/// assert_eq!(forecast.len(), 7);
/// assert_eq!(forecast[0].date, date!(2025-01-05));
/// assert_eq!((forecast[0].overdue, forecast[0].due), (1, 0));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForecastDay {
    /// The UTC day.
    pub date: Date,
    /// Cards already due before the day starts. Only the first day has any.
    pub overdue: usize,
    /// Cards whose due time falls in this day.
    pub due: usize,
}

impl ForecastDay {
    /// Forecast the days `0..days` from `now`'s UTC date, oldest first.
    ///
    /// `cards` is the forecast's scope, as in [`DailyQueue::build`](crate::DailyQueue::build): a
    /// state for a card outside it is ignored, and a repeated id counts once. Cards with no state
    /// are new and have no due time, so they are not forecast. A horizon of zero days is empty.
    pub fn build(
        cards: &[CardId],
        states: &BTreeMap<CardId, CardState>,
        now: OffsetDateTime,
        days: usize,
    ) -> Vec<Self> {
        if days == 0 {
            return Vec::new();
        }
        let today = now.checked_to_offset(UtcOffset::UTC).unwrap_or(now).date();
        let mut forecast = Vec::with_capacity(days);
        let mut date = today;
        for _ in 0..days {
            forecast.push(Self {
                date,
                overdue: 0,
                due: 0,
            });
            match date.next_day() {
                Some(next) => date = next,
                None => break,
            }
        }

        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for id in cards {
            if !seen.insert(id.as_str()) {
                continue;
            }
            let Some(state) = states.get(id) else {
                continue;
            };
            let due = state
                .due
                .checked_to_offset(UtcOffset::UTC)
                .unwrap_or(state.due)
                .date();
            let offset = (due - today).whole_days();
            if offset < 0 {
                forecast[0].overdue += 1;
                continue;
            }
            let Ok(offset) = usize::try_from(offset) else {
                continue;
            };
            if let Some(day) = forecast.get_mut(offset) {
                day.due += 1;
            }
        }
        forecast
    }
}
