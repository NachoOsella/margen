//! The study overlay: the session card with its answer and ratings, the end-of-session summary,
//! the planner with the subject filter, exams and progress, and the unsaved-ratings bar.
//!
//! Every screen shares one modal shape: a fixed header with the mode, the scope and the counters,
//! a body that scrolls, and a fixed action bar. Only the body scrolls, so a long answer never
//! pushes the rating buttons out of reach.

use core_review::{PlanStatus, Rating, format_date};
use rune::{
    Align, Color, El, Icon, ScrollSpec, TextEdit, Tx, col, el, icon, row, spacer, text, text_input,
};

use super::{ExamRow, Mode, Overlay, Overview, Pending, Planner, RATINGS, Scope, Session, Summary};
use crate::State;
use crate::i18n::{self, Msg};
use crate::icons;
use crate::theme::{self, Theme};

const WIDTH: f32 = 660.0;
const MAX_HEIGHT: f32 = 600.0;
/// How tall the body grows before it scrolls. The panel's own limit wins when a failure banner
/// and the ratings share the action bar.
const MAX_BODY: f32 = 500.0;
/// Padding around a modal's body and its action bar.
const PAD: f32 = 22.0;
/// Padding inside a card surface, and the corner everything shares.
const CARD_PAD: f32 = 16.0;
const RADIUS: f32 = 8.0;
/// The header row of every screen.
const HEADER_HEIGHT: f32 = 48.0;
const RATING_NAMES: [Msg; 4] = [
    Msg::StudyAgain,
    Msg::StudyHard,
    Msg::StudyGood,
    Msg::StudyEasy,
];

/// Most of the failed cards the planner lists.
const FAILED_SHOWN: usize = 5;

