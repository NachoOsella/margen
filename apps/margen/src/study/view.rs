//! The session overlay: a card, its answer, four rating buttons and the end-of-session summary,
//! and the planner with exams, progress and the subject filter.

use core_review::{PlanStatus, Rating, format_date};
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, row, spacer, text, text_input};

use super::{ExamRow, Mode, Overlay, Overview, Pending, RATINGS, Scope, Session, Summary};
use crate::State;
use crate::i18n::{self, Msg};
use crate::theme::{self, Theme};

const WIDTH: f32 = 640.0;
const RATING_NAMES: [Msg; 4] = [
    Msg::StudyAgain,
    Msg::StudyHard,
    Msg::StudyGood,
    Msg::StudyEasy,
];

/// Most of the failed cards the planner lists.
const FAILED_SHOWN: usize = 5;

pub fn view(theme: &Theme, state: &State) -> El {
    let body = match &state.study.overlay {
        Some(Overlay::Loading(scope)) => {
            message(theme, i18n::t(Msg::StudyLoading), &scope_label(scope))
        }
        Some(Overlay::Empty {
            scope,
            later,
            skipped,
        }) => empty(theme, scope, *later, *skipped),
        Some(Overlay::Error(error)) => message(theme, i18n::t(Msg::StudyCouldNotStart), error),
        Some(Overlay::Card(session)) => card(
            theme,
            session,
            state.study.current_pending(),
            state.study.save_error.as_deref(),
        ),
        Some(Overlay::Summary(summary)) => summary_view(theme, summary, state),
        Some(Overlay::Planner) => planner(theme, state),
        None => el(),
    };
    let panel = col()
        .key("study:modal")
        .role("dialog")
        .label(i18n::t(Msg::StudySession))
        .modal_tx(true, |state: &mut State, _: &mut Tx| state.close_study())
        .w(WIDTH)
        .max_h(560.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .shadow(2.0, 24.0, Color::BLACK.alpha(0.4))
        .child(body);
    col()
        .key("study:overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(panel)
}

fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Note(path) => path.clone(),
        Scope::Vault => i18n::t(Msg::StudyWholeVault).to_owned(),
        Scope::Subject(subject) => subject.to_string(),
        Scope::Exam(exam) => exam.name.clone(),
    }
}

fn mode_label(mode: Mode) -> &'static str {
    i18n::t(match mode {
        Mode::Review => Msg::StudyReview,
        Mode::Quick => Msg::StudyQuickReview,
        Mode::Mock => Msg::StudyMockExam,
    })
}

