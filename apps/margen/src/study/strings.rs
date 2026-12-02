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

use core_study::CardKind;

use super::store::{CardMaturity, DeckSummary};
use super::{Mode, RATINGS, Scope};
use crate::i18n::{self, Lang, Msg};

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

/// The activity heatmap's section title.
pub fn heatmap_title() -> &'static str {
    both("Activity", "Actividad")
}

/// The activity heatmap's headline: how many reviews the twelve weeks hold.
pub fn heatmap_summary(reviews: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} {} en 12 semanas",
            number(reviews),
            if reviews == 1 { "repaso" } else { "repasos" }
        ),
        Lang::En => format!(
            "{} {} in 12 weeks",
            number(reviews),
            if reviews == 1 { "review" } else { "reviews" }
        ),
    }
}

/// One heatmap cell's accessible name: its day and how many reviews it holds.
pub fn heatmap_day(date: &str, reviews: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{date}: {} {}",
            number(reviews),
            if reviews == 1 { "repaso" } else { "repasos" }
        ),
        Lang::En => format!(
            "{date}: {} {}",
            number(reviews),
            if reviews == 1 { "review" } else { "reviews" }
        ),
    }
}

/// The ends of the heatmap legend.
pub fn legend_less() -> &'static str {
    both("Less", "Menos")
}

pub fn legend_more() -> &'static str {
    both("More", "Más")
}

/// The title of the observed-retention table.
pub fn retention_by_subject_title() -> &'static str {
    both("Retention by subject", "Retención por materia")
}

/// The table's column headers.
pub fn subject_column() -> &'static str {
    both("Subject", "Materia")
}

pub fn reviews_column() -> &'static str {
    both("Reviews", "Repasos")
}

pub fn retention_column() -> &'static str {
    both("Retention", "Retención")
}

/// A subject's observed retention, or a dash before it has a review in the window.
pub fn observed_retention(share: Option<f64>) -> String {
    share.map_or_else(|| "\u{2014}".to_owned(), |share| percent(share * 100.0))
}

/// What the retention table says while no folder or exam names a subject.
pub fn retention_empty() -> &'static str {
    both(
        "Add an exam, or keep notes in folders, to compare retention by subject.",
        "Añade un examen o guarda notas en carpetas para comparar la retención por materia.",
    )
}

/// The subjects the retention table leaves out.
pub fn retention_more(count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!("y {} más", number(count)),
        Lang::En => format!("and {} more", number(count)),
    }
}

/// The workload forecast's section title.
pub fn forecast_title() -> &'static str {
    both("30-day workload", "Carga de 30 días")
}

/// The busiest day of the forecast and how many cards it holds.
pub fn forecast_peak(count: usize, day: &str) -> String {
    match i18n::active() {
        Lang::Es => format!("Máximo {} el {day}", number(count)),
        Lang::En => format!("Peak {} on {day}", number(count)),
    }
}

/// The cards due in the forecast window.
pub fn forecast_total(count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} {}",
            number(count),
            if count == 1 {
                "pendiente en 30 días"
            } else {
                "pendientes en 30 días"
            }
        ),
        Lang::En => format!("{} due in 30 days", number(count)),
    }
}

/// The cards already due before today, shown ahead of the forecast's first day.
pub fn forecast_overdue(count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} {}",
            number(count),
            if count == 1 { "atrasada" } else { "atrasadas" }
        ),
        Lang::En => format!("{} overdue", number(count)),
    }
}

/// What the forecast says when no card comes due in the window.
pub fn forecast_empty() -> &'static str {
    both(
        "Nothing is due in the next 30 days.",
        "No hay nada pendiente en los próximos 30 días.",
    )
}

/// One forecast bar's accessible name: its day and how many cards it holds.
pub fn forecast_day(date: &str, count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{date}: {} {}",
            number(count),
            if count == 1 {
                "pendiente"
            } else {
                "pendientes"
            }
        ),
        Lang::En => format!("{date}: {} due", number(count)),
    }
}

/// The label of the first forecast bar, the day the plan starts.
pub fn today_label() -> &'static str {
    i18n::t(Msg::StudyExamToday)
}

