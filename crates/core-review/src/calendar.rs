//! The exam calendar: one month of days, with the cards each day carries and the exams dated on
//! it.
//!
//! The grid is ISO: weeks start on Monday, and the month's first week and last week are filled
//! with the neighbouring months' days so every row is complete. A month therefore takes 35 or 42
//! cells. Nothing here reads the clock: the caller passes the day it shows as today.

use std::collections::BTreeMap;

use time::{Date, Duration, Month};

use crate::Exam;
use crate::forecast::ForecastDay;

/// One exam on a calendar day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarExam {
    /// The exam id, so a day can open the exam it names.
    pub id: String,
    pub name: String,
    /// Whole days from today: zero on the exam day, negative once it has passed.
    pub days_until: i64,
}

/// One cell of the calendar grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarDay {
    pub date: Date,
    /// Whether the day belongs to the month being shown. The leading and trailing cells of the
    /// grid come from the neighbouring months.
    pub in_month: bool,
    pub is_today: bool,
    /// Cards due that day. Overdue cards are counted on the day they are worked, which is the
    /// first forecast day.
    pub due_cards: usize,
    /// New cards the day introduces. [`ForecastDay`] folds new cards into `due`, so this stays
    /// zero until the forecast counts them apart.
    pub new_cards: usize,
    /// Exams dated on the day, in name order.
    pub exams: Vec<CalendarExam>,
}

/// One month of the calendar: 35 or 42 cells, from the Monday of the first ISO week to the Sunday
/// of the last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalendarMonth {
    pub year: i32,
    pub month: u8,
    pub days: Vec<CalendarDay>,
}

/// The month `delta` months after `(year, month)`, crossing year boundaries in either direction.
///
/// `month` is 1 to 12; a value outside that range is clamped, so a caller that miscounts an index
/// still gets a real month back.
///
/// ```
/// use core_review::shift_month;
///
/// assert_eq!(shift_month(2025, 12, 1), (2026, 1));
/// assert_eq!(shift_month(2026, 1, -1), (2025, 12));
/// assert_eq!(shift_month(2026, 1, -13), (2024, 12));
/// ```
pub fn shift_month(year: i32, month: u8, delta: i32) -> (i32, u8) {
    let month = month.clamp(1, 12);
    let index = i64::from(year) * 12 + i64::from(month) - 1 + i64::from(delta);
    let shifted = index.div_euclid(12);
    let shifted_month = index.rem_euclid(12) + 1;
    // `time::Date` stops at year 9999, so the fallback only matters for absurd input.
    (i32::try_from(shifted).unwrap_or(year), shifted_month as u8)
}

