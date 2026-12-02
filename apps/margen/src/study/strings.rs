//! Localized text for Study mode, composed from the [`crate::i18n`] catalog.
//!
//! The views and the planner stay free of English: this module names the ratings and the session
//! modes, labels a scope with the words the user wrote, formats the session header, the mock exam
//! countdown and score, the exam countdown and plan line, the counts a session reports, the
//! unsaved ratings bar, and the labels of the study settings. Every helper reads the active
//! language, so a caller never picks one.

// The views and the settings page call these as they are updated; until then a helper without a
// caller is staged text, not dead weight. Remove this once every helper has its caller.
#![allow(dead_code)]

use core_review::{ExamPlan, PlanStatus, Rating};

use super::{Mode, RATINGS, Scope};
use crate::i18n::{self, Msg};

/// The name of a rating.
pub fn rating_name(rating: Rating) -> &'static str {
    i18n::t(match rating {
        Rating::Again => Msg::StudyAgain,
        Rating::Hard => Msg::StudyHard,
        Rating::Good => Msg::StudyGood,
        Rating::Easy => Msg::StudyEasy,
    })
}

/// The name of the rating bound to key `1` through `4`, and empty when `slot` has no rating.
pub fn rating_at(slot: usize) -> &'static str {
    RATINGS.get(slot).copied().map_or("", rating_name)
}

/// The name of a session mode.
pub fn mode_name(mode: Mode) -> &'static str {
    i18n::t(match mode {
        Mode::Review => Msg::StudyReview,
        Mode::Quick => Msg::StudyQuickReview,
        Mode::Mock => Msg::StudyMockExam,
    })
}

/// Which notes a session draws from: the note path, the whole vault, or the subject the user
/// wrote, as it reads back.
pub fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Note(path) => path.clone(),
        Scope::Vault => i18n::t(Msg::StudyWholeVault).to_owned(),
        Scope::Subject(subject) => subject.to_string(),
        Scope::Exam(exam) => exam.name.clone(),
    }
}

/// The card on screen and the size of the session, `1 / 12`.
pub fn progress(shown: usize, total: usize) -> String {
    format!("{shown} / {total}")
}

/// The mock exam countdown as minutes and seconds.
pub fn mock_timer(remaining: u64) -> String {
    format!("{}:{:02}", remaining / 60, remaining % 60)
}

/// The countdown with its label, for the timer's accessible name.
pub fn time_left(remaining: u64) -> String {
    i18n::fill(Msg::StudyTimeLeft, &mock_timer(remaining))
}

/// Right answers of the questions asked, `7 / 10`.
pub fn score(right: usize, asked: usize) -> String {
    format!("{right} / {asked}")
}

/// The mock exam's score line.
pub fn mock_score(right: usize, asked: usize) -> String {
    i18n::fill(Msg::StudyMockScore, &score(right, asked))
}

/// How many cards the session or the summary rated.
pub fn reviewed(count: usize) -> String {
    counted(count, Msg::StudyReviewedOne, Msg::StudyReviewed)
}

/// The exam countdown: the date passed, today, or the days left.
pub fn exam_countdown(plan: &ExamPlan) -> String {
    match plan.status() {
        PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
        PlanStatus::Today => i18n::t(Msg::StudyExamToday).to_owned(),
        PlanStatus::Ahead => days_left(plan.days_left()),
    }
}

/// One exam row: the date, the countdown, the pace the plan needs and today's workload.
pub fn exam_detail(date: &str, countdown: &str, new_per_day: &str, due_today: &str) -> String {
    format!("{date}  ·  {countdown}  ·  {new_per_day}  ·  {due_today}")
}

/// Whole days from today to an exam.
pub fn days_left(days: i64) -> String {
    let days = days.max(0);
    i18n::fill(
        if days == 1 {
            Msg::StudyDaysLeftOne
        } else {
            Msg::StudyDaysLeft
        },
        &days.to_string(),
    )
}

/// The new cards an exam's plan asks for each day.
pub fn new_per_day(count: usize) -> String {
    i18n::fill(Msg::StudyNewPerDay, &count.to_string())
}

