//! The study overlay: the session card with its answer and ratings, the end-of-session summary,
//! the planner with the subject filter, exams and progress, and the unsaved-ratings bar.
//!
//! Every screen shares one modal shape: a fixed header with the mode, the scope and the counters,
//! a body that scrolls, and a fixed action bar. Only the body scrolls, so a long answer never
//! pushes the rating buttons out of reach.

use std::collections::BTreeMap;

use core_review::{ActivityDay, ForecastDay, PlanStatus, Rating, SubjectRetention, format_date};
use rune::{
    Align, Color, El, Icon, ScrollSpec, TextEdit, Tx, col, el, icon, row, spacer, text, text_input,
};

use super::{
    ExamRow, Mode, Overlay, Overview, Pending, Planner, RATINGS, Scope, Session, Summary, rich,
    strings,
};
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

/// Most of the failed cards the planner lists.
const FAILED_SHOWN: usize = 5;
/// The 12-week activity grid: one square per day, seven rows a week.
const HEATMAP_WEEKS: usize = 12;
const HEATMAP_CELL: f32 = 16.0;
const HEATMAP_GAP: f32 = 4.0;
/// The workload forecast's plot and the room the bars grow in.
const FORECAST_HEIGHT: f32 = 56.0;
const FORECAST_BAR_GAP: f32 = 2.0;
/// The numeric columns of the retention table.
const REVIEWS_WIDTH: f32 = 58.0;
const RETENTION_WIDTH: f32 = 68.0;
/// Most subjects the retention table lists before it points at the rest.
const RETENTION_SHOWN: usize = 8;

pub fn view(theme: &Theme, state: &State) -> El {
    let content = match &state.study.overlay {
        Some(Overlay::Loading(scope)) => notice(
            theme,
            "study:loading",
            i18n::t(Msg::StudyLoading),
            &strings::scope_label(scope),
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
            state,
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
        .key("study:body")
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
    notice_with_action(theme, key, title, detail, None)
}

fn notice_with_action(
    theme: &Theme,
    key: &str,
    title: &str,
    detail: &str,
    action: Option<El>,
) -> El {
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
            action.unwrap_or_else(|| {
                primary(theme, "study:dismiss", i18n::t(Msg::Close), 38.0, |state| {
                    state.close_study()
                })
                .w_full()
                .autofocus()
            }),
        )),
    )
}

fn empty(theme: &Theme, scope: &Scope, later: usize, skipped: usize) -> El {
    let mut detail = if later > 0 {
        strings::nothing_due(later)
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
        detail.push_str(&strings::notes_skipped(skipped));
    }
    notice_with_action(
        theme,
        "study:empty",
        i18n::t(Msg::StudyNoCards),
        &detail,
        Some(
            row()
                .w_full()
                .gap(8.0)
                .child(hub_button(theme).grow(1.0).autofocus())
                .child(secondary(
                    theme,
                    "study:dismiss",
                    i18n::t(Msg::Close),
                    38.0,
                    State::close_study,
                )),
        ),
    )
}

// The session card.

fn card(
    theme: &Theme,
    state: &State,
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
        .child(
            row()
                .gap(6.0)
                .child(
                    chip(
                        theme.tint,
                        theme.text_muted,
                        theme.border,
                        strings::card_kind(current.kind),
                    )
                    .key("study:card-kind"),
                )
                .child(
                    chip(
                        theme.tint,
                        theme.text_muted,
                        theme.border,
                        strings::maturity(current.maturity),
                    )
                    .key("study:card-maturity"),
                ),
        )
        .child(front_body(theme, state, &current.note, &current.front));
    if session.revealed {
        surface = surface.child(reveal_rule(theme)).child(back_body(
            theme,
            state,
            &current.note,
            &current.back,
        ));
    }
    let mut content = col().w_full().px(PAD).py(16.0).gap(12.0).child(surface);
    if session.dropped > 0 {
        content = content.child(warning_banner(
            theme,
            None,
            &strings::cards_left(session.dropped),
        ));
    }
    modal(
        theme,
        i18n::t(Msg::StudySession),
        card_header(theme, session),
        scrolling(content),
        Some(card_footer(
            theme,
            session,
            pending,
            save_error,
            state.study.can_skip_card(),
        )),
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
                strings::mode_name(session.mode),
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
            &strings::progress(shown, total),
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
                &strings::mock_timer(seconds),
            )
            .label(strings::time_left(seconds))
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

/// The question side of the card, drawn with Markdown, code, images, LaTeX and cloze pills.
fn front_body(theme: &Theme, state: &State, note: &str, front: &str) -> El {
    rich::render_front(theme, state, note, front, "study:front")
}

/// The answer side, shown under the rule that separates it from the question.
fn back_body(theme: &Theme, state: &State, note: &str, back: &str) -> El {
    rich::render_back(theme, state, note, back, "study:back")
}

/// The rule between the question and the answer: an accent tick, micro-label, and hairline.
fn reveal_rule(theme: &Theme) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(el().w(16.0).h(2.0).radius(1.0).fill(theme.accent))
        .child(
            text(strings::answer_label())
                .font(theme::ui_small(600.0))
                .color(theme.text_faint)
                .nowrap(),
        )
        .child(el().h(1.0).grow(1.0).fill(theme.border))
}

