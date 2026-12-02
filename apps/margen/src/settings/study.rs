//! Study settings: the daily new-card limit and the FSRS retention targets.
//!
//! The page is ready to be mounted as a Study section of the settings modal; until the nav has
//! that section nothing calls [`view`]. The labels are English until `i18n` carries them.

use rune::{El, col, text};

use crate::State;
use crate::settings::controls::{self, Slider};
use crate::theme::{self, Theme};

const NEW_CARDS_PER_DAY: [&str; 2] = ["study", "new_cards_per_day"];
const DESIRED_RETENTION: [&str; 2] = ["study", "desired_retention"];
const EXAM_RETENTION: [&str; 2] = ["study", "exam_retention"];

const DAILY_NEW_CARDS: &str = "New cards per day";
const DAILY_NEW_CARDS_HELP: &str = "New cards a review session introduces in one day.";
const DESIRED_RETENTION_LABEL: &str = "Desired retention";
const DESIRED_RETENTION_HELP: &str = "How much you aim to remember when a card comes due. A higher target means shorter intervals and more reviews.";
const EXAM_RETENTION_LABEL: &str = "Final-week exam retention";
const EXAM_RETENTION_HELP: &str =
    "Target for the last week before an exam. It is never lower than the desired retention.";
const INFO_TITLE: &str = "How Study schedules cards";
const INFO_BODY: &str = "A session starts with the new cards still allowed today and then shows every card that is due. Desired retention is the share of reviews you want to remember when a card comes back. In the final week before an exam the target rises to the exam retention so the last reviews land closer to the exam day.";

/// The Study settings section: three sliders and a card that explains how they interact.
#[allow(dead_code)]
pub fn view(theme: &Theme, state: &State) -> El {
    let study = &state.settings.config.study;
    let cards = study.new_cards_per_day as f32;
    let desired = percent(study.desired_retention);
    let exam = percent(study.exam_retention);
    col()
        .w_full()
        .child(controls::setting_row(
            theme,
            "new-cards-per-day",
            DAILY_NEW_CARDS,
            DAILY_NEW_CARDS_HELP,
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:new-cards-per-day",
                    label: DAILY_NEW_CARDS,
                    value: cards,
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    display: format!("{cards:.0} cards"),
                    enabled: true,
                },
                |state, value| {
                    state.preview_setting(|config| config.study.new_cards_per_day = count(value));
                },
                |state, value| {
                    let count = count(value);
                    state.set_setting(&NEW_CARDS_PER_DAY, (count as i64).into(), |config| {
                        config.study.new_cards_per_day = count;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "desired-retention",
            DESIRED_RETENTION_LABEL,
            DESIRED_RETENTION_HELP,
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:desired-retention",
                    label: DESIRED_RETENTION_LABEL,
                    value: desired,
                    min: 75.0,
                    max: 98.0,
                    step: 1.0,
                    display: format!("{desired:.0}%"),
                    enabled: true,
                },
                |state, value| {
                    state.preview_setting(|config| {
                        config.study.desired_retention = fraction(value);
                    });
                },
                |state, value| {
                    let retention = fraction(value);
                    state.set_setting(&DESIRED_RETENTION, retention.into(), |config| {
                        config.study.desired_retention = retention;
                    });
                },
            ),
        ))
        .child(controls::setting_row(
            theme,
            "exam-retention",
            EXAM_RETENTION_LABEL,
            EXAM_RETENTION_HELP,
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:exam-retention",
                    label: EXAM_RETENTION_LABEL,
                    value: exam,
                    min: 80.0,
                    max: 99.0,
                    step: 1.0,
                    display: format!("{exam:.0}%"),
                    enabled: true,
                },
                |state, value| {
                    state.preview_setting(|config| {
                        config.study.exam_retention = fraction(value);
                    });
                },
                |state, value| {
                    let retention = fraction(value);
                    state.set_setting(&EXAM_RETENTION, retention.into(), |config| {
                        config.study.exam_retention = retention;
                    });
                },
            ),
        ))
        .child(info_card(theme))
}

/// The stored retention as the whole percent the slider shows.
fn percent(retention: f64) -> f32 {
    (retention * 100.0).round() as f32
}

/// A whole percent from the slider as the fraction the settings file stores.
fn fraction(percent: f32) -> f64 {
    f64::from(percent) / 100.0
}

/// A slider value as a whole card count.
fn count(value: f32) -> usize {
    value.max(0.0).round() as usize
}

fn info_card(theme: &Theme) -> El {
    col()
        .key("settings:study:info")
        .w_full()
        .my(12.0)
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .radius(6.0)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .child(
            text(INFO_TITLE)
                .font(theme::settings_name())
                .color(theme.text_normal)
                .w_full(),
        )
        .child(
            text(INFO_BODY)
                .font(theme::settings_description())
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sliders_show_percentages_and_store_fractions() {
        assert_eq!(percent(0.90), 90.0);
        assert_eq!(percent(0.75), 75.0);
        assert_eq!(fraction(90.0), 0.90);
        assert_eq!(fraction(98.0), 0.98);
        assert_eq!(count(20.0), 20);
        assert_eq!(count(-5.0), 0);
    }
}