/// An exam's priority note count, as its row's badge reads.
pub fn priority_notes_badge(count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} {}",
            number(count),
            if count == 1 {
                "nota prioritaria"
            } else {
                "notas prioritarias"
            }
        ),
        Lang::En => format!(
            "{} {}",
            number(count),
            if count == 1 {
                "priority note"
            } else {
                "priority notes"
            }
        ),
    }
}

/// The planner's priority-notes field and its placeholder.
pub fn priority_notes_field() -> &'static str {
    both("Priority notes", "Notas prioritarias")
}

pub fn priority_notes_placeholder() -> &'static str {
    both("Cells.md, Locks.md", "Células.md, Cerraduras.md")
}

/// English or Spanish, whichever the thread is set to.
pub fn interval(days: u32) -> String {
    match days {
        0..=13 => format!("{days}d"),
        14..=59 => format!("{}{}", (days + 3) / 7, both("w", "sem")),
        60..=364 => format!("{}{}", (days + 15) / 30, both("mo", "m")),
        _ => {
            let years = f64::from(days) / 365.0;
            let value = format!("{years:.1}");
            format!("{}{}", value.trim_end_matches(".0"), both("y", "a"))
        }
    }
}

pub fn card_kind(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Line => both("Q&A", "Pregunta y respuesta"),
        CardKind::Reversed => both("Reversed", "Invertida"),
        CardKind::Multiline => both("Multiline", "Multilínea"),
        CardKind::Cloze => both("Cloze", "Completar"),
        CardKind::Heading => both("Heading", "Encabezado"),
    }
}

pub fn maturity(maturity: CardMaturity) -> &'static str {
    match maturity {
        CardMaturity::New => both("New", "Nueva"),
        CardMaturity::Learning => both("Learning", "En aprendizaje"),
        CardMaturity::Mature => both("Mature", "Madura"),
    }
}

pub fn skip_card() -> &'static str {
    both("Skip", "Posponer")
}

/// The hero line over the hub.
pub fn today_title() -> &'static str {
    both("Today's study", "Estudio de hoy")
}

/// The streak badge in the hub's hero strip.
pub fn streak_badge(days: u32) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "Racha de {} {}",
            number(days as usize),
            if days == 1 { "día" } else { "días" }
        ),
        Lang::En => format!("{}-day streak", number(days as usize)),
    }
}

/// The short labels of the four progress tiles.
pub fn kpi_streak() -> &'static str {
    both("Streak", "Racha")
}

pub fn kpi_today() -> &'static str {
    both("Reviewed today", "Repasadas hoy")
}

pub fn kpi_retention() -> &'static str {
    both("30-day retention", "Retención a 30 días")
}

pub fn kpi_maturity() -> &'static str {
    both("Card maturity", "Madurez")
}

/// A day count under the streak tile.
pub fn days_unit(days: u32) -> &'static str {
    match (i18n::active(), days == 1) {
        (Lang::Es, true) => "día",
        (Lang::Es, false) => "días",
        (Lang::En, true) => "day",
        (Lang::En, false) => "days",
    }
}

/// The share of the vault's cards that are mature, under the maturity tile.
pub fn mature_share(share: f64) -> String {
    match i18n::active() {
        Lang::Es => format!("{} maduras", percent(share * 100.0)),
        Lang::En => format!("{} mature", percent(share * 100.0)),
    }
}

/// One entry of the maturity legend: the count and the state.
pub fn maturity_count(count: usize, maturity: CardMaturity) -> String {
    let one = count == 1;
    let word = match (i18n::active(), maturity) {
        (Lang::En, CardMaturity::New) => "new",
        (Lang::En, CardMaturity::Learning) => "learning",
        (Lang::En, CardMaturity::Mature) => "mature",
        (Lang::Es, CardMaturity::New) => {
            if one {
                "nueva"
            } else {
                "nuevas"
            }
        }
        (Lang::Es, CardMaturity::Learning) => "en aprendizaje",
        (Lang::Es, CardMaturity::Mature) => {
            if one {
                "madura"
            } else {
                "maduras"
            }
        }
    };
    format!("{} {word}", number(count))
}

/// The days of the heatmap with at least one review.
pub fn active_days(active: usize, total: usize) -> String {
    format!("{} / {}", number(active), number(total))
}

pub fn active_days_label() -> &'static str {
    both("Active days", "Días activos")
}