pub fn view(theme: &Theme, state: &State) -> El {
    let content = match &state.study.overlay {
        Some(Overlay::Loading(scope)) => notice(
            theme,
            "study:loading",
            i18n::t(Msg::StudyLoading),
            &scope_label(scope),
        ),
        Some(Overlay::Empty {
            scope,
            later,
            skipped,
        }) => empty(theme, scope, *later, *skipped),
        Some(Overlay::Error(error)) => notice(
            theme,
            "study:error",
            i18n::t(Msg::StudyCouldNotStart),
            error,
        ),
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
    col()
        .key("study:overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(theme.scrim())
        .child(content)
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

// The modal shell.

/// The dialog itself: a fixed header, the scrolling body and, when the screen has one, a fixed
/// action bar.
fn modal(theme: &Theme, label: &str, header: El, body: El, footer: Option<El>) -> El {
    let mut panel = col()
        .key("study:modal")
        .role("dialog")
        .label(label.to_owned())
        .modal_tx(true, |state: &mut State, _: &mut Tx| state.close_study())
        // The dialog is a Tab stop of its own: Space presses it, which shows the answer, so a
        // card that hands focus back never leaves Space to the close button.
        .focusable(true)
        .no_focus_ring()
        .on_press(|state: &mut State| state.reveal_card())
        .w(WIDTH)
        .max_h(MAX_HEIGHT)
        .radius(RADIUS + 2.0)
        .clip_rounded(RADIUS + 2.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(header)
        .child(body);
    if let Some(footer) = footer {
        panel = panel.child(footer);
    }
    panel
}

/// The part of the modal that scrolls: everything between the header and the action bar. It grows
/// with its content up to [`MAX_BODY`], then scrolls, and gives height back to the action bar
/// when the panel reaches [`MAX_HEIGHT`].
fn scrolling(content: El) -> El {
    col()
        .w_full()
        .min_h(0.0)
        .max_h(MAX_BODY)
        .shrink()
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(20.0)
        .child(content)
}

fn footer_bar(theme: &Theme, actions: El) -> El {
    col()
        .w_full()
        .px(PAD)
        .py(14.0)
        .gap(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .child(actions)
}

/// A header without counters: the title, an optional glyph and the close button.
fn plain_header(theme: &Theme, glyph: Option<&'static Icon>, title: &str) -> El {
    let mut header = row()
        .w_full()
        .h(HEADER_HEIGHT)
        .px(PAD)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border);
    if let Some(glyph) = glyph {
        header = header.child(icon(glyph, 14.0).color(theme.text_muted));
    }
    header
        .child(
            text(title.to_owned())
                .font(theme::h5())
                .color(theme.text_normal)
                .nowrap(),
        )
        .child(spacer())
        .child(close_icon(theme))
}

fn close_icon(theme: &Theme) -> El {
    el().key("study:close")
        .role("button")
        .label(i18n::t(Msg::Close))
        .focusable(true)
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .on_press(|state: &mut State| state.close_study())
        .child(icon(&icons::CLOSE, 13.0).color(theme.text_muted))
}

// Loading, empty and error screens.

fn notice(theme: &Theme, key: &str, title: &str, detail: &str) -> El {
    let mut content = col()
        .key(key)
        .w_full()
        .px(PAD)
        .py(28.0)
        .gap(10.0)
        .items_center()
        .child(
            el().size(38.0, 38.0)
                .radius(19.0)
                .fill(theme.tint)
                .border(1.0, theme.border)
                .center()
                .child(icon(&icons::BOOK_OPEN, 17.0).color(theme.text_faint)),
        )
        .child(
            text(title.to_owned())
                .font(theme::h4())
                .color(theme.text_normal)
                .align(Align::Center),
        );
    if !detail.is_empty() {
        content = content.child(
            text(detail.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .max_w(430.0)
                .align(Align::Center)
                .wrap(),
        );
    }
    modal(
        theme,
        title,
        plain_header(theme, None, i18n::t(Msg::StudySession)),
        scrolling(content),
        Some(footer_bar(
            theme,
            primary(theme, "study:dismiss", i18n::t(Msg::Close), 38.0, |state| {
                state.close_study()
            })
            .w_full()
            .autofocus(),
        )),
    )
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
    notice(theme, "study:empty", i18n::t(Msg::StudyNoCards), &detail)
}

// The session card.

fn card(
    theme: &Theme,
    session: &Session,
    pending: Option<&Pending>,
    save_error: Option<&str>,
) -> El {
    let Some(current) = session.current() else {
        return notice(theme, "study:no-card", i18n::t(Msg::StudyNoCard), "");
    };
    let mut surface = col()
        .w_full()
        .px(CARD_PAD + 2.0)
        .py(CARD_PAD)
        .gap(12.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(source_chip(theme, &current.note))
        .child(front_body(theme, &current.front));
    if session.revealed {
        surface = surface
            .child(reveal_rule(theme))
            .child(back_body(theme, &current.back));
    }
    let mut content = col().w_full().px(PAD).py(16.0).gap(12.0).child(surface);
    if session.dropped > 0 {
        content = content.child(warning_banner(
            theme,
            None,
            &i18n::fill(Msg::StudyCardsLeft, &session.dropped.to_string()),
        ));
    }
    modal(
        theme,
        i18n::t(Msg::StudySession),
        card_header(theme, session),
        scrolling(content),
        Some(card_footer(theme, session, pending, save_error)),
    )
}

/// The header of a session: the mode, the scope, the card counter and a mock exam's countdown,
/// over the hairline that measures the session.
fn card_header(theme: &Theme, session: &Session) -> El {
    let total = session.cards.len();
    let shown = (session.index + 1).min(total);
    let fraction = shown as f32 / total.max(1) as f32;
    let mut header = row()
        .w_full()
        .h(HEADER_HEIGHT)
        .px(PAD)
        .gap(8.0)
        .items_center()
        .child(
            chip(
                theme.accent_soft,
                theme.accent,
                theme.accent.alpha(0.30),
                mode_label(session.mode),
            )
            .key("study:mode"),
        )
        .child(
            text(i18n::t(Msg::StudySession))
                .font(theme::h5())
                .color(theme.text_normal)
                .nowrap(),
        );
    if let Some(scope) = scope_chip(theme, &session.scope) {
        header = header.child(scope);
    }
    header = header.child(spacer()).child(
        chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &format!("{shown} / {total}"),
        )
        .key("study:progress"),
    );
    if let Some(seconds) = session.remaining {
        let low = seconds <= 60;
        header = header.child(
            chip(
                if low {
                    theme.warning.alpha(0.16)
                } else {
                    theme.tint
                },
                if low { theme.warning } else { theme.text_muted },
                if low {
                    theme.warning.alpha(0.40)
                } else {
                    theme.border
                },
                &format!("{}:{:02}", seconds / 60, seconds % 60),
            )
            .key("study:timer"),
        );
    }
    header = header.child(close_icon(theme));
    col()
        .w_full()
        .child(header)
        .child(progress_track(theme, fraction.clamp(0.0, 1.0)))
}

fn progress_track(theme: &Theme, fraction: f32) -> El {
    el().w_full()
        .h(2.0)
        .fill(theme.tint)
        .child(el().w_frac(fraction).h(2.0).fill(theme.accent))
}

/// The note a card comes from. A press opens it at the card, which closes the session.
fn source_chip(theme: &Theme, note: &str) -> El {
    row()
        .w_full()
        .h(26.0)
        .items_center()
        .child(
            el().key("study:source")
                .role("button")
                .label(i18n::t(Msg::StudyOpenNote))
                .focusable(true)
                .h(22.0)
                .px(8.0)
                .gap(6.0)
                .items_center()
                .radius(6.0)
                .fill(theme.tint)
                .border(1.0, theme.border)
                .hover_fill(theme.item_hover)
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_card_note(tx))
                .child(icon(&icons::BOOK_OPEN, 12.0).color(theme.text_faint))
                .child(
                    text(note.to_owned())
                        .font(theme::ui_small(500.0))
                        .color(theme.text_muted)
                        .max_w(360.0)
                        .truncate(),
                )
                .child(keycap(theme, "o")),
        )
        .child(spacer())
}

/// The question side of the card. The rich Markdown renderer takes over from here.
fn front_body(theme: &Theme, front: &str) -> El {
    text(front.to_owned())
        .key("study:front")
        .font(theme.note(500.0))
        .color(theme.text_normal)
        .w_full()
        .wrap()
}

/// The answer side, shown under the rule that separates it from the question.
fn back_body(theme: &Theme, back: &str) -> El {
    text(back.to_owned())
        .key("study:back")
        .font(theme.note(400.0))
        .color(theme.text_normal)
        .w_full()
        .wrap()
}

/// The rule between the question and the answer: an accent tick opening a hairline. It marks the
/// seam the rich renderer later labels.
fn reveal_rule(theme: &Theme) -> El {
    row()
        .w_full()
        .items_center()
        .gap(2.0)
        .child(el().w(20.0).h(2.0).radius(1.0).fill(theme.accent))
        .child(el().h(1.0).grow(1.0).fill(theme.border))
}

fn card_footer(
    theme: &Theme,
    session: &Session,
    pending: Option<&Pending>,
    save_error: Option<&str>,
) -> El {
    let mut footer = col()
        .w_full()
        .px(PAD)
        .py(14.0)
        .gap(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border);
    if let Some(error) = save_error {
        footer = footer.child(warning_banner(
            theme,
            Some("study:save-error"),
            &i18n::fill(Msg::StudyReviewNotSaved, error),
        ));
    }
    if pending.is_some_and(|pending| pending.failed.is_some()) {
        footer = footer.child(retry_card(theme));
    }
    footer = footer.child(if session.revealed {
        match pending {
            Some(pending) if pending.failed.is_none() => saving_row(theme),
            _ => rating_row(theme),
        }
    } else {
        reveal_button(theme)
    });
    footer.child(
        text(i18n::t(Msg::StudyCardKeys))
            .font(theme::ui_small(400.0))
            .color(theme.text_faint),
    )
}

fn reveal_button(theme: &Theme) -> El {
    let label = i18n::t(Msg::StudyShowAnswer);
    el().key("study:reveal")
        .role("button")
        .label(label)
        .focusable(true)
        .autofocus()
        .w_full()
        .h(42.0)
        .radius(RADIUS)
        .center()
        .fill(theme.accent_soft)
        .border(1.0, theme.accent.alpha(0.32))
        .hover_fill(theme.accent.alpha(if theme.dark { 0.24 } else { 0.16 }))
        .press_fill(theme.accent.alpha(if theme.dark { 0.32 } else { 0.24 }))
        .on_press(|state: &mut State| state.reveal_card())
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(
                    text(label)
                        .font(theme.ui(600.0))
                        .color(theme.accent)
                        .nowrap(),
                )
                .child(keycap(theme, "space")),
        )
}

fn rating_row(theme: &Theme) -> El {
    let mut buttons = row().w_full().gap(8.0);
    for (slot, rating) in RATINGS.into_iter().enumerate() {
        buttons = buttons.child(rating_button(theme, slot, rating));
    }
    buttons
}

fn rating_button(theme: &Theme, slot: usize, rating: Rating) -> El {
    let tone = rating_tone(theme, rating);
    let name = i18n::t(RATING_NAMES[slot]);
    row()
        .key(format!("study:rate:{}", rating.level()))
        .role("button")
        .label(name)
        .focusable(true)
        .grow(1.0)
        .h(50.0)
        .gap(7.0)
        .radius(RADIUS)
        .center()
        .fill(tone.alpha(if theme.dark { 0.13 } else { 0.07 }))
        .border(1.0, tone.alpha(if theme.dark { 0.30 } else { 0.24 }))
        .hover_fill(tone.alpha(if theme.dark { 0.21 } else { 0.13 }))
        .press_fill(tone.alpha(if theme.dark { 0.29 } else { 0.19 }))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.rate_card(rating, tx.clock()))
        .child(text(name).font(theme.ui(600.0)).color(tone).nowrap())
        .child(tone_keycap(rating.level().to_string(), tone))
}

/// The four ratings, at AA text contrast on both palettes.
fn rating_tone(theme: &Theme, rating: Rating) -> Color {
    match (rating, theme.dark) {
        (Rating::Again, true) => semantic("#e0605a"),
        (Rating::Again, false) => semantic("#b5403a"),
        (Rating::Hard, _) => theme.warning,
        (Rating::Good, true) => semantic("#4cb36b"),
        (Rating::Good, false) => semantic("#2e7d4f"),
        (Rating::Easy, _) => theme.accent,
    }
}

fn semantic(value: &str) -> Color {
    rune::color::hex(value).expect("rating colors are valid sRGB hex")
}

fn saving_row(theme: &Theme) -> El {
    row()
        .key("study:saving")
        .w_full()
        .h(38.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(RADIUS)
        .fill(theme.tint)
        .border(1.0, theme.border)
        .child(el().size(8.0, 8.0).radius(4.0).fill(theme.accent))
        .child(
            text(i18n::t(Msg::StudySaving))
                .font(theme.ui(500.0))
                .color(theme.text_muted),
        )
        .child(spacer())
}

fn retry_card(theme: &Theme) -> El {
    let label = i18n::t(Msg::StudyRetrySave);
    row()
        .key("study:retry")
        .role("button")
        .label(label)
        .focusable(true)
        .w_full()
        .h(38.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(RADIUS)
        .fill(theme.warning.alpha(if theme.dark { 0.12 } else { 0.08 }))
        .border(1.0, theme.warning.alpha(0.40))
        .hover_fill(theme.warning.alpha(if theme.dark { 0.20 } else { 0.14 }))
        .on_press(|state: &mut State| state.retry_unsaved())
        .child(icon(&icons::CALLOUT_WARNING, 13.0).color(theme.warning))
        .child(
            text(label)
                .font(theme.ui(500.0))
                .color(theme.warning)
                .nowrap(),
        )
        .child(spacer())
        .child(keycap(theme, "r"))
}

// The summary.

fn summary_view(theme: &Theme, summary: &Summary, state: &State) -> El {
    let mut content = col()
        .key("study:summary")
        .w_full()
        .px(PAD)
        .py(16.0)
        .gap(12.0);
    if summary.timed_out {
        content = content.child(warning_banner(
            theme,
            Some("study:time-up"),
            i18n::t(Msg::StudyTimeUp),
        ));
    }
    content = content.child(summary_card(theme, summary));
    if summary.mode != Mode::Review {
        content = content.child(
            text(i18n::t(Msg::StudyScheduleUnchanged))
                .key("study:unscheduled")
                .font(theme::ui_small(400.0))
                .color(theme.text_faint)
                .w_full()
                .wrap(),
        );
    }
    if summary.dropped > 0 {
        content = content.child(warning_banner(
            theme,
            None,
            &i18n::fill(Msg::StudyCardsLeft, &summary.dropped.to_string()),
        ));
    }
    if let Some(error) = &state.study.save_error {
        content = content.child(warning_banner(
            theme,
            None,
            &i18n::fill(Msg::StudySomeNotSaved, error),
        ));
    }
    modal(
        theme,
        mode_label(summary.mode),
        plain_header(theme, Some(&icons::CHECK), mode_label(summary.mode)),
        scrolling(content),
        Some(footer_bar(
            theme,
            primary(
                theme,
                "study:done",
                i18n::t(Msg::StudyDone),
                38.0,
                |state| state.close_study(),
            )
            .w_full()
            .autofocus(),
        )),
    )
}

/// The headline count over the proportional breakdown of the session.
fn summary_card(theme: &Theme, summary: &Summary) -> El {
    let headline = if summary.mode == Mode::Mock {
        let right: usize = summary.results.iter().map(|(_, right, _)| right).sum();
        let asked = summary.total() + summary.unanswered;
        i18n::fill(Msg::StudyMockScore, &format!("{right} / {asked}"))
    } else {
        i18n::fill(Msg::StudyReviewed, &summary.total().to_string())
    };
    let mut card = col()
        .w_full()
        .px(CARD_PAD + 2.0)
        .py(CARD_PAD)
        .gap(10.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(
            text(headline)
                .font(theme::h2())
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        )
        .child(el().w_full().h(1.0).fill(theme.border));
    if summary.mode == Mode::Mock {
        for (note, right, asked) in &summary.results {
            card = card.child(bar_row(
                theme,
                note_label(theme, note),
                format!("{right} / {asked}"),
                *right as f32 / (*asked).max(1) as f32,
                theme.accent,
            ));
        }
    } else {
        let total = summary.total().max(1) as f32;
        for (slot, count) in summary.rated.iter().enumerate() {
            card = card.child(bar_row(
                theme,
                rating_label(theme, slot),
                count.to_string(),
                *count as f32 / total,
                rating_tone(theme, RATINGS[slot]),
            ));
        }
    }
    card
}

fn note_label(theme: &Theme, note: &str) -> El {
    text(note.to_owned())
        .font(theme::ui_small(500.0))
        .color(theme.text_muted)
        .grow(1.0)
        .min_w(0.0)
        .max_w(240.0)
        .truncate()
}

fn rating_label(theme: &Theme, slot: usize) -> El {
    text(i18n::t(RATING_NAMES[slot]))
        .font(theme::ui_small(600.0))
        .color(theme.text_muted)
        .w(64.0)
        .nowrap()
}

/// One row of a breakdown: its label, a proportional bar and the count.
fn bar_row(theme: &Theme, label: El, value: String, fraction: f32, tone: Color) -> El {
    row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(label)
        .child(
            el().grow(1.0).h(6.0).radius(3.0).fill(theme.tint).child(
                el().w_frac(fraction.clamp(0.0, 1.0))
                    .h(6.0)
                    .radius(3.0)
                    .fill(tone),
            ),
        )
        .child(
            text(value)
                .font(theme::ui_small(500.0))
                .color(theme.text_normal)
                .w(46.0)
                .align(Align::End)
                .nowrap(),
        )
}

// The planner.

fn planner(theme: &Theme, state: &State) -> El {
    let planner = &state.study.planner;
    let content = col()
        .key("study:planner")
        .w_full()
        .px(PAD)
        .py(16.0)
        .gap(12.0)
        .child(subject_card(theme, planner))
        .child(exams_card(theme, planner))
        .child(progress_card(theme, planner.overview.as_ref()));
    modal(
        theme,
        i18n::t(Msg::StudyExams),
        plain_header(theme, Some(&icons::CALENDAR), i18n::t(Msg::StudyExams)),
        scrolling(content),
        None,
    )
}

fn subject_card(theme: &Theme, planner: &Planner) -> El {
    col()
        .key("study:filter-card")
        .w_full()
        .px(CARD_PAD)
        .py(14.0)
        .gap(10.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(section_title(theme, i18n::t(Msg::StudyFilterTitle), None))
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
                .child(primary(
                    theme,
                    "study:filter-review",
                    i18n::t(Msg::StudyReview),
                    30.0,
                    |state| state.study_filter(Mode::Review),
                ))
                .child(secondary(
                    theme,
                    "study:filter-quick",
                    i18n::t(Msg::StudyQuickReview),
                    30.0,
                    |state| state.study_filter(Mode::Quick),
                )),
        )
}

fn exams_card(theme: &Theme, planner: &Planner) -> El {
    let count = match &planner.overview {
        Some(Ok(overview)) => Some(overview.exams.len()),
        _ => None,
    };
    let trailing = count.map(|count| {
        chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &count.to_string(),
        )
    });
    let mut card = col()
        .key("study:exams-card")
        .w_full()
        .px(CARD_PAD)
        .py(14.0)
        .gap(10.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(section_title(theme, i18n::t(Msg::StudyExams), trailing));
    match &planner.overview {
        None => card = card.child(hint(theme, i18n::t(Msg::StudyLoading))),
        Some(Err(error)) => card = card.child(warning_banner(theme, None, error)),
        Some(Ok(overview)) => {
            if overview.exams.is_empty() {
                card = card.child(hint(theme, i18n::t(Msg::StudyNoExams)));
            }
            for exam in &overview.exams {
                card = card.child(exam_row(theme, exam));
            }
        }
    }
    card = card
        .child(el().w_full().h(1.0).fill(theme.border))
        .child(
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
                    .grow(0.36)
                    .min_w(104.0),
                ),
        )
        .child(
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
                .child(primary(
                    theme,
                    "study:exam-add",
                    i18n::t(Msg::StudyAddExam),
                    30.0,
                    |state| state.add_exam(),
                )),
        );
    if let Some(error) = &planner.error {
        card = card.child(warning_banner(theme, Some("study:planner-error"), error));
    }
    card
}

fn exam_row(theme: &Theme, row_data: &ExamRow) -> El {
    let exam = &row_data.exam;
    let plan = &row_data.plan;
    let when = match plan.status() {
        PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
        PlanStatus::Today => i18n::t(Msg::StudyExamToday).to_owned(),
        PlanStatus::Ahead => i18n::fill(Msg::StudyDaysLeft, &plan.days_left().to_string()),
    };
    let (when_fill, when_tone) = match plan.status() {
        PlanStatus::Past => (theme.warning.alpha(0.16), theme.warning),
        PlanStatus::Today => (theme.accent_soft, theme.accent),
        PlanStatus::Ahead => (theme.tint, theme.text_muted),
    };
    let mut countdown = row().w_full().gap(6.0).items_center().child(chip(
        theme.tint,
        theme.text_faint,
        theme.border,
        &format_date(exam.date),
    ));
    if plan.status() != PlanStatus::Past {
        countdown = countdown.child(chip(when_fill, when_tone, when_tone.alpha(0.32), &when));
    }
    let mut info = col()
        .grow(1.0)
        .min_w(0.0)
        .items_start()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(exam.name.clone())
                        .font(theme.ui(600.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(chip(
                    theme.accent_soft,
                    theme.accent,
                    theme.accent.alpha(0.28),
                    &exam.subject.to_string(),
                )),
        )
        .child(countdown)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(chip(
                    theme.tint,
                    theme.text_muted,
                    theme.border,
                    &i18n::fill(Msg::StudyNewPerDay, &plan.new_cards_per_day().to_string()),
                ))
                .child(chip(
                    theme.tint,
                    theme.text_muted,
                    theme.border,
                    &i18n::fill(Msg::StudyDueToday, &row_data.due_today.to_string()),
                )),
        );
    if !plan.is_feasible() {
        let warning = match plan.status() {
            PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
            PlanStatus::Today | PlanStatus::Ahead => {
                i18n::fill(Msg::StudyBehind, &plan.new_cards.to_string())
            }
        };
        info = info.child(warning_banner(
            theme,
            Some(&format!("study:behind:{}", exam.id)),
            &warning,
        ));
    }
    let study = exam.clone();
    let mock = exam.clone();
    let id = exam.id.clone();
    row()
        .key(format!("study:exam:{}", exam.id))
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
        .child(info)
        .child(primary(
            theme,
            format!("study:exam-review:{}", exam.id),
            i18n::t(Msg::StudyReview),
            28.0,
            move |state| state.start_study(Scope::Exam(study.clone())),
        ))
        .child(secondary(
            theme,
            format!("study:exam-mock:{}", exam.id),
            i18n::t(Msg::StudyMockExam),
            28.0,
            move |state| state.start_session(Scope::Exam(mock.clone()), Mode::Mock),
        ))
        .child(ghost(
            theme,
            format!("study:exam-remove:{}", exam.id),
            i18n::t(Msg::Delete),
            move |state| state.remove_exam(&id),
        ))
}

fn progress_card(theme: &Theme, overview: Option<&Result<Overview, String>>) -> El {
    let mut card = col()
        .key("study:stats")
        .w_full()
        .px(CARD_PAD)
        .py(14.0)
        .gap(12.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(section_title(theme, i18n::t(Msg::StudyProgress), None));
    match overview {
        None => card = card.child(hint(theme, i18n::t(Msg::StudyLoading))),
        Some(Err(error)) => card = card.child(warning_banner(theme, None, error)),
        Some(Ok(overview)) => {
            let progress = &overview.progress;
            let retention = progress
                .retention
                .map_or_else(|| "-".to_owned(), |share| format!("{:.0}%", share * 100.0));
            card = card.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .child(stat_tile(
                        theme,
                        "study:stat:streak",
                        i18n::t(Msg::StudyStreak),
                        progress.streak.to_string(),
                    ))
                    .child(stat_tile(
                        theme,
                        "study:stat:today",
                        i18n::t(Msg::StudyReviewsToday),
                        progress.reviews_today.to_string(),
                    ))
                    .child(stat_tile(
                        theme,
                        "study:stat:retention",
                        i18n::t(Msg::StudyRetention),
                        retention,
                    ))
                    .child(stat_tile(
                        theme,
                        "study:stat:states",
                        i18n::t(Msg::StudyCardStates),
                        format!(
                            "{} / {} / {}",
                            progress.new, progress.learning, progress.mature
                        ),
                    )),
            );
            if !progress.failed.is_empty() {
                let mut list = col()
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(i18n::t(Msg::StudyMostFailed))
                            .font(theme::ui_small(600.0))
                            .color(theme.text_faint),
                    )
                    .mt(2.0);
                for (card_id, count) in progress.failed.iter().take(FAILED_SHOWN) {
                    let note = card_id.split("#^").next().unwrap_or(card_id);
                    list = list.child(
                        row()
                            .key(format!("study:failed:{note}"))
                            .w_full()
                            .gap(8.0)
                            .items_center()
                            .child(
                                text(note.to_owned())
                                    .font(theme.ui(400.0))
                                    .color(theme.text_muted)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .truncate(),
                            )
                            .child(chip(
                                theme.warning.alpha(0.14),
                                theme.warning,
                                theme.warning.alpha(0.32),
                                &count.to_string(),
                            )),
                    );
                }
                card = card.child(list);
            }
        }
    }
    card
}

fn stat_tile(theme: &Theme, key: &str, label: &str, value: String) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .py(10.0)
        .gap(3.0)
        .justify_between()
        .radius(6.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
        .child(
            text(label.to_owned())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .w_full()
                .wrap(),
        )
        .child(
            text(value)
                .font(theme::h4())
                .color(theme.text_normal)
                .nowrap(),
        )
}

// Pieces the screens share.

fn section_title(theme: &Theme, title: &str, trailing: Option<El>) -> El {
    let mut row = row().w_full().gap(8.0).items_center().child(
        text(title.to_owned())
            .font(theme::h6())
            .color(theme.text_normal),
    );
    if let Some(trailing) = trailing {
        row = row.child(spacer()).child(trailing);
    }
    row
}

fn hint(theme: &Theme, message: &str) -> El {
    text(message.to_owned())
        .font(theme.ui(400.0))
        .color(theme.text_faint)
        .w_full()
        .wrap()
}

fn warning_banner(theme: &Theme, key: Option<&str>, message: &str) -> El {
    let mut banner = row()
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .items_start()
        .radius(6.0)
        .fill(theme.warning.alpha(if theme.dark { 0.12 } else { 0.08 }))
        .border(1.0, theme.warning.alpha(0.40))
        .child(
            icon(&icons::CALLOUT_WARNING, 13.0)
                .color(theme.warning)
                .mt(1.0),
        )
        .child(
            text(message.to_owned())
                .font(theme.ui(400.0))
                .color(theme.warning)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if let Some(key) = key {
        banner = banner.key(key);
    }
    banner
}

/// A small label chip: the mode, a count, a scope or one of an exam's figures.
fn chip(fill: Color, tone: Color, border: Color, label: &str) -> El {
    el().h(22.0)
        .px(9.0)
        .radius(11.0)
        .center()
        .fill(fill)
        .border(1.0, border)
        .child(
            text(label.to_owned())
                .font(theme::ui_small(600.0))
                .color(tone)
                .nowrap(),
        )
}

/// The scope of a session, except a single note: the card's source chip already names it.
fn scope_chip(theme: &Theme, scope: &Scope) -> Option<El> {
    let (Scope::Subject(_) | Scope::Exam(_) | Scope::Vault) = scope else {
        return None;
    };
    Some(
        el().h(22.0)
            .px(9.0)
            .radius(11.0)
            .center()
            .fill(theme.tint)
            .border(1.0, theme.border)
            .child(
                text(scope_label(scope))
                    .font(theme::ui_small(500.0))
                    .color(theme.text_faint)
                    .max_w(150.0)
                    .truncate(),
            ),
    )
}

/// A raised keycap: the shell's hotkey chip with a second edge under it.
fn keycap(theme: &Theme, glyph: &str) -> El {
    el().h(20.0)
        .min_w(20.0)
        .px(5.0)
        .radius(4.0)
        .fill(theme.tint)
        .border_sides([1.0, 1.0, 2.0, 1.0], theme.border)
        .center()
        .child(
            text(glyph.to_owned())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .nowrap(),
        )
}

/// The same chip tinted with a rating's color.
fn tone_keycap(glyph: String, tone: Color) -> El {
    el().h(20.0)
        .min_w(20.0)
        .px(5.0)
        .radius(4.0)
        .fill(tone.alpha(0.16))
        .border_sides([1.0, 1.0, 2.0, 1.0], tone.alpha(0.34))
        .center()
        .child(
            text(glyph)
                .font(theme::ui_small(500.0))
                .color(tone)
                .nowrap(),
        )
}

fn primary(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    height: f32,
    press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(height)
        .px(14.0)
        .radius(6.0)
        .center()
        .fill(theme.accent_soft)
        .border(
            1.0,
            theme.accent.alpha(if theme.dark { 0.34 } else { 0.28 }),
        )
        .hover_fill(theme.accent.alpha(if theme.dark { 0.24 } else { 0.18 }))
        .press_fill(theme.accent.alpha(if theme.dark { 0.34 } else { 0.26 }))
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(theme.ui(600.0))
                .color(theme.accent)
                .nowrap(),
        )
}

fn secondary(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    height: f32,
    press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(height)
        .px(12.0)
        .radius(6.0)
        .center()
        .fill(Color::TRANSPARENT)
        .border(1.0, theme.modal_border)
        .hover_fill(theme.item_hover)
        .hover_border(theme.text_faint)
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .nowrap(),
        )
}

fn ghost(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(28.0)
        .px(10.0)
        .radius(6.0)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.warning.alpha(if theme.dark { 0.14 } else { 0.10 }))
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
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
        .fill(theme.bg_primary)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .focus_ring(
            2.0,
            1.0,
            theme.accent.alpha(if theme.dark { 0.45 } else { 0.35 }),
        )
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .placeholder(placeholder, theme.text_faint)
        .on_edit(on_edit)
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
            .px(14.0)
            .py(10.0)
            .gap(10.0)
            .items_center()
            .radius(RADIUS)
            .fill(theme.bg_elevated)
            .border(1.0, theme.warning)
            .box_shadow(theme.menu_shadow())
            .child(icon(&icons::CALLOUT_WARNING, 14.0).color(theme.warning))
            .child(
                text(label)
                    .font(theme.ui(500.0))
                    .color(theme.warning)
                    .nowrap(),
            )
            .child(spacer())
            .child(primary(
                theme,
                "study:unsaved-retry",
                i18n::t(Msg::StudyRetry),
                26.0,
                |state| state.retry_unsaved(),
            ))
            .child(secondary(
                theme,
                "study:unsaved-discard",
                i18n::t(Msg::StudyDiscard),
                26.0,
                |state| state.discard_unsaved(),
            )),
    )
}
