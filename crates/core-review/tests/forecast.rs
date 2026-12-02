use core_review::{CardId, CardState, FORECAST_DAYS, ForecastDay};
use std::collections::BTreeMap;
use time::macros::{date, datetime};
use time::{Duration, OffsetDateTime, UtcOffset};

fn state(due: OffsetDateTime) -> CardState {
    CardState {
        stability: 1.0,
        difficulty: 5.0,
        reps: 1,
        lapses: 0,
        due,
        last_review: due - Duration::days(1),
    }
}

fn states(entries: &[(&str, OffsetDateTime)]) -> BTreeMap<CardId, CardState> {
    entries
        .iter()
        .map(|(card, due)| ((*card).to_owned(), state(*due)))
        .collect()
}

fn ids(names: &[&str]) -> Vec<CardId> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn the_forecast_places_each_card_on_its_utc_day() {
    let states = states(&[
        ("Overdue.md#^c-1", datetime!(2025-01-03 23:59 UTC)),
        ("Midnight.md#^c-2", datetime!(2025-01-05 00:00 UTC)),
        ("Late.md#^c-3", datetime!(2025-01-05 23:59 UTC)),
        ("Tomorrow.md#^c-4", datetime!(2025-01-06 00:00 UTC)),
        ("Last.md#^c-5", datetime!(2025-01-08 23:59 UTC)),
        ("Later.md#^c-6", datetime!(2025-01-09 00:00 UTC)),
    ]);
    let cards = ids(&[
        "Overdue.md#^c-1",
        "Midnight.md#^c-2",
        "Late.md#^c-3",
        "Tomorrow.md#^c-4",
        "Last.md#^c-5",
        "Later.md#^c-6",
    ]);

    let forecast = ForecastDay::build(&cards, &states, datetime!(2025-01-05 12:00 UTC), 4);

    assert_eq!(
        forecast.iter().map(|day| day.date).collect::<Vec<_>>(),
        [
            date!(2025 - 01 - 05),
            date!(2025 - 01 - 06),
            date!(2025 - 01 - 07),
            date!(2025 - 01 - 08),
        ]
    );
    assert_eq!((forecast[0].overdue, forecast[0].due), (1, 2));
    assert_eq!((forecast[1].overdue, forecast[1].due), (0, 1));
    assert_eq!((forecast[2].overdue, forecast[2].due), (0, 0));
    assert_eq!((forecast[3].overdue, forecast[3].due), (0, 1));
}

#[test]
fn the_forecast_rolls_every_overdue_card_onto_the_first_day() {
    let states = states(&[
        ("A.md#^c-1", datetime!(2024-12-01 09:00 UTC)),
        ("B.md#^c-2", datetime!(2024-12-31 23:59 UTC)),
        ("C.md#^c-3", datetime!(2025-01-01 00:00 UTC)),
    ]);
    let cards = ids(&["A.md#^c-1", "B.md#^c-2", "C.md#^c-3"]);

    let forecast = ForecastDay::build(&cards, &states, datetime!(2025-01-10 12:00 UTC), 3);

    assert_eq!((forecast[0].overdue, forecast[0].due), (3, 0));
    assert_eq!(forecast[1].overdue, 0);
    assert_eq!(forecast[2].overdue, 0);
}

#[test]
fn a_zero_day_forecast_is_empty() {
    let states = states(&[("A.md#^c-1", datetime!(2025-01-01 09:00 UTC))]);
    assert!(
        ForecastDay::build(
            &ids(&["A.md#^c-1"]),
            &states,
            datetime!(2025-01-02 00:00 UTC),
            0
        )
        .is_empty()
    );
}

#[test]
fn cards_beyond_the_horizon_are_left_out() {
    let states = states(&[
        ("Today.md#^c-1", datetime!(2025-01-05 09:00 UTC)),
        ("Horizon.md#^c-2", datetime!(2025-01-07 09:00 UTC)),
        ("Beyond.md#^c-3", datetime!(2025-01-08 09:00 UTC)),
    ]);
    let cards = ids(&["Today.md#^c-1", "Horizon.md#^c-2", "Beyond.md#^c-3"]);

    let forecast = ForecastDay::build(&cards, &states, datetime!(2025-01-05 00:00 UTC), 3);
    assert_eq!(
        forecast.iter().map(|day| day.due).collect::<Vec<_>>(),
        [1, 0, 1]
    );
}

#[test]
fn the_forecast_ignores_states_outside_the_scope_and_repeated_ids() {
    let states = states(&[
        ("A.md#^c-1", datetime!(2025-01-05 09:00 UTC)),
        ("Gone.md#^c-9", datetime!(2025-01-05 10:00 UTC)),
    ]);
    let cards = ids(&["A.md#^c-1", "A.md#^c-1"]);

    let forecast = ForecastDay::build(&cards, &states, datetime!(2025-01-05 00:00 UTC), 1);
    assert_eq!((forecast[0].overdue, forecast[0].due), (0, 1));
}

#[test]
fn new_cards_are_not_forecast() {
    let forecast = ForecastDay::build(
        &ids(&["New.md#^c-1"]),
        &BTreeMap::new(),
        datetime!(2025-01-05 00:00 UTC),
        FORECAST_DAYS,
    );
    assert_eq!(forecast.len(), FORECAST_DAYS);
    assert!(forecast.iter().all(|day| day.due == 0 && day.overdue == 0));
    assert_eq!(forecast[0].date, date!(2025 - 01 - 05));
    assert_eq!(
        forecast[FORECAST_DAYS - 1].date,
        date!(2025 - 01 - 05) + Duration::days(29)
    );
}

#[test]
fn the_forecast_uses_the_utc_date_of_now() {
    let states = states(&[("A.md#^c-1", datetime!(2025-01-06 04:00 UTC))]);
    let cards = ids(&["A.md#^c-1"]);
    // 23:00 on the fifth in UTC-5 is already the sixth in UTC.
    let now = datetime!(2025-01-06 04:00 UTC).to_offset(UtcOffset::from_hms(-5, 0, 0).unwrap());

    let forecast = ForecastDay::build(&cards, &states, now, 1);
    assert_eq!(forecast[0].date, date!(2025 - 01 - 06));
    assert_eq!((forecast[0].overdue, forecast[0].due), (0, 1));
}

#[test]
fn the_forecast_does_not_depend_on_the_time_of_day() {
    let states = states(&[("A.md#^c-1", datetime!(2025-01-07 09:00 UTC))]);
    let cards = ids(&["A.md#^c-1"]);
    let early = ForecastDay::build(&cards, &states, datetime!(2025-01-05 00:00 UTC), 3);
    let late = ForecastDay::build(&cards, &states, datetime!(2025-01-05 23:59 UTC), 3);
    assert_eq!(early, late);
}