fn card_footer(
    theme: &Theme,
    session: &Session,
    pending: Option<&Pending>,
    save_error: Option<&str>,
    can_skip: bool,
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
            _ => rating_row(theme, session.current().and_then(|card| card.intervals)),
        }
    } else {
        reveal_button(theme)
    });
    let mut keys = row().w_full().gap(8.0).items_center().child(
        text(i18n::t(Msg::StudyCardKeys))
            .font(theme::ui_small(400.0))
            .color(theme.text_faint)
            .grow(1.0),
    );
    if can_skip {
        keys = keys.child(
            crate::widgets::ghost_button(theme, "study:skip", strings::skip_card())
                .on_press_tx(State::skip_card_from_input),
        );
    }
    footer.child(keys)
}

fn reveal_button(theme: &Theme) -> El {
    let label = i18n::t(Msg::StudyShowAnswer);
    el().key("study:reveal")
        .role("button")
        .label(label)
        .focusable(true)
        .autofocus()
        .press_on_return()
        .w_full()
        .h(42.0)
        .radius(RADIUS)
        .center()
        .fill(theme.accent)
        .hover_fill(theme.accent_hover)
        .press_fill(theme.accent_press)
        .press_scale(0.99)
        .on_press(|state: &mut State| state.reveal_card())
        .child(
            row()
                .items_center()
                .gap(8.0)
                .child(
                    text(label)
                        .font(theme.ui(500.0))
                        .color(theme.on_accent)
                        .press_color(theme.on_accent)
                        .nowrap(),
                )
                .child(
                    el().h(20.0)
                        .min_w(20.0)
                        .px(5.0)
                        .radius(4.0)
                        .center()
                        .fill(theme.on_accent.alpha(0.16))
                        .child(
                            text(i18n::t(Msg::StudyKeySpace))
                                .font(theme::ui_small(500.0))
                                .color(theme.on_accent)
                                .nowrap(),
                        ),
                ),
        )
}

fn rating_row(theme: &Theme, intervals: Option<[u32; 4]>) -> El {
    let mut buttons = row().w_full().gap(8.0);
    for (slot, rating) in RATINGS.into_iter().enumerate() {
        buttons = buttons.child(rating_button(
            theme,
            rating,
            intervals.map(|days| days[slot]),
        ));
    }
    buttons
}

fn rating_button(theme: &Theme, rating: Rating, interval: Option<u32>) -> El {
    let tone = rating_tone(theme, rating);
    let name = strings::rating_name(rating);
    let mut caption = col()
        .items_start()
        .child(text(name).font(theme.ui(600.0)).color(tone).nowrap());
    let mut label = name.to_owned();
    if let Some(days) = interval {
        let interval = strings::interval(days);
        label = format!("{name}, {interval}");
        caption = caption.child(
            text(interval)
                .key(format!("study:rate-interval:{}", rating.level()))
                .font(theme::ui_small(500.0))
                .color(tone)
                .nowrap(),
        );
    }
    row()
        .key(format!("study:rate:{}", rating.level()))
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .h(50.0)
        .gap(7.0)
        .radius(RADIUS)
        .center()
        // A neutral raised fill carrying a hint of the rating's hue: the label keeps its
        // contrast in every state, where a stronger tint of the label's own color washed it out.
        .fill(theme.bg_elevated.mix(tone, 0.04))
        .border(1.0, tone.alpha(if theme.dark { 0.38 } else { 0.30 }))
        .hover_fill(theme.bg_elevated.mix(tone, 0.06))
        .hover_border(tone.alpha(if theme.dark { 0.60 } else { 0.48 }))
        .press_fill(theme.bg_elevated.mix(tone, 0.09))
        .press_scale(0.98)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.rate_card(rating, tx.clock()))
        .child(caption)
        .child(tone_keycap(rating.level().to_string(), tone))
}

