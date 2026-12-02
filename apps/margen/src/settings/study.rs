//! Study settings: the daily new-card limit and the FSRS retention targets.

use rune::{El, col, el, text};

use crate::State;
use crate::settings::controls::{self, Slider};
use crate::study::strings;
use crate::theme::Theme;

const NEW_CARDS_PER_DAY: [&str; 2] = ["study", "new_cards_per_day"];
const DESIRED_RETENTION: [&str; 2] = ["study", "desired_retention"];
const EXAM_RETENTION: [&str; 2] = ["study", "exam_retention"];

/// The Study settings section: three sliders in a card and a note that explains them.
pub fn view(theme: &Theme, state: &State) -> El {
    let study = &state.settings.config.study;
    let cards = study.new_cards_per_day as f32;
    let desired = percent(study.desired_retention);
    let exam = percent(study.exam_retention);

    let limits = controls::card(theme)
        .child(controls::setting_row(
            theme,
            "new-cards-per-day",
            strings::daily_new_cards_label(),
            strings::daily_new_cards_help(),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:new-cards-per-day",
                    label: strings::daily_new_cards_label(),
                    value: cards,
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    display: strings::cards(study.new_cards_per_day),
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
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "desired-retention",
            strings::target_retention_label(),
            strings::target_retention_help(),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:desired-retention",
                    label: strings::target_retention_label(),
                    value: desired,
                    min: 75.0,
                    max: 98.0,
                    step: 1.0,
                    display: strings::percent(f64::from(desired)),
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
        .child(separator(theme))
        .child(controls::setting_row(
            theme,
            "exam-retention",
            strings::exam_retention_label(),
            strings::exam_retention_help(),
            controls::slider(
                theme,
                Slider {
                    key: "settings:slider:exam-retention",
                    label: strings::exam_retention_label(),
                    value: exam,
                    min: 80.0,
                    max: 99.0,
                    step: 1.0,
                    display: strings::percent(f64::from(exam)),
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
        ));

    col()
        .w_full()
        .gap(14.0)
        .child(limits)
        .child(info_card(theme))
}

fn separator(theme: &Theme) -> El {
    el().w_full().h(1.0).fill(theme.border)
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
    controls::card(theme)
        .key("settings:study:info")
        .px(14.0)
        .py(12.0)
        .gap(4.0)
        .fill(theme.bg_secondary)
        .child(
            text(strings::retention_note_title())
                .font(theme.ui(600.0))
                .color(theme.text_normal)
                .w_full(),
        )
        .child(
            text(strings::retention_note())
                .font(theme.ui_at(12.0, 400.0).lh(17.0))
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