/// The calendar for `year` and `month`, with `today` marked and the exams dated on each day.
///
/// `exams` is the active list, as [`Exam::parse_all`](crate::Exam::parse_all) returns it; an exam
/// outside the grid is not shown, and one already past keeps a negative `days_until`.
pub fn build_exam_calendar(
    year: i32,
    month: u8,
    today: Date,
    exams: &[Exam],
    forecast: &[ForecastDay],
) -> CalendarMonth {
    let month = month.clamp(1, 12);
    let empty = CalendarMonth {
        year,
        month,
        days: Vec::new(),
    };
    let Some(month_value) = Month::try_from(month).ok() else {
        return empty;
    };
    let Ok(first) = Date::from_calendar_date(year, month_value, 1) else {
        return empty;
    };
    let leading = i64::from(first.weekday().number_days_from_monday());
    let Some(start) = first.checked_sub(Duration::days(leading)) else {
        return empty;
    };
    let days_in_month = days_in_month(first.year(), month);
    let cells = if leading as usize + days_in_month <= 35 {
        35
    } else {
        42
    };

    // Several forecast entries may name the same day; the calendar shows the sum.
    let mut due_cards: BTreeMap<Date, usize> = BTreeMap::new();
    for day in forecast {
        *due_cards.entry(day.date).or_default() += day.due + day.overdue;
    }
    let mut exams_by_date: BTreeMap<Date, Vec<&Exam>> = BTreeMap::new();
    for exam in exams {
        exams_by_date.entry(exam.date).or_default().push(exam);
    }

    let mut days = Vec::with_capacity(cells);
    let mut date = start;
    for _ in 0..cells {
        let mut dated: Vec<CalendarExam> = exams_by_date
            .get(&date)
            .map(|exams| {
                exams
                    .iter()
                    .map(|exam| CalendarExam {
                        id: exam.id.clone(),
                        name: exam.name.clone(),
                        days_until: (exam.date - today).whole_days(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        dated.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        days.push(CalendarDay {
            date,
            in_month: date.year() == first.year() && date.month() == first.month(),
            is_today: date == today,
            due_cards: due_cards.get(&date).copied().unwrap_or_default(),
            new_cards: 0,
            exams: dated,
        });
        let Some(next) = date.next_day() else {
            break;
        };
        date = next;
    }
    CalendarMonth { year, month, days }
}

/// Days in the month `month` of `year`.
fn days_in_month(year: i32, month: u8) -> usize {
    let next = match month {
        12 => Date::from_calendar_date(year + 1, Month::January, 1).ok(),
        _ => Month::try_from(month + 1)
            .ok()
            .and_then(|next| Date::from_calendar_date(year, next, 1).ok()),
    };
    match next.and_then(|next| next.previous_day()) {
        Some(last) => last.day() as usize,
        None => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Subject;
    use time::macros::date;

    fn exam(id: &str, name: &str, day: Date) -> Exam {
        Exam {
            id: id.to_owned(),
            name: name.to_owned(),
            date: day,
            subject: Subject::default(),
            priority_notes: Vec::new(),
        }
    }

    fn forecast(day: Date, overdue: usize, due: usize) -> ForecastDay {
        ForecastDay {
            date: day,
            overdue,
            due,
        }
    }

    fn day(month: &CalendarMonth, at: Date) -> &CalendarDay {
        month
            .days
            .iter()
            .find(|day| day.date == at)
            .unwrap_or_else(|| panic!("{at} is in the grid"))
    }

    #[test]
    fn february_2028_has_its_leap_day_in_a_five_week_grid() {
        let month = build_exam_calendar(2028, 2, date!(2028 - 02 - 10), &[], &[]);
        assert_eq!(month.year, 2028);
        assert_eq!(month.month, 2);
        assert_eq!(month.days.len(), 35, "Monday 31 January to Sunday 5 March");
        assert_eq!(month.days[0].date, date!(2028 - 01 - 31));
        assert_eq!(month.days[34].date, date!(2028 - 03 - 05));
        assert_eq!(
            month.days.iter().filter(|day| day.in_month).count(),
            29,
            "2028 is a leap year"
        );
        assert!(day(&month, date!(2028 - 02 - 29)).in_month);
        assert!(!day(&month, date!(2028 - 01 - 31)).in_month);
        assert!(day(&month, date!(2028 - 02 - 10)).is_today);
    }

    #[test]
    fn a_month_that_spills_over_six_weeks_uses_42_cells() {
        let month = build_exam_calendar(2026, 3, date!(2026 - 03 - 10), &[], &[]);
        assert_eq!(month.days.len(), 42, "March 2026 starts on a Sunday");
        assert_eq!(month.days[0].date, date!(2026 - 02 - 23));
        assert_eq!(month.days[6].date, date!(2026 - 03 - 01));
        assert_eq!(month.days[41].date, date!(2026 - 04 - 05));
        assert_eq!(month.days.iter().filter(|day| day.in_month).count(), 31);
    }

    #[test]
    fn every_month_starts_and_ends_its_grid_on_a_monday_and_a_sunday() {
        for (year, month, expected) in [
            (2025, 12, 31),
            (2026, 1, 31),
            (2026, 2, 28),
            (2026, 8, 31),
            (2027, 11, 30),
        ] {
            let calendar = build_exam_calendar(year, month, date!(2026 - 01 - 01), &[], &[]);
            assert!(matches!(calendar.days.len(), 35 | 42), "{year}-{month}");
            assert_eq!(calendar.days[0].date.weekday(), time::Weekday::Monday);
            assert_eq!(
                calendar.days[calendar.days.len() - 1].date.weekday(),
                time::Weekday::Sunday
            );
            assert_eq!(
                calendar.days.iter().filter(|day| day.in_month).count(),
                expected,
                "{year}-{month}"
            );
        }
    }

    #[test]
    fn shift_month_crosses_years_and_clamps_invalid_months() {
        assert_eq!(shift_month(2025, 12, 1), (2026, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 1, -13), (2024, 12));
        assert_eq!(shift_month(2026, 6, 18), (2027, 12));
        assert_eq!(shift_month(2026, 6, 0), (2026, 6));
        assert_eq!(shift_month(2026, 0, 0), (2026, 1), "clamped up");
        assert_eq!(shift_month(2026, 13, 0), (2026, 12), "clamped down");
        assert_eq!(shift_month(2026, 1, -12), (2025, 1));
    }

    #[test]
    fn exams_and_the_forecast_land_on_their_days() {
        let today = date!(2026 - 03 - 10);
        let exams = [
            exam("past", "Old midterm", date!(2026 - 03 - 05)),
            exam("next", "Midterm", date!(2026 - 03 - 18)),
            exam("same", "Quiz", date!(2026 - 03 - 18)),
            exam("april", "Final", date!(2026 - 04 - 02)),
        ];
        let workload = [
            forecast(today, 1, 2),
            forecast(date!(2026 - 03 - 12), 0, 4),
            forecast(date!(2026 - 04 - 02), 0, 9),
        ];
        let month = build_exam_calendar(2026, 3, today, &exams, &workload);

        let first = day(&month, today);
        assert!(first.is_today);
        assert_eq!((first.due_cards, first.new_cards), (3, 0));
        assert!(first.exams.is_empty());

        let later = day(&month, date!(2026 - 03 - 12));
        assert!(!later.is_today);
        assert_eq!((later.due_cards, later.new_cards), (4, 0));

        let past = day(&month, date!(2026 - 03 - 05));
        assert_eq!(past.exams.len(), 1);
        assert_eq!(past.exams[0].name, "Old midterm");
        assert_eq!(past.exams[0].days_until, -5);
        assert_eq!(past.exams[0].id, "past");

        let midterm = day(&month, date!(2026 - 03 - 18));
        assert_eq!(
            midterm
                .exams
                .iter()
                .map(|exam| (exam.name.as_str(), exam.days_until))
                .collect::<Vec<_>>(),
            [("Midterm", 8), ("Quiz", 8)]
        );

        // The grid ends on Sunday 12 April, so the April exam and forecast day are shown.
        let april = day(&month, date!(2026 - 04 - 02));
        assert!(!april.in_month);
        assert_eq!(april.due_cards, 9);
        assert_eq!(april.exams.len(), 1);
        assert_eq!(april.exams[0].days_until, 23);
    }

    #[test]
    fn an_empty_forecast_leaves_every_day_at_zero() {
        let month = build_exam_calendar(2026, 3, date!(2026 - 03 - 10), &[], &[]);
        assert!(
            month
                .days
                .iter()
                .all(|day| day.due_cards == 0 && day.new_cards == 0 && day.exams.is_empty())
        );
    }

    #[test]
    fn an_impossible_year_returns_an_empty_month() {
        let month = build_exam_calendar(100_000, 1, date!(2026 - 03 - 10), &[], &[]);
        assert_eq!((month.year, month.month), (100_000, 1));
        assert!(month.days.is_empty());
    }
}