/// The four ratings, at AA text contrast on their own tinted fill in every state.
fn rating_tone(theme: &Theme, rating: Rating) -> Color {
    match (rating, theme.dark) {
        (Rating::Again, true) => semantic("#f5a8a2"),
        (Rating::Again, false) => semantic("#b5403a"),
        (Rating::Hard, _) => theme.warning,
        (Rating::Good, true) => semantic("#93d9a6"),
        (Rating::Good, false) => semantic("#2e7d4f"),
        // Lifted off the theme accent so the label stays AA while the button is pressed.
        (Rating::Easy, true) => theme.accent.mix(Color::WHITE, 0.15),
        (Rating::Easy, false) => theme.accent,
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
            &strings::cards_left(summary.dropped),
        ));
    }
    if let Some(error) = &state.study.save_error {
        content = content.child(warning_banner(
            theme,
            None,
            &i18n::fill(Msg::StudySomeNotSaved, error),
        ));
    }
    let title = strings::mode_name(summary.mode);
    let scope = summary.scope.clone();
    modal(
        theme,
        title,
        plain_header(theme, Some(&icons::CHECK), title),
        scrolling(content),
        Some(footer_bar(
            theme,
            row()
                .w_full()
                .gap(8.0)
                .child(hub_button(theme))
                .child(secondary(
                    theme,
                    "study:retry-quick",
                    strings::retry_quick(),
                    38.0,
                    move |state| state.start_session(scope.clone(), Mode::Quick),
                ))
                .child(
                    primary(
                        theme,
                        "study:done",
                        i18n::t(Msg::StudyDone),
                        38.0,
                        |state| state.close_study(),
                    )
                    .grow(1.0)
                    .autofocus(),
                ),
        )),
    )
}

fn hub_button(theme: &Theme) -> El {
    secondary(
        theme,
        "study:open-planner",
        strings::open_hub(),
        38.0,
        State::open_planner,
    )
}

/// The headline count over the proportional breakdown of the session.
fn summary_card(theme: &Theme, summary: &Summary) -> El {
    let headline = if summary.mode == Mode::Mock {
        let right: usize = summary.results.iter().map(|(_, right, _)| right).sum();
        let asked = summary.total() + summary.unanswered;
        strings::mock_score(right, asked)
    } else {
        strings::reviewed(summary.total())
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
                strings::score(*right, *asked),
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
    text(strings::rating_name(RATINGS[slot]))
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
    let mut content = col()
        .key("study:planner")
        .w_full()
        .px(PAD)
        .py(16.0)
        .gap(12.0)
        .child(primary(
            theme,
            "study:start-vault",
            strings::start_daily(),
            38.0,
            |state| state.start_study(Scope::Vault),
        ))
        .child(subject_card(theme, planner))
        .child(exams_card(theme, planner));
    if let Some(Ok(overview)) = &planner.overview
        && !overview.decks.is_empty()
    {
        content = content.child(decks_card(theme, &overview.decks));
    }
    content = content.child(progress_card(theme, planner.overview.as_ref()));
    modal(
        theme,
        strings::hub_title(),
        plain_header(theme, Some(&icons::CALENDAR), strings::hub_title()),
        scrolling(content),
        None,
    )
}

fn decks_card(theme: &Theme, decks: &[super::store::DeckSummary]) -> El {
    let mut section = col()
        .key("study:decks")
        .w_full()
        .px(CARD_PAD)
        .py(14.0)
        .gap(10.0)
        .radius(RADIUS)
        .fill(theme.bg_secondary)
        .border(1.0, theme.border)
        .child(section_title(theme, strings::decks_title(), None));
    for deck in decks {
        let name = if deck.name == super::store::ROOT_DECK {
            strings::root_deck()
        } else {
            &deck.name
        };
        let review = Scope::Subject(deck.subject.clone());
        let quick = review.clone();
        section = section.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(name.to_owned())
                                .font(theme.ui(500.0))
                                .color(theme.text_normal)
                                .truncate(),
                        )
                        .child(hint(theme, &strings::deck_counts(deck))),
                )
                .child(primary(
                    theme,
                    format!("study:deck-review:{}", deck.name),
                    i18n::t(Msg::StudyReview),
                    28.0,
                    move |state| {
                        state.start_study(review.clone());
                    },
                ))
                .child(secondary(
                    theme,
                    format!("study:deck-quick:{}", deck.name),
                    strings::quick(),
                    28.0,
                    move |state| {
                        state.start_session(quick.clone(), Mode::Quick);
                    },
                )),
        );
    }
    section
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
    let save_label = if planner.editing_id.is_some() {
        strings::save_exam()
    } else {
        i18n::t(Msg::StudyAddExam)
    };
    let mut actions = row().gap(8.0).items_center().child(primary(
        theme,
        "study:exam-add",
        save_label,
        30.0,
        State::add_exam,
    ));
    if planner.editing_id.is_some() {
        actions = actions.child(secondary(
            theme,
            "study:exam-cancel",
            i18n::t(Msg::Cancel),
            30.0,
            State::cancel_edit_exam,
        ));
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
            row().w_full().gap(8.0).items_center().child(
                field(
                    theme,
                    "study:exam-scope",
                    i18n::t(Msg::StudyExamScope),
                    i18n::t(Msg::StudyScopeExample),
                    &planner.subject,
                    |state| &mut state.study.planner.subject,
                )
                .on_submit(|state: &mut State, _: &mut Tx| state.add_exam()),
            ),
        )
        .child(
            text(strings::priority_notes_field())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .w_full(),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    field(
                        theme,
                        "study:exam-priority",
                        strings::priority_notes_field(),
                        strings::priority_notes_placeholder(),
                        &planner.priority,
                        |state| &mut state.study.planner.priority,
                    )
                    .on_submit(|state: &mut State, _: &mut Tx| state.add_exam()),
                )
                .child(actions),
        );
    if let Some(error) = &planner.error {
        card = card.child(warning_banner(theme, Some("study:planner-error"), error));
    }
    card
}