fn message(theme: &Theme, title: &str, detail: &str) -> El {
    col()
        .w_full()
        .px(24.0)
        .py(24.0)
        .gap(8.0)
        .child(text(title).font(theme.ui(600.0)).color(theme.text_normal))
        .child(
            text(detail)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
        .child(close_button(theme, i18n::t(Msg::Close)))
}

fn empty(theme: &Theme, scope: &Scope, later: usize, skipped: usize) -> El {
    let mut detail = if later > 0 {
        i18n::fill(Msg::StudyNothingDue, &later.to_string())
    } else {
        i18n::t(match scope {
            Scope::Note(_) => Msg::StudyNoteHasNoCards,
            Scope::Vault => Msg::StudyVaultHasNoCards,
            Scope::Subject(_) | Scope::Exam(_) => Msg::StudySubjectHasNoCards,
        })
        .to_owned()
    };
    if skipped > 0 {
        detail.push(' ');
        detail.push_str(&i18n::fill(Msg::StudyNotesUnread, &skipped.to_string()));
    }
    message(theme, i18n::t(Msg::StudyNoCards), &detail).key("study:empty")
}

fn progress(theme: &Theme, session: &Session) -> El {
    let shown = (session.index + 1).min(session.cards.len());
    let fraction = shown.saturating_sub(1) as f32 / session.cards.len().max(1) as f32;
    let mut heading = row()
        .w_full()
        .gap(8.0)
        .child(
            text(format!("{shown} / {}", session.cards.len()))
                .key("study:progress")
                .font(theme.ui(500.0))
                .color(theme.text_faint),
        )
        .child(spacer());
    if session.mode != Mode::Review {
        heading = heading.child(
            text(mode_label(session.mode))
                .key("study:mode")
                .font(theme.ui(500.0))
                .color(theme.accent),
        );
    }
    if let Some(seconds) = session.remaining {
        heading = heading.child(
            text(format!("{}:{:02}", seconds / 60, seconds % 60))
                .key("study:timer")
                .font(theme.ui(500.0))
                .color(theme.text_muted),
        );
    }
    col().w_full().gap(6.0).child(heading).child(
        el().w_full()
            .h(3.0)
            .radius(2.0)
            .fill(theme.item_hover)
            .child(el().w_frac(fraction).h(3.0).radius(2.0).fill(theme.accent)),
    )
}

fn card(
    theme: &Theme,
    session: &Session,
    pending: Option<&Pending>,
    save_error: Option<&str>,
) -> El {
    let Some(current) = session.current() else {
        return message(theme, i18n::t(Msg::StudyNoCard), "");
    };
    let mut body = col()
        .w_full()
        .px(24.0)
        .py(24.0)
        .gap(16.0)
        .child(progress(theme, session))
        .child(
            el().key("study:source")
                .role("link")
                .label(i18n::t(Msg::StudyOpenNote))
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_card_note(tx))
                .child(
                    text(current.note.clone())
                        .font(theme.ui(400.0))
                        .color(theme.text_faint)
                        .truncate(),
                ),
        )
        .child(
            text(current.front.clone())
                .key("study:front")
                .font(theme.note(500.0))
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        );
    if session.revealed {
        body = body
            .child(el().w_full().h(1.0).fill(theme.border))
            .child(
                text(current.back.clone())
                    .key("study:back")
                    .font(theme.note(400.0))
                    .color(theme.text_normal)
                    .w_full()
                    .wrap(),
            )
            .child(match pending {
                Some(pending) if pending.failed.is_none() => text(i18n::t(Msg::StudySaving))
                    .key("study:saving")
                    .font(theme.ui(500.0))
                    .color(theme.text_faint),
                _ => rating_row(theme),
            });
    } else {
        let label = i18n::t(Msg::StudyShowAnswer);
        body = body.child(
            el().key("study:reveal")
                .role("button")
                .label(label)
                .focusable(true)
                .autofocus()
                .w_full()
                .h(36.0)
                .radius(6.0)
                .center()
                .fill(theme.item_active)
                .hover_fill(theme.item_hover)
                .on_press(|state: &mut State| state.reveal_card())
                .child(
                    text(format!("{label}   space"))
                        .font(theme.ui(500.0))
                        .color(theme.text_normal),
                ),
        );
    }
    if session.dropped > 0 {
        body = body.child(warning_text(
            theme,
            &i18n::fill(Msg::StudyCardsLeft, &session.dropped.to_string()),
        ));
    }
    if let Some(error) = save_error {
        body = body.child(
            warning_text(theme, &i18n::fill(Msg::StudyReviewNotSaved, error))
                .key("study:save-error"),
        );
    }
    if pending.is_some_and(|pending| pending.failed.is_some()) {
        body = body.child(
            el().key("study:retry")
                .role("button")
                .label(i18n::t(Msg::StudyRetry))
                .focusable(true)
                .w_full()
                .h(32.0)
                .radius(6.0)
                .center()
                .fill(theme.item_hover)
                .hover_fill(theme.item_active)
                .on_press(|state: &mut State| state.retry_unsaved())
                .child(
                    text(format!("{}   r", i18n::t(Msg::StudyRetrySave)))
                        .font(theme.ui(500.0))
                        .color(theme.text_normal),
                ),
        );
    }
    body.child(
        text(i18n::t(Msg::StudyCardKeys))
            .font(theme.ui(400.0))
            .color(theme.text_faint),
    )
}

fn warning_text(theme: &Theme, message: &str) -> El {
    text(message)
        .font(theme.ui(400.0))
        .color(theme.warning)
        .w_full()
        .wrap()
}