pub fn best_day_label() -> &'static str {
    both("Best day", "Mejor día")
}

/// The weekday initials beside the heatmap rows, Monday first.
pub fn weekday_initial(index: usize) -> &'static str {
    const EN: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];
    const ES: [&str; 7] = ["L", "M", "X", "J", "V", "S", "D"];
    match i18n::active() {
        Lang::Es => ES[index % 7],
        Lang::En => EN[index % 7],
    }
}

/// The pill an exam shows inside its final week, with the retention the sessions aim for.
pub fn final_week(retention: f64) -> String {
    match i18n::active() {
        Lang::Es => format!("Última semana · {}", percent(retention * 100.0)),
        Lang::En => format!("Final week · {}", percent(retention * 100.0)),
    }
}

/// How much of an exam's scope has been studied at least once.
pub fn coverage(reviewed: usize, scope: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} de {} tarjetas estudiadas",
            number(reviewed),
            number(scope)
        ),
        Lang::En => format!("{} of {} cards studied", number(reviewed), number(scope)),
    }
}

/// The exam form's title, while adding and while editing.
pub fn new_exam_title() -> &'static str {
    both("New exam", "Nuevo examen")
}

pub fn editing_exam(name: &str) -> String {
    match i18n::active() {
        Lang::Es => format!("Editando «{name}»"),
        Lang::En => format!("Editing \u{201c}{name}\u{201d}"),
    }
}

/// An exam marker under the forecast: its name and date.
pub fn exam_marker(name: &str, date: &str) -> String {
    format!("{name} · {date}")
}

/// How many times a note's cards were rated Again.
pub fn failures(count: usize) -> String {
    match i18n::active() {
        Lang::Es => format!(
            "{} {}",
            number(count),
            if count == 1 { "fallo" } else { "fallos" }
        ),
        Lang::En => format!(
            "{} {}",
            number(count),
            if count == 1 { "lapse" } else { "lapses" }
        ),
    }
}

/// The summary's line over the headline.
pub fn session_complete() -> &'static str {
    both("Session complete", "Sesión completada")
}

/// The share of a session one rating took.
pub fn share(count: usize, total: usize) -> String {
    let total = total.max(1) as f64;
    format!(
        "{} · {}",
        number(count),
        percent(count as f64 * 100.0 / total)
    )
}

/// The retention targets in one line, for the study settings note.
pub fn retention_summary(desired: f64, exam: f64) -> String {
    let desired = percent(desired * 100.0);
    let exam = percent(exam.max(0.0) * 100.0);
    match i18n::active() {
        Lang::Es => format!(
            "Cada tarjeta vuelve cuando su recuerdo baja al {desired}; en la última semana antes de un examen, al {exam}."
        ),
        Lang::En => format!(
            "Each card comes back when its recall drops to {desired}; in the final week before an exam, to {exam}."
        ),
    }
}

pub fn hub_title() -> &'static str {
    both("Study Hub", "Centro de estudio")
}

pub fn open_hub() -> &'static str {
    both("Open Study Hub", "Abrir centro de estudio")
}

pub fn retry_quick() -> &'static str {
    both("Quick Review Again", "Repetir repaso rápido")
}

pub fn start_daily() -> &'static str {
    both("Start daily review", "Iniciar repaso diario")
}

pub fn edit_exam() -> &'static str {
    both("Edit", "Editar")
}

pub fn save_exam() -> &'static str {
    both("Save exam", "Guardar examen")
}

pub fn decks_title() -> &'static str {
    both("Decks", "Mazos")
}

pub fn root_deck() -> &'static str {
    both("Root notes", "Notas en la raíz")
}

pub fn deck_counts(deck: &DeckSummary) -> String {
    [
        cards(deck.total),
        due_count(deck.due),
        new_count(deck.new_cards),
    ]
    .join(" · ")
}

pub fn quick() -> &'static str {
    both("Quick", "Rápido")
}

fn both(english: &'static str, spanish: &'static str) -> &'static str {
    match i18n::active() {
        Lang::Es => spanish,
        Lang::En => english,
    }
}