fn exam_row(theme: &Theme, row_data: &ExamRow) -> El {
    let exam = &row_data.exam;
    let plan = &row_data.plan;
    let when = strings::exam_countdown(plan);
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
    let mut chips = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &strings::new_per_day(plan.new_cards_per_day()),
        ))
        .child(chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &strings::due_today(row_data.due_today),
        ));
    if !exam.priority_notes.is_empty() {
        chips = chips.child(
            chip(
                theme.tint,
                theme.text_muted,
                theme.border,
                &strings::priority_notes_badge(exam.priority_notes.len()),
            )
            .key(format!("study:exam-priority:{}", exam.id)),
        );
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
        .child(chips);
    if !plan.is_feasible() {
        let warning = match plan.status() {
            PlanStatus::Past => i18n::t(Msg::StudyExamPast).to_owned(),
            PlanStatus::Today | PlanStatus::Ahead => strings::behind_plan(plan.new_cards),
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
    let edit_id = id.clone();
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
        .child(
            crate::widgets::ghost_button(
                theme,
                format!("study:exam-edit:{}", exam.id),
                strings::edit_exam(),
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.begin_edit_exam(&edit_id);
                tx.scroll_into_view_in("study:body", "study:exam-name");
                tx.focus("study:exam-name", true);
            }),
        )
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
            let retention = strings::retention(progress.retention);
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
                        strings::card_states(progress.new, progress.learning, progress.mature),
                    )),
            );
            card = card
                .child(divider(theme))
                .child(activity_section(theme, &overview.activity))
                .child(divider(theme))
                .child(retention_section(theme, &overview.retention))
                .child(divider(theme))
                .child(forecast_section(theme, &overview.forecast));
            if !progress.failed.is_empty() {
                // The rows name the note, so a note with several failed cards is one row with
                // the failures added up.
                let mut by_note: BTreeMap<&str, usize> = BTreeMap::new();
                for (card_id, count) in &progress.failed {
                    let note = card_id.split("#^").next().unwrap_or(card_id);
                    *by_note.entry(note).or_default() += count;
                }
                let mut notes: Vec<(&str, usize)> = by_note.into_iter().collect();
                notes.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
                let mut list = col()
                    .w_full()
                    .gap(6.0)
                    .child(
                        text(i18n::t(Msg::StudyMostFailed))
                            .font(theme::ui_small(600.0))
                            .color(theme.text_faint),
                    )
                    .mt(2.0);
                for (note, count) in notes.into_iter().take(FAILED_SHOWN) {
                    let review = note.to_owned();
                    let open = review.clone();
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
                            ))
                            .child(secondary(
                                theme,
                                format!("study:failed-review:{note}"),
                                strings::quick(),
                                28.0,
                                move |state| {
                                    state.start_session(Scope::Note(review.clone()), Mode::Quick);
                                },
                            ))
                            .child(
                                crate::widgets::ghost_button(
                                    theme,
                                    format!("study:failed-open:{note}"),
                                    i18n::t(Msg::StudyOpenNote),
                                )
                                .on_press_tx(
                                    move |state: &mut State, tx: &mut Tx| {
                                        state.close_study();
                                        state.open_search_match(&open, None, tx);
                                    },
                                ),
                            ),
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