fn rating_row(theme: &Theme) -> El {
    let mut buttons = row().w_full().gap(8.0);
    for (slot, rating) in RATINGS.into_iter().enumerate() {
        buttons = buttons.child(rating_button(theme, slot, rating));
    }
    buttons
}

fn rating_button(theme: &Theme, slot: usize, rating: Rating) -> El {
    let accent = match rating {
        Rating::Again => rune::color::hex("#e0605a").expect("valid hex"),
        Rating::Hard => theme.warning,
        Rating::Good => rune::color::hex("#4cb36b").expect("valid hex"),
        Rating::Easy => theme.accent,
    };
    let name = i18n::t(RATING_NAMES[slot]);
    col()
        .key(format!("study:rate:{}", rating.level()))
        .role("button")
        .label(name)
        .focusable(true)
        .grow(1.0)
        .h(48.0)
        .radius(6.0)
        .center()
        .gap(2.0)
        .fill(theme.item_hover)
        .border(1.0, theme.border)
        .hover_fill(theme.item_active)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.rate_card(rating, tx.clock()))
        .child(text(name).font(theme.ui(600.0)).color(accent))
        .child(
            text(rating.level().to_string())
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        )
}

fn count_row(theme: &Theme, label: &str, value: String) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(
            text(label)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .truncate(),
        )
        .child(spacer())
        .child(text(value).font(theme.ui(500.0)).color(theme.text_normal))
}

fn summary_view(theme: &Theme, summary: &Summary, state: &State) -> El {
    let title = if summary.mode == Mode::Mock {
        let right: usize = summary.results.iter().map(|(_, right, _)| right).sum();
        let asked = summary.total() + summary.unanswered;
        i18n::fill(Msg::StudyMockScore, &format!("{right} / {asked}"))
    } else {
        i18n::fill(Msg::StudyReviewed, &summary.total().to_string())
    };
    let mut body = col()
        .key("study:summary")
        .w_full()
        .px(24.0)
        .py(24.0)
        .gap(10.0)
        .child(text(title).font(theme.ui(600.0)).color(theme.text_normal));
    if summary.timed_out {
        body = body.child(warning_text(theme, i18n::t(Msg::StudyTimeUp)).key("study:time-up"));
    }
    if summary.mode == Mode::Mock {
        for (note, right, asked) in &summary.results {
            body = body.child(count_row(theme, note, format!("{right} / {asked}")));
        }
    } else {
        for (slot, count) in summary.rated.iter().enumerate() {
            body = body.child(count_row(
                theme,
                i18n::t(RATING_NAMES[slot]),
                count.to_string(),
            ));
        }
    }
    if summary.mode != Mode::Review {
        body = body.child(
            text(i18n::t(Msg::StudyScheduleUnchanged))
                .key("study:unscheduled")
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .w_full()
                .wrap(),
        );
    }
    if summary.dropped > 0 {
        body = body.child(warning_text(
            theme,
            &i18n::fill(Msg::StudyCardsLeft, &summary.dropped.to_string()),
        ));
    }
    if let Some(error) = &state.study.save_error {
        body = body.child(warning_text(
            theme,
            &i18n::fill(Msg::StudySomeNotSaved, error),
        ));
    }
    body.child(close_button(theme, i18n::t(Msg::StudyDone)))
}

fn close_button(theme: &Theme, label: &str) -> El {
    el().key("study:close")
        .role("button")
        .label(label)
        .focusable(true)
        .autofocus()
        .w_full()
        .h(32.0)
        .radius(6.0)
        .center()
        .fill(theme.item_hover)
        .hover_fill(theme.item_active)
        .on_press(|state: &mut State| state.close_study())
        .child(text(label).font(theme.ui(500.0)).color(theme.text_normal))
}

fn small_button(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .px(10.0)
        .h(26.0)
        .radius(5.0)
        .center()
        .fill(theme.item_hover)
        .hover_fill(theme.item_active)
        .on_press(press)
        .child(text(label).font(theme.ui(500.0)).color(theme.text_normal))
}