/// The reviews due today among an exam's cards.
pub fn due_today(count: usize) -> String {
    i18n::fill(Msg::StudyDueToday, &count.to_string())
}

/// The new cards an exam's plan cannot fit before its date.
pub fn behind_plan(count: usize) -> String {
    counted(count, Msg::StudyBehindOne, Msg::StudyBehind)
}

/// What an empty session explains: the reviewed cards waiting for a later day, or why the scope
/// holds no card.
pub fn nothing_due(later: usize) -> String {
    counted(later, Msg::StudyNothingDueOne, Msg::StudyNothingDue)
}

/// The notes a load could not read.
pub fn notes_skipped(count: usize) -> String {
    counted(count, Msg::StudyNotesUnreadOne, Msg::StudyNotesUnread)
}

/// The cards that left a session because their note changed.
pub fn cards_left(count: usize) -> String {
    counted(count, Msg::StudyCardsLeftOne, Msg::StudyCardsLeft)
}

/// The due cards of the vault.
pub fn due_count(count: usize) -> String {
    i18n::fill(Msg::StudyDueCount, &count.to_string())
}

/// The new cards of the vault.
pub fn new_count(count: usize) -> String {
    i18n::fill(Msg::StudyNewCount, &count.to_string())
}

/// The reviewed cards of the vault that are not due today.
pub fn later_count(count: usize) -> String {
    i18n::fill(Msg::StudyLaterCount, &count.to_string())
}

/// The ratings the worker is writing.
pub fn saving_ratings(count: usize) -> String {
    counted(count, Msg::StudySavingRatingOne, Msg::StudySavingRatings)
}

/// The ratings a close or quit is waiting for.
pub fn unsaved_closing(count: usize) -> String {
    counted(count, Msg::StudyUnsavedClosingOne, Msg::StudyUnsavedClosing)
}

/// The ratings that are not in the log.
pub fn unsaved_ratings(count: usize) -> String {
    counted(count, Msg::StudyUnsavedRatingOne, Msg::StudyUnsavedRatings)
}

/// The unsaved bar's accessible name.
pub fn unsaved_title(count: usize) -> &'static str {
    i18n::t(if count == 1 {
        Msg::StudyUnsavedTitleOne
    } else {
        Msg::StudyUnsavedTitle
    })
}

/// The unsaved ratings bar's text: while the worker writes them, while a close or quit waits for
/// them, or while they only sit in memory.
pub fn unsaved_banner(count: usize, writing: bool, closing: bool) -> String {
    if writing {
        saving_ratings(count)
    } else if closing {
        unsaved_closing(count)
    } else {
        unsaved_ratings(count)
    }
}

/// The reveal button: its label and the key that also shows the answer.
pub fn reveal_button() -> String {
    format!(
        "{}   {}",
        i18n::t(Msg::StudyShowAnswer),
        i18n::t(Msg::StudyKeySpace)
    )
}

/// The retry button: its label and the key that also retries. The key itself is a letter.
pub fn retry_button() -> String {
    format!("{}   r", i18n::t(Msg::StudyRetrySave))
}

/// A retention share as a whole percentage, or a dash when nothing was reviewed.
pub fn retention(share: Option<f64>) -> String {
    share.map_or_else(|| "-".to_owned(), |share| percent(share * 100.0))
}

/// A whole percentage, as the settings slider shows it.
pub fn percent(value: f64) -> String {
    format!("{value:.0}%")
}

/// A number of cards, singular when it is one.
pub fn cards(count: usize) -> String {
    counted(count, Msg::StudyCardOne, Msg::StudyCardMany)
}

/// The cards in each state: new, learning and mature.
pub fn card_states(new: usize, learning: usize, mature: usize) -> String {
    format!("{new} / {learning} / {mature}")
}

/// The study settings page and section title.
pub fn settings_title() -> &'static str {
    i18n::t(Msg::StudySettingsTitle)
}

/// The daily new cards row and its help text.
pub fn daily_new_cards_label() -> &'static str {
    i18n::t(Msg::StudyDailyNewCards)
}

pub fn daily_new_cards_help() -> &'static str {
    i18n::t(Msg::StudyDailyNewCardsHelp)
}