/// The twelve-week activity grid: one rounded cell per day, shaded by how many reviews it holds.
fn activity_section(theme: &Theme, days: &[ActivityDay]) -> El {
    let total: usize = days.iter().map(|day| day.reviews).sum();
    col()
        .key("study:activity")
        .w_full()
        .gap(8.0)
        .child(sub_title(
            theme,
            strings::heatmap_title(),
            Some(
                text(strings::heatmap_summary(total))
                    .font(theme::ui_small(500.0))
                    .color(theme.text_muted)
                    .nowrap(),
            ),
        ))
        .child(activity_grid(theme, days))
        .child(heatmap_legend(theme))
}

fn activity_grid(theme: &Theme, days: &[ActivityDay]) -> El {
    let total: usize = days.iter().map(|day| day.reviews).sum();
    let mut grid = col()
        .key("study:heatmap")
        .role("img")
        .label(strings::heatmap_summary(total))
        .w_full()
        .gap(HEATMAP_GAP);
    // A column is one week and a row is the same day of each week, so the grid reads as a
    // calendar even though it carries no weekday labels.
    for line_index in 0..7 {
        let mut line = row().w_full().gap(HEATMAP_GAP);
        for week in 0..HEATMAP_WEEKS {
            let Some(day) = days.get(week * 7 + line_index) else {
                continue;
            };
            line = line.child(heatmap_cell(theme, *day));
        }
        grid = grid.child(line);
    }
    grid
}

fn heatmap_cell(theme: &Theme, day: ActivityDay) -> El {
    let date = format_date(day.date);
    let tone = heatmap_tone(theme, day.reviews);
    el().key(format!("study:heatmap-day:{date}"))
        .label(strings::heatmap_day(&date, day.reviews))
        .grow(1.0)
        .h(HEATMAP_CELL)
        .radius(3.0)
        .fill(tone)
}

/// The four heatmap tiers: no review sits in the recessed track, and the three shaded tiers step
/// the accent up so a busy week reads before any number does.
fn heatmap_tone(theme: &Theme, reviews: usize) -> Color {
    match reviews {
        0 => heatmap_track(theme),
        1..=3 => theme.accent.alpha(if theme.dark { 0.45 } else { 0.30 }),
        4..=9 => theme.accent.alpha(if theme.dark { 0.70 } else { 0.55 }),
        _ => theme.accent.alpha(if theme.dark { 0.95 } else { 0.82 }),
    }
}

/// The empty cell: a recessed step below the card in any palette. Derived from the card's own
/// fill and the text color, because a theme's track token can sit too close to its surface to
/// read as a grid.
fn heatmap_track(theme: &Theme) -> Color {
    theme
        .bg_secondary
        .mix(theme.text_normal, if theme.dark { 0.07 } else { 0.12 })
}

fn heatmap_legend(theme: &Theme) -> El {
    let mut legend = row().w_full().gap(5.0).items_center().justify_end().child(
        text(strings::legend_less())
            .font(theme::ui_small(400.0))
            .color(theme.text_faint)
            .nowrap(),
    );
    for reviews in [0, 1, 4, 10] {
        legend = legend.child(
            el().size(10.0, 10.0)
                .radius(2.0)
                .fill(heatmap_tone(theme, reviews)),
        );
    }
    legend.child(
        text(strings::legend_more())
            .font(theme::ui_small(400.0))
            .color(theme.text_faint)
            .nowrap(),
    )
}