fn field(
    theme: &Theme,
    key: &str,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    on_edit: fn(&mut State) -> &mut TextEdit,
) -> El {
    text_input(edit, theme.ui(400.0))
        .key(key)
        .label(label)
        .single_line()
        .h(theme::CONTROL_HEIGHT)
        .grow(1.0)
        .min_w(0.0)
        .px(9.0)
        .py(5.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .placeholder(placeholder, theme.text_faint)
        .on_edit(on_edit)
}

fn section(theme: &Theme, title: &str) -> El {
    text(title)
        .font(theme.ui(600.0))
        .color(theme.text_normal)
        .mt(6.0)
}

fn planner(theme: &Theme, state: &State) -> El {
    let planner = &state.study.planner;
    let mut body = col()
        .key("study:planner")
        .w_full()
        .px(24.0)
        .py(20.0)
        .gap(10.0)
        .child(section(theme, i18n::t(Msg::StudyFilterTitle)))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    field(
                        theme,
                        "study:filter",
                        i18n::t(Msg::StudyFilterTitle),
                        i18n::t(Msg::StudyScopeExample),
                        &planner.filter,
                        |state| &mut state.study.planner.filter,
                    )
                    .autofocus()
                    .on_submit(|state: &mut State, _: &mut Tx| state.study_filter(Mode::Review)),
                )
                .child(small_button(
                    theme,
                    "study:filter-review",
                    i18n::t(Msg::StudyReview),
                    |state| state.study_filter(Mode::Review),
                ))
                .child(small_button(
                    theme,
                    "study:filter-quick",
                    i18n::t(Msg::StudyQuickReview),
                    |state| state.study_filter(Mode::Quick),
                )),
        )
        .child(section(theme, i18n::t(Msg::StudyExams)));
    match &planner.overview {
        None => {
            body = body.child(
                text(i18n::t(Msg::StudyLoading))
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
            );
        }
        Some(Err(error)) => body = body.child(warning_text(theme, error)),
        Some(Ok(overview)) => {
            if overview.exams.is_empty() {
                body = body.child(
                    text(i18n::t(Msg::StudyNoExams))
                        .font(theme.ui(400.0))
                        .color(theme.text_faint),
                );
            }
            for row in &overview.exams {
                body = body.child(exam_row(theme, row));
            }
        }
    }
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(field(
                theme,
                "study:exam-name",
                i18n::t(Msg::StudyExamName),
                i18n::t(Msg::StudyExamName),
                &planner.name,
                |state| &mut state.study.planner.name,
            ))
            .child(
                field(
                    theme,
                    "study:exam-date",
                    i18n::t(Msg::StudyExamDate),
                    "YYYY-MM-DD",
                    &planner.date,
                    |state| &mut state.study.planner.date,
                )
                .grow(0.4),
            ),
    );
    body = body.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                field(
                    theme,
                    "study:exam-scope",
                    i18n::t(Msg::StudyExamScope),
                    i18n::t(Msg::StudyScopeExample),
                    &planner.subject,
                    |state| &mut state.study.planner.subject,
                )
                .on_submit(|state: &mut State, _: &mut Tx| state.add_exam()),
            )
            .child(small_button(
                theme,
                "study:exam-add",
                i18n::t(Msg::StudyAddExam),
                |state| state.add_exam(),
            )),
    );
    if let Some(error) = &planner.error {
        body = body.child(warning_text(theme, error).key("study:planner-error"));
    }
    if let Some(Ok(overview)) = &planner.overview {
        body = body.child(progress_view(theme, overview));
    }
    body = body.child(close_button(theme, i18n::t(Msg::Close)).mt(6.0));
    col()
        .w_full()
        .max_h(560.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(body)
}