/// The target retention row and its help text.
pub fn target_retention_label() -> &'static str {
    i18n::t(Msg::StudyTargetRetention)
}

pub fn target_retention_help() -> &'static str {
    i18n::t(Msg::StudyTargetRetentionHelp)
}

/// The final-week exam retention row and its help text.
pub fn exam_retention_label() -> &'static str {
    i18n::t(Msg::StudyExamRetention)
}

pub fn exam_retention_help() -> &'static str {
    i18n::t(Msg::StudyExamRetentionHelp)
}

/// The note under the retention rows and its title.
pub fn retention_note() -> &'static str {
    i18n::t(Msg::StudyRetentionNote)
}

pub fn retention_note_title() -> &'static str {
    i18n::t(Msg::StudyRetentionNoteTitle)
}

/// The label of the question side of a card.
pub fn question_label() -> &'static str {
    i18n::t(Msg::StudyQuestion)
}

/// The label of the answer side of a card.
pub fn answer_label() -> &'static str {
    i18n::t(Msg::StudyAnswer)
}

/// The label of a cloze card.
pub fn cloze_label() -> &'static str {
    i18n::t(Msg::StudyCloze)
}

/// The accessible name of a cloze gap.
pub fn cloze_blank_label() -> &'static str {
    i18n::t(Msg::StudyClozeBlank)
}

fn counted(count: usize, one: Msg, many: Msg) -> String {
    i18n::fill(if count == 1 { one } else { many }, &count.to_string())
}

#[cfg(test)]
mod tests {
    use core_review::{Exam, Subject, parse_date};

    use super::*;
    use crate::i18n::{Lang, active};

    fn in_language(lang: Lang, check: impl FnOnce()) {
        let previous = active();
        i18n::set(language(lang));
        check();
        i18n::set(language(previous));
    }

    fn language(lang: Lang) -> core_config::Language {
        match lang {
            Lang::En => core_config::Language::En,
            Lang::Es => core_config::Language::Es,
        }
    }

    #[test]
    fn ratings_and_modes_read_in_both_languages() {
        in_language(Lang::En, || {
            assert_eq!(rating_name(Rating::Again), "Again");
            assert_eq!(rating_name(Rating::Hard), "Hard");
            assert_eq!(rating_name(Rating::Good), "Good");
            assert_eq!(rating_name(Rating::Easy), "Easy");
            assert_eq!(rating_at(0), "Again");
            assert_eq!(rating_at(3), "Easy");
            assert_eq!(rating_at(9), "", "a key without a rating names nothing");
            assert_eq!(mode_name(Mode::Review), "Review");
            assert_eq!(mode_name(Mode::Quick), "Quick review");
            assert_eq!(mode_name(Mode::Mock), "Mock exam");
        });
        in_language(Lang::Es, || {
            assert_eq!(rating_name(Rating::Again), "Otra vez");
            assert_eq!(rating_name(Rating::Hard), "Difícil");
            assert_eq!(rating_name(Rating::Good), "Bien");
            assert_eq!(rating_name(Rating::Easy), "Fácil");
            assert_eq!(rating_at(2), "Bien");
            assert_eq!(mode_name(Mode::Review), "Repasar");
            assert_eq!(mode_name(Mode::Quick), "Repaso rápido");
            assert_eq!(mode_name(Mode::Mock), "Simulacro");
        });
    }