/// Observed retention of each folder and exam over the last 30 days, one row each, with a dash
/// before a subject has a review in the window.
fn retention_section(theme: &Theme, rows: &[SubjectRetention]) -> El {
    let mut section = col()
        .key("study:retention")
        .w_full()
        .gap(0.0)
        .child(sub_title(
            theme,
            strings::retention_by_subject_title(),
            None,
        ));
    if rows.is_empty() {
        return section.child(col().mt(6.0).child(hint(theme, strings::retention_empty())));
    }
    // Reviewed subjects lead, so a vault with many folders keeps its useful rows in reach.
    let mut rows: Vec<&SubjectRetention> = rows.iter().collect();
    rows.sort_by(|left, right| {
        right
            .reviews
            .cmp(&left.reviews)
            .then_with(|| left.subject.cmp(&right.subject))
    });
    let shown = rows.len().min(RETENTION_SHOWN);
    section = section.child(retention_header(theme));
    for row in &rows[..shown] {
        section = section.child(retention_row(theme, row));
    }
    if rows.len() > shown {
        section = section.child(
            text(strings::retention_more(rows.len() - shown))
                .font(theme::ui_small(400.0))
                .color(theme.text_faint)
                .w_full()
                .mt(4.0),
        );
    }
    section
}

fn retention_header(theme: &Theme) -> El {
    row()
        .w_full()
        .py(6.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(strings::subject_column())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .nowrap(),
        )
        .child(
            text(strings::reviews_column())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .w(REVIEWS_WIDTH)
                .align(Align::End)
                .nowrap(),
        )
        .child(
            text(strings::retention_column())
                .font(theme::ui_small(500.0))
                .color(theme.text_faint)
                .w(RETENTION_WIDTH)
                .align(Align::End)
                .nowrap(),
        )
}

fn retention_row(theme: &Theme, subject: &SubjectRetention) -> El {
    row()
        .key(format!("study:retention-row:{}", subject.subject))
        .w_full()
        .py(5.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.60))
        .child(
            text(subject.subject.clone())
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(subject.reviews.to_string())
                .font(theme::ui_small(500.0))
                .color(theme.text_muted)
                .w(REVIEWS_WIDTH)
                .align(Align::End)
                .nowrap(),
        )
        .child(
            text(strings::observed_retention(subject.retention))
                .font(theme::ui_small(600.0))
                .color(if subject.retention.is_some() {
                    theme.text_normal
                } else {
                    theme.text_faint
                })
                .w(RETENTION_WIDTH)
                .align(Align::End)
                .nowrap(),
        )
}

/// The next 30 days of due cards as one bar each: the first day stacks whatever is already
/// overdue above the cards due today, and the rest grow from the baseline.
fn forecast_section(theme: &Theme, days: &[ForecastDay]) -> El {
    let overdue = days.first().map_or(0, |day| day.overdue);
    let due: usize = days.iter().map(|day| day.due).sum();
    let daily: Vec<usize> = days
        .iter()
        .enumerate()
        .map(|(index, day)| day.due + if index == 0 { day.overdue } else { 0 })
        .collect();
    let peak = daily.iter().copied().max().unwrap_or(0);
    let mut section = col()
        .key("study:forecast")
        .w_full()
        .gap(8.0)
        .child(sub_title(
            theme,
            strings::forecast_title(),
            (overdue > 0).then(|| {
                chip(
                    theme.warning.alpha(0.14),
                    theme.warning,
                    theme.warning.alpha(0.32),
                    &strings::forecast_overdue(overdue),
                )
                .key("study:forecast-overdue")
            }),
        ));
    if due + overdue == 0 {
        return section.child(hint(theme, strings::forecast_empty()));
    }
    let mut summary = row().w_full().gap(6.0).items_center();
    if let Some(index) = daily.iter().position(|count| *count == peak) {
        summary = summary.child(chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &strings::forecast_peak(peak, &format_date(days[index].date)),
        ));
    }
    section = section
        .child(summary.child(chip(
            theme.tint,
            theme.text_muted,
            theme.border,
            &strings::forecast_total(due),
        )))
        .child(forecast_bars(theme, days, peak))
        .child(forecast_axis(theme, days));
    section
}