fn exam_row(theme: &Theme, row_data: &ExamRow) -> El {
    let exam = &row_data.exam;
    let plan = &row_data.plan;
    let when = match plan.status() {
        PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
        PlanStatus::Today => i18n::t(Msg::StudyExamToday).to_owned(),
        PlanStatus::Ahead => i18n::fill(Msg::StudyDaysLeft, &plan.days_left().to_string()),
    };
    let detail = format!(
        "{}  ·  {}  ·  {}  ·  {}",
        format_date(exam.date),
        when,
        i18n::fill(Msg::StudyNewPerDay, &plan.new_cards_per_day().to_string()),
        i18n::fill(Msg::StudyDueToday, &row_data.due_today.to_string()),
    );
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(exam.name.clone())
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .truncate(),
        )
        .child(
            text(exam.subject.to_string())
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .truncate(),
        )
        .child(
            text(detail)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        );
    if !plan.is_feasible() {
        let warning = match plan.status() {
            PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
            PlanStatus::Today | PlanStatus::Ahead => {
                i18n::fill(Msg::StudyBehind, &plan.new_cards.to_string())
            }
        };
        info = info.child(warning_text(theme, &warning).key(format!("study:behind:{}", exam.id)));
    }
    let study = exam.clone();
    let mock = exam.clone();
    let id = exam.id.clone();
    row()
        .key(format!("study:exam:{}", exam.id))
        .w_full()
        .gap(8.0)
        .items_center()
        .child(info)
        .child(small_button(
            theme,
            format!("study:exam-review:{}", exam.id),
            i18n::t(Msg::StudyReview),
            move |state| state.start_study(Scope::Exam(study.clone())),
        ))
        .child(small_button(
            theme,
            format!("study:exam-mock:{}", exam.id),
            i18n::t(Msg::StudyMockExam),
            move |state| state.start_session(Scope::Exam(mock.clone()), Mode::Mock),
        ))
        .child(small_button(
            theme,
            format!("study:exam-remove:{}", exam.id),
            i18n::t(Msg::Delete),
            move |state| state.remove_exam(&id),
        ))
}

fn progress_view(theme: &Theme, overview: &Overview) -> El {
    let progress = &overview.progress;
    let retention = progress
        .retention
        .map_or_else(|| "-".to_owned(), |share| format!("{:.0}%", share * 100.0));
    let mut body = col()
        .key("study:stats")
        .w_full()
        .gap(6.0)
        .child(section(theme, i18n::t(Msg::StudyProgress)))
        .child(count_row(
            theme,
            i18n::t(Msg::StudyStreak),
            progress.streak.to_string(),
        ))
        .child(count_row(
            theme,
            i18n::t(Msg::StudyReviewsToday),
            progress.reviews_today.to_string(),
        ))
        .child(count_row(theme, i18n::t(Msg::StudyRetention), retention))
        .child(count_row(
            theme,
            i18n::t(Msg::StudyCardStates),
            format!(
                "{} / {} / {}",
                progress.new, progress.learning, progress.mature
            ),
        ));
    if !progress.failed.is_empty() {
        body = body.child(
            text(i18n::t(Msg::StudyMostFailed))
                .font(theme.ui(500.0))
                .color(theme.text_muted),
        );
        for (card, count) in progress.failed.iter().take(FAILED_SHOWN) {
            let note = card.split("#^").next().unwrap_or(card);
            body = body.child(count_row(theme, note, count.to_string()));
        }
    }
    body
}

/// The bar shown while a rating is not in the log, whether or not the overlay is open. It stays
/// until the worker writes the rating or the user discards it.
pub fn unsaved_bar(theme: &Theme, state: &State) -> Option<El> {
    let (count, writing) = state.study.unsaved();
    if count == 0 {
        return None;
    }
    let count_text = count.to_string();
    let label = if writing {
        i18n::fill(Msg::StudySavingRatings, &count_text)
    } else if state.study.close_when_saved.is_some() {
        i18n::fill(Msg::StudyUnsavedClosing, &count_text)
    } else {
        i18n::fill(Msg::StudyUnsavedRatings, &count_text)
    };
    Some(
        row()
            .key("study:unsaved")
            .role("status")
            .label(i18n::t(Msg::StudyUnsavedTitle))
            .pin(Some(12.0), None, None, Some(12.0))
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .fill(theme.bg_secondary)
            .border(1.0, theme.warning)
            .child(text(label).font(theme.ui(500.0)).color(theme.warning))
            .child(small_button(
                theme,
                "study:unsaved-retry",
                i18n::t(Msg::StudyRetry),
                |state| state.retry_unsaved(),
            ))
            .child(small_button(
                theme,
                "study:unsaved-discard",
                i18n::t(Msg::StudyDiscard),
                |state| state.discard_unsaved(),
            )),
    )
}