    #[test]
    fn counts_pick_the_singular_when_there_is_one() {
        in_language(Lang::En, || {
            assert_eq!(reviewed(1), "Reviewed 1 card");
            assert_eq!(reviewed(2), "Reviewed 2 cards");
            assert_eq!(cards(1), "1 card");
            assert_eq!(cards(0), "0 cards");
            assert_eq!(days_left(1), "1 day left");
            assert_eq!(days_left(5), "5 days left");
            assert_eq!(days_left(-2), "0 days left");
            assert_eq!(
                nothing_due(1),
                "Nothing is due. 1 reviewed card is scheduled for later."
            );
            assert_eq!(notes_skipped(1), "1 note could not be read.");
            assert_eq!(
                cards_left(1),
                "1 card left the session because its note changed."
            );
            assert_eq!(
                behind_plan(1),
                "Behind plan: 1 new card will not fit the daily limit before the exam."
            );
            assert_eq!(new_per_day(20), "20 new a day");
            assert_eq!(due_today(4), "4 due today");
            assert_eq!(due_count(2), "2 due");
            assert_eq!(new_count(5), "5 new");
            assert_eq!(later_count(3), "3 later");
        });
        in_language(Lang::Es, || {
            assert_eq!(reviewed(1), "1 tarjeta repasada");
            assert_eq!(reviewed(2), "2 tarjetas repasadas");
            assert_eq!(cards(1), "1 tarjeta");
            assert_eq!(cards(3), "3 tarjetas");
            assert_eq!(days_left(1), "Queda 1 día");
            assert_eq!(days_left(5), "Faltan 5 días");
            assert_eq!(
                nothing_due(1),
                "No hay nada pendiente. 1 tarjeta repasada está programada para más adelante."
            );
            assert_eq!(notes_skipped(1), "No se pudo leer 1 nota.");
            assert_eq!(
                cards_left(1),
                "1 tarjeta salió de la sesión porque su nota cambió."
            );
            assert_eq!(new_per_day(20), "20 nuevas por día");
            assert_eq!(due_today(4), "4 pendientes hoy");
            assert_eq!(later_count(3), "3 más adelante");
        });
    }

    #[test]
    fn the_session_header_and_the_mock_exam_format_their_numbers() {
        assert_eq!(progress(1, 12), "1 / 12");
        assert_eq!(mock_timer(0), "0:00");
        assert_eq!(mock_timer(65), "1:05");
        assert_eq!(mock_timer(600), "10:00");
        assert_eq!(score(7, 10), "7 / 10");
        in_language(Lang::En, || {
            assert_eq!(mock_score(7, 10), "Score: 7 / 10");
            assert_eq!(time_left(65), "1:05 left");
        });
        in_language(Lang::Es, || {
            assert_eq!(mock_score(7, 10), "Resultado: 7 / 10");
            assert_eq!(time_left(65), "Queda 1:05");
        });
    }

    #[test]
    fn the_exam_countdown_and_detail_read_in_both_languages() {
        let today = parse_date("2026-03-10").expect("a date");
        let plan = |date: &str| {
            let exam_date = parse_date(date).expect("a date");
            ExamPlan::new(
                &[],
                &std::collections::BTreeMap::new(),
                today,
                exam_date,
                core_review::PlanConfig::default(),
            )
        };
        in_language(Lang::En, || {
            assert_eq!(exam_countdown(&plan("2026-03-11")), "1 day left");
            assert_eq!(exam_countdown(&plan("2026-03-15")), "5 days left");
            assert_eq!(exam_countdown(&plan("2026-03-10")), "Today");
            assert_eq!(
                exam_countdown(&plan("2026-03-09")),
                "The exam date has passed"
            );
        });
        in_language(Lang::Es, || {
            assert_eq!(exam_countdown(&plan("2026-03-11")), "Queda 1 día");
            assert_eq!(exam_countdown(&plan("2026-03-15")), "Faltan 5 días");
            assert_eq!(exam_countdown(&plan("2026-03-10")), "Hoy");
            assert_eq!(
                exam_countdown(&plan("2026-03-09")),
                "La fecha del examen ya pasó"
            );
        });
        assert_eq!(
            exam_detail("2026-03-15", "5 days left", "20 new a day", "4 due today"),
            "2026-03-15  ·  5 days left  ·  20 new a day  ·  4 due today"
        );
    }

    #[test]
    fn scope_labels_use_the_words_the_user_wrote() {
        let exam = Exam {
            id: "1".to_owned(),
            name: "Final".to_owned(),
            date: parse_date("2026-03-10").expect("a date"),
            subject: Subject::default(),
            priority_notes: Vec::new(),
        };
        in_language(Lang::En, || {
            assert_eq!(
                scope_label(&Scope::Note("Notes/Locks.md".to_owned())),
                "Notes/Locks.md"
            );
            assert_eq!(scope_label(&Scope::Vault), "Whole vault");
            assert_eq!(
                scope_label(&Scope::Subject(Subject::parse("Bio/, #exam"))),
                "Bio/, #exam"
            );
            assert_eq!(scope_label(&Scope::Exam(exam.clone())), "Final");
        });
        in_language(Lang::Es, || {
            assert_eq!(scope_label(&Scope::Vault), "Toda la bóveda");
        });
    }