/// A count with the active language's thousands separator.
fn number(count: usize) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(i18n::group_separator());
        }
        grouped.push(character);
    }
    grouped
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
    fn intervals_use_compact_localized_units() {
        let cases = [1, 3, 14, 90, 438];
        in_language(Lang::En, || {
            assert_eq!(cases.map(interval), ["1d", "3d", "2w", "3mo", "1.2y"])
        });
        in_language(Lang::Es, || {
            assert_eq!(cases.map(interval), ["1d", "3d", "2sem", "3m", "1.2a"])
        });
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

    #[test]
    fn the_progress_sections_read_in_both_languages() {
        in_language(Lang::En, || {
            assert_eq!(heatmap_title(), "Activity");
            assert_eq!(heatmap_summary(0), "0 reviews in 12 weeks");
            assert_eq!(heatmap_summary(1), "1 review in 12 weeks");
            assert_eq!(heatmap_summary(1240), "1,240 reviews in 12 weeks");
            assert_eq!(heatmap_day("2026-03-10", 3), "2026-03-10: 3 reviews");
            assert_eq!(heatmap_day("2026-03-10", 1), "2026-03-10: 1 review");
            assert_eq!((legend_less(), legend_more()), ("Less", "More"));
            assert_eq!(retention_by_subject_title(), "Retention by subject");
            assert_eq!(subject_column(), "Subject");
            assert_eq!(reviews_column(), "Reviews");
            assert_eq!(retention_column(), "Retention");
            assert_eq!(observed_retention(None), "\u{2014}");
            assert_eq!(observed_retention(Some(0.5)), "50%");
            assert_eq!(forecast_title(), "30-day workload");
            assert_eq!(forecast_peak(12, "2026-03-18"), "Peak 12 on 2026-03-18");
            assert_eq!(forecast_total(1240), "1,240 due in 30 days");
            assert_eq!(forecast_overdue(1), "1 overdue");
            assert_eq!(forecast_overdue(3), "3 overdue");
            assert_eq!(forecast_day("2026-03-10", 4), "2026-03-10: 4 due");
            assert_eq!(today_label(), "Today");
            assert_eq!(priority_notes_badge(1), "1 priority note");
            assert_eq!(priority_notes_badge(2), "2 priority notes");
            assert_eq!(priority_notes_field(), "Priority notes");
            assert_eq!(retention_more(2), "and 2 more");
            for text in [retention_empty(), forecast_empty()] {
                assert!(!text.is_empty());
            }
        });
        in_language(Lang::Es, || {
            assert_eq!(heatmap_title(), "Actividad");
            assert_eq!(heatmap_summary(0), "0 repasos en 12 semanas");
            assert_eq!(heatmap_summary(1), "1 repaso en 12 semanas");
            assert_eq!(heatmap_summary(1240), "1.240 repasos en 12 semanas");
            assert_eq!(heatmap_day("2026-03-10", 3), "2026-03-10: 3 repasos");
            assert_eq!((legend_less(), legend_more()), ("Menos", "Más"));
            assert_eq!(retention_by_subject_title(), "Retención por materia");
            assert_eq!(subject_column(), "Materia");
            assert_eq!(reviews_column(), "Repasos");
            assert_eq!(retention_column(), "Retención");
            assert_eq!(observed_retention(None), "\u{2014}");
            assert_eq!(observed_retention(Some(0.5)), "50%");
            assert_eq!(forecast_title(), "Carga de 30 días");
            assert_eq!(forecast_peak(12, "2026-03-18"), "Máximo 12 el 2026-03-18");
            assert_eq!(forecast_total(1240), "1.240 pendientes en 30 días");
            assert_eq!(forecast_total(1), "1 pendiente en 30 días");
            assert_eq!(forecast_overdue(1), "1 atrasada");
            assert_eq!(forecast_overdue(3), "3 atrasadas");
            assert_eq!(forecast_day("2026-03-10", 4), "2026-03-10: 4 pendientes");
            assert_eq!(forecast_day("2026-03-10", 1), "2026-03-10: 1 pendiente");
            assert_eq!(today_label(), "Hoy");
            assert_eq!(priority_notes_badge(1), "1 nota prioritaria");
            assert_eq!(priority_notes_badge(2), "2 notas prioritarias");
            assert_eq!(priority_notes_field(), "Notas prioritarias");
            assert_eq!(retention_more(2), "y 2 más");
            assert!(retention_empty().contains("examen"));
            assert!(forecast_empty().contains("pendiente"));
        });
    }
}