fn forecast_bars(theme: &Theme, days: &[ForecastDay], peak: usize) -> El {
    let scale = peak.max(1) as f32;
    let due: usize = days.iter().map(|day| day.due).sum();
    let mut bars = row()
        .key("study:forecast-bars")
        .role("img")
        .label(strings::forecast_total(due))
        .w_full()
        .h(FORECAST_HEIGHT)
        .gap(FORECAST_BAR_GAP)
        .items_end()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border);
    for (index, day) in days.iter().enumerate() {
        let mut column = col()
            .key(format!("study:forecast-day:{index}"))
            .label(strings::forecast_day(
                &format_date(day.date),
                day.due + if index == 0 { day.overdue } else { 0 },
            ))
            .grow(1.0)
            .min_w(0.0)
            .h(FORECAST_HEIGHT)
            .justify_end();
        if index == 0 && day.overdue > 0 {
            column = column.child(forecast_bar(
                theme,
                day.overdue as f32 / scale,
                theme.warning,
            ));
        }
        if day.due > 0 || day.overdue == 0 {
            column = column.child(forecast_bar(theme, day.due as f32 / scale, theme.accent));
        }
        bars = bars.child(column);
    }
    bars
}

fn forecast_bar(theme: &Theme, fraction: f32, tone: Color) -> El {
    let fraction = fraction.clamp(0.0, 1.0);
    let height = if fraction > 0.0 {
        (FORECAST_HEIGHT * fraction).max(4.0)
    } else {
        2.0
    };
    el().w_full()
        .h(height)
        .radius(2.0)
        .fill(if fraction > 0.0 { tone } else { theme.track })
}

fn forecast_axis(theme: &Theme, days: &[ForecastDay]) -> El {
    let mut axis = row()
        .key("study:forecast-range")
        .w_full()
        .items_center()
        .child(
            text(strings::today_label())
                .font(theme::ui_small(400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
        .child(spacer());
    if let Some(last) = days.last() {
        axis = axis.child(
            text(format_date(last.date))
                .font(theme::ui_small(400.0))
                .color(theme.text_faint)
                .nowrap(),
        );
    }
    axis
}

/// A hairline between two sections of the same card.
fn divider(theme: &Theme) -> El {
    el().w_full().h(1.0).fill(theme.border)
}

/// A small label above a chart or a table, with an optional trailing summary.
fn sub_title(theme: &Theme, title: &str, trailing: Option<El>) -> El {
    let mut line = row().w_full().gap(8.0).items_center().child(
        text(title.to_owned())
            .font(theme::ui_small(600.0))
            .color(theme.text_faint),
    );
    if let Some(trailing) = trailing {
        line = line.child(spacer()).child(trailing);
    }
    line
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
                text(strings::scope_label(scope))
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
        .fill(tone.alpha(0.11))
        .border_sides([1.0, 1.0, 2.0, 1.0], tone.alpha(0.30))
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
    let key = key.into();
    crate::widgets::button_at(theme, &key, label, crate::widgets::Tier::Primary, height)
        .on_press(press)
}

fn secondary(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    height: f32,
    press: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    crate::widgets::button_at(theme, &key, label, crate::widgets::Tier::Secondary, height)
        .on_press(press)
}

fn ghost(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    press: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    crate::widgets::ghost_button(theme, key, label).on_press(press)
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
    let label = strings::unsaved_banner(count, writing, state.study.close_when_saved.is_some());
    Some(
        row()
            .key("study:unsaved")
            .role("status")
            .label(strings::unsaved_title(count))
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

#[cfg(test)]
mod tone_tests {
    use super::*;

    fn contrast(foreground: Color, background: Color) -> f32 {
        let (a, b) = (foreground.luminance(), background.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_rating_label_stays_aa_while_hovered_and_pressed() {
        for dark in [true, false] {
            let mut config = core_config::Settings::default();
            if dark {
                config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
            } else {
                config.appearance.theme = "obsidian-light".to_owned();
                config.appearance.mode = core_config::ThemeMode::Light;
            }
            let theme = Theme::from_config(&config, dark);
            for rating in RATINGS {
                let tone = rating_tone(&theme, rating);
                // The three fills the button paints: at rest, hovered and pressed.
                for tint in [0.04, 0.06, 0.09] {
                    let fill = theme.bg_elevated.mix(tone, tint);
                    let ratio = contrast(tone, fill);
                    assert!(
                        ratio >= 4.5,
                        "{rating:?} at {tint:.2} is {ratio:.2}:1 (dark={dark})"
                    );
                }
            }
        }
    }
}