    #[test]
    fn the_unsaved_bar_names_the_count_and_what_waits() {
        in_language(Lang::En, || {
            assert_eq!(saving_ratings(1), "Saving 1 study rating");
            assert_eq!(saving_ratings(2), "Saving 2 study ratings");
            assert_eq!(unsaved_ratings(1), "1 study rating is not saved");
            assert_eq!(unsaved_ratings(2), "2 study ratings are not saved");
            assert_eq!(
                unsaved_closing(1),
                "1 study rating is not saved. The window closes when it is."
            );
            assert_eq!(unsaved_title(1), "Unsaved study rating");
            assert_eq!(unsaved_title(2), "Unsaved study ratings");
            assert_eq!(unsaved_banner(1, true, false), "Saving 1 study rating");
            assert_eq!(
                unsaved_banner(1, false, true),
                "1 study rating is not saved. The window closes when it is."
            );
            assert_eq!(
                unsaved_banner(2, false, false),
                "2 study ratings are not saved"
            );
        });
        in_language(Lang::Es, || {
            assert_eq!(saving_ratings(1), "Guardando 1 calificación de estudio");
            assert_eq!(
                unsaved_ratings(2),
                "2 calificaciones de estudio no están guardadas"
            );
            assert_eq!(unsaved_title(1), "Calificación de estudio sin guardar");
            assert_eq!(
                unsaved_banner(1, false, true),
                "1 calificación de estudio no está guardada. La ventana se cierra cuando lo esté."
            );
        });
    }

    #[test]
    fn the_card_buttons_carry_their_key_hint() {
        in_language(Lang::En, || {
            assert_eq!(reveal_button(), "Show answer   space");
            assert_eq!(retry_button(), "Retry save   r");
        });
        in_language(Lang::Es, || {
            assert_eq!(reveal_button(), "Mostrar respuesta   espacio");
            assert_eq!(retry_button(), "Reintentar guardado   r");
        });
    }

    #[test]
    fn retention_and_the_settings_labels_read_in_both_languages() {
        assert_eq!(retention(None), "-");
        assert_eq!(retention(Some(0.874)), "87%");
        assert_eq!(percent(90.0), "90%");
        assert_eq!(card_states(12, 3, 40), "12 / 3 / 40");
        in_language(Lang::En, || {
            assert_eq!(settings_title(), "Study");
            assert_eq!(daily_new_cards_label(), "New cards per day");
            assert_eq!(target_retention_label(), "Desired retention");
            assert_eq!(exam_retention_label(), "Final-week exam retention");
            for text in [
                daily_new_cards_help(),
                target_retention_help(),
                exam_retention_help(),
                retention_note(),
                retention_note_title(),
            ] {
                assert!(!text.is_empty());
            }
            assert_eq!(question_label(), "Question");
            assert_eq!(answer_label(), "Answer");
            assert_eq!(cloze_label(), "Cloze");
            assert_eq!(cloze_blank_label(), "Hidden text");
        });
        in_language(Lang::Es, || {
            assert_eq!(settings_title(), "Estudio");
            assert_eq!(daily_new_cards_label(), "Tarjetas nuevas al día");
            assert_eq!(target_retention_label(), "Retención deseada");
            assert_eq!(
                exam_retention_label(),
                "Retención del examen en la última semana"
            );
            assert_eq!(
                retention_note_title(),
                "Cómo programa las tarjetas el modo Estudio"
            );
            assert!(retention_note().contains("repasos"));
            assert_eq!(question_label(), "Pregunta");
            assert_eq!(answer_label(), "Respuesta");
            assert_eq!(cloze_label(), "Huecos");
            assert_eq!(cloze_blank_label(), "Texto oculto");
        });
    }
}
