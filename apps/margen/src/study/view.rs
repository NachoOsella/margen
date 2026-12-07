//! The study overlay: the session card with its answer and ratings, the end-of-session summary,
//! the Study Hub with its decks, subject filter, exams and progress, and the unsaved-ratings bar.
//!
//! Every screen shares one modal shape: a fixed header, a body that scrolls, and a fixed action
//! bar. Only the body scrolls, so a long answer never pushes the rating buttons out of reach.
//! The modal sizes itself from the window, so the hub opens wide on a desktop and folds to one
//! column on a narrow window without clipping.

use std::collections::BTreeMap;

use core_review::{
    ActivityDay, EXAM_WINDOW_DAYS, ForecastDay, PlanStatus, Rating, SubjectRetention, format_date,
};
use rune::{
    Align, Color, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, icon, row, spacer, text,
    text_input,
};

use super::store::{CardMaturity, DeckSummary, ROOT_DECK};
use super::{
    ExamRow, Mode, Overlay, Overview, Pending, Planner, RATINGS, Scope, Session, Summary, rich,
    strings,
};
use crate::State;
use crate::ai::strings::Label;
use crate::i18n::{self, Msg};
use crate::icons;
use crate::motion;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};

/// The session card's stage, and the hub at its widest.
const CARD_WIDTH: f32 = 760.0;
const HUB_WIDTH: f32 = 940.0;
/// Below this window width the hub stacks its two columns.
const HUB_TWO_COLUMNS: f32 = 920.0;
/// Room the modal leaves around itself inside the window.
const WINDOW_MARGIN: f32 = 32.0;
/// Tallest a modal grows, and the window height assumed before the first layout reports one.
const MAX_HEIGHT: f32 = 860.0;
const FALLBACK_WINDOW_HEIGHT: f32 = 844.0;
/// Padding around a modal's body and its action bar.
const PAD: f32 = 24.0;
const RADIUS: f32 = 8.0;
/// The header row of every screen.
const HEADER_HEIGHT: f32 = 52.0;
/// The hub's fixed strip with the daily review, measured to give the body the rest.
const HERO_HEIGHT: f32 = 84.0;
/// Height of the footer under a session card, kept out of the body's share.
const CARD_FOOTER_HEIGHT: f32 = 124.0;
/// The radius of the cards inside a modal: the question stage, tiles, decks and exams.
const CARD_RADIUS: f32 = 10.0;

/// Most of the failed notes the hub lists.
const FAILED_SHOWN: usize = 5;
/// The 12-week activity grid: one square per day, seven rows a week.
const HEATMAP_CELL: f32 = 16.0;
const HEATMAP_GAP: f32 = 4.0;
/// The workload forecast's plot and the room the bars grow in.
const FORECAST_HEIGHT: f32 = 64.0;
const FORECAST_BAR_GAP: f32 = 2.0;
/// The mastery meter at the end of a deck row, one width so the meters line up.
const DECK_METER: f32 = 72.0;
/// The numeric columns of the retention table.
const REVIEWS_WIDTH: f32 = 58.0;
const RETENTION_BAR: f32 = 64.0;
const RETENTION_VALUE: f32 = 42.0;
/// Most subjects the retention table lists before it points at the rest.
const RETENTION_SHOWN: usize = 8;
/// Observed retention at or above this reads as healthy, and below the second as at risk.
const RETENTION_HEALTHY: f64 = 0.85;
const RETENTION_AT_RISK: f64 = 0.70;
/// The shortest a day of the exam calendar grows: its number, a due count and one exam.
const CALENDAR_CELL_HEIGHT: f32 = 60.0;

pub fn view(theme: &Theme, state: &State) -> El {
    let content = match &state.study.overlay {
        Some(Overlay::Loading(scope)) => notice(
            theme,
            state,
            Notice {
                key: "study:loading",
                warn: false,
                title: i18n::t(Msg::StudyLoading),
                detail: &strings::scope_label(scope),
            },
            None,
        ),
        Some(Overlay::Empty {
            scope,
            later,
            skipped,
        }) => empty(theme, state, scope, *later, *skipped),
        Some(Overlay::Error(error)) => notice(
            theme,
            state,
            Notice {
                key: "study:error",
                warn: true,
                title: i18n::t(Msg::StudyCouldNotStart),
                detail: error,
            },
            Some(notice_actions(theme)),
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

// Type. Every size follows the configured UI font and size, so the overlay reads like the rest
// of the shell at any scale.

/// Secondary UI text: captions, chips, axis labels and keycaps.
fn small(theme: &Theme, weight: f32) -> TextStyle {
    let size = (theme.ui_size - 2.0).max(9.0);
    theme.ui_at(size, weight).lh((size * 1.36).round())
}

/// The eyebrow over a group: small, heavier and a touch tracked.
fn eyebrow(theme: &Theme) -> TextStyle {
    small(theme, 600.0).tracking(0.3)
}

/// A modal's title and a section heading.
fn title_font(theme: &Theme) -> TextStyle {
    let size = theme.ui_size + 1.0;
    theme.ui_at(size, 600.0).lh((size * 1.4).round())
}

/// A display figure: a KPI value or a summary headline, `step` points over the UI size.
fn figure(theme: &Theme, step: f32) -> TextStyle {
    let size = theme.ui_size + step;
    theme
        .ui_at(size, 600.0)
        .lh((size * 1.25).round())
        .features("'tnum' 1")
}

// The modal shell.

/// The window's height once layout has reported it.
fn window_height(state: &State) -> f32 {
    if state.window_height > 0.0 {
        state.window_height
    } else {
        FALLBACK_WINDOW_HEIGHT
    }
}

/// The tallest a modal may be in this window.
fn panel_max_height(state: &State) -> f32 {
    (window_height(state) - 2.0 * WINDOW_MARGIN).clamp(320.0, MAX_HEIGHT)
}

/// A modal's width: `ideal`, or what the window leaves around it.
fn panel_width(state: &State, ideal: f32) -> f32 {
    (state.window_width - 2.0 * WINDOW_MARGIN).clamp(320.0, ideal)
}

/// The dialog itself: a fixed header, the scrolling body and, when the screen has one, a fixed
/// action bar.
fn modal(
    theme: &Theme,
    state: &State,
    width: f32,
    label: &str,
    header: El,
    body: El,
    footer: Option<El>,
) -> El {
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
        .w(panel_width(state, width))
        .max_h(panel_max_height(state))
        .radius(RADIUS + 4.0)
        .clip_rounded(RADIUS + 4.0)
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

/// The part of the modal that scrolls: everything between the fixed parts. It grows with its
/// content up to what the window leaves after `fixed`, then scrolls.
fn scrolling(state: &State, fixed: f32, content: El) -> El {
    col()
        .key("study:body")
        .w_full()
        .min_h(0.0)
        .max_h((panel_max_height(state) - fixed).max(120.0))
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
        .fill(theme.bg_secondary.mix(theme.bg_elevated, 0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .child(actions)
}

/// A header without counters: the title and the close button.
fn plain_header(theme: &Theme, title: &str) -> El {
    row()
        .w_full()
        .h(HEADER_HEIGHT)
        .px(PAD)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(title.to_owned())
                .font(title_font(theme))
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
        .size(28.0, 28.0)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.94)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .on_press(|state: &mut State| state.close_study())
        .child(icon(&icons::CLOSE, 14.0).color(theme.text_muted))
}

// Loading, empty and error screens.

struct Notice<'a> {
    key: &'a str,
    /// An error: the title takes the warning ink.
    warn: bool,
    title: &'a str,
    detail: &'a str,
}

fn notice(theme: &Theme, state: &State, notice: Notice, action: Option<El>) -> El {
    let mut content = col()
        .key(notice.key)
        .w_full()
        .px(PAD)
        .pt(28.0)
        .pb(28.0)
        .gap(8.0)
        .child(
            text(notice.title.to_owned())
                .font(figure(theme, 3.0))
                .color(if notice.warn {
                    theme.warning
                } else {
                    theme.text_normal
                })
                .w_full()
                .wrap(),
        );
    if !notice.detail.is_empty() {
        content = content.child(
            text(notice.detail.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        );
    }
    let fixed = HEADER_HEIGHT + 70.0;
    modal(
        theme,
        state,
        560.0,
        notice.title,
        plain_header(theme, i18n::t(Msg::StudySession)),
        scrolling(state, fixed, content),
        Some(footer_bar(
            theme,
            action.unwrap_or_else(|| {
                primary(theme, "study:dismiss", i18n::t(Msg::Close), 36.0, |state| {
                    state.close_study()
                })
                .w_full()
                .center()
                .autofocus()
            }),
        )),
    )
}

/// The hub as the way forward, with a quiet close beside it.
fn notice_actions(theme: &Theme) -> El {
    row()
        .w_full()
        .gap(8.0)
        .child(
            secondary(
                theme,
                "study:dismiss",
                i18n::t(Msg::Close),
                36.0,
                State::close_study,
            )
            .center(),
        )
        .child(
            hub_button(theme, Tier::Primary)
                .grow(1.0)
                .center()
                .autofocus(),
        )
}

fn empty(theme: &Theme, state: &State, scope: &Scope, later: usize, skipped: usize) -> El {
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
    notice(
        theme,
        state,
        Notice {
            key: "study:empty",
            warn: false,
            title: i18n::t(Msg::StudyNoCards),
            detail: &detail,
        },
        Some(notice_actions(theme)),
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
        return notice(
            theme,
            state,
            Notice {
                key: "study:no-card",
                warn: false,
                title: i18n::t(Msg::StudyNoCard),
                detail: "",
            },
            None,
        );
    };
    let can_skip = state.study.can_skip_card();
    let maturity_tone = match current.maturity {
        CardMaturity::New => theme.accent,
        CardMaturity::Learning => rating_tone(theme, Rating::Hard),
        CardMaturity::Mature => rating_tone(theme, Rating::Good),
    };
    let mut meta = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(source_link(theme, &current.note))
        .child(spacer())
        .child(
            chip(
                theme,
                strings::card_kind(current.kind),
                theme.text_muted,
                false,
            )
            .key("study:card-kind"),
        )
        .child(
            chip(
                theme,
                strings::maturity(current.maturity),
                maturity_tone,
                true,
            )
            .key("study:card-maturity"),
        );
    let explain = state.study_card_to_explain().is_some();
    if explain && session.revealed {
        meta = meta
            .child(el().w(2.0))
            .child(explain_button(theme, Label::ExplainWithAi.text()));
    }
    if can_skip {
        meta = meta.child(el().w(2.0)).child(skip_button(theme));
    }
    // The card itself: a framed sheet on the note's own surface, so the question and the answer
    // read like a page of the vault rather than another panel of chrome.
    let mut sheet = col()
        .key("study:stage")
        .w_full()
        .px(28.0)
        .pt(22.0)
        .pb(26.0)
        .gap(14.0)
        .radius(CARD_RADIUS)
        .fill(stage_fill(theme))
        .border(1.0, theme.border)
        .child(side_label(
            theme,
            strings::question_label(),
            heading_ink(theme),
        ))
        .child(front_body(theme, state, &current.note, &current.front));
    if session.revealed {
        sheet = sheet.child(reveal_rule(theme)).child(back_body(
            theme,
            state,
            &current.note,
            &current.back,
        ));
    }
    let mut stage = col()
        .w_full()
        .px(PAD)
        .pt(16.0)
        .pb(22.0)
        .gap(14.0)
        .child(meta)
        .child(sheet);
    // The card rated Again is gone from the stage, so its explanation is offered under the
    // next question until that one is answered.
    if explain && !session.revealed {
        stage = stage.child(missed_card_row(theme));
    }
    if session.dropped > 0 {
        stage = stage.child(warning_banner(
            theme,
            None,
            &strings::cards_left(session.dropped),
        ));
    }
    modal(
        theme,
        state,
        CARD_WIDTH,
        i18n::t(Msg::StudySession),
        card_header(theme, session),
        scrolling(state, HEADER_HEIGHT + 2.0 + CARD_FOOTER_HEIGHT, stage),
        Some(card_footer(theme, session, pending, save_error)),
    )
}

/// The header of a session: the mode and the scope as one line of text, the counter and a mock
/// exam's countdown, over the hairline that measures the session.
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
                theme,
                strings::mode_name(session.mode),
                mode_tone(theme, session.mode),
                true,
            )
            .key("study:mode"),
        );
    if let Some(scope) = scope_label(&session.scope) {
        header = header.child(
            text(scope)
                .key("study:scope")
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .min_w(0.0)
                .max_w(260.0)
                .truncate(),
        );
    }
    header = header.child(spacer());
    if let Some(seconds) = session.remaining {
        let low = seconds <= 60;
        header = header.child(
            text(strings::mock_timer(seconds))
                .key("study:timer")
                .role("timer")
                .label(strings::time_left(seconds))
                .font(theme.ui(600.0).features("'tnum' 1"))
                .color(if low {
                    theme.warning
                } else {
                    theme.text_normal
                })
                .nowrap(),
        );
        header = header.child(separator(theme));
    }
    header = header
        .child(
            text(strings::progress(shown, total))
                .key("study:progress")
                .font(theme.ui(500.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(el().w(8.0))
        .child(close_icon(theme));
    col()
        .w_full()
        .child(header)
        .child(progress_track(theme, fraction.clamp(0.0, 1.0)))
}

/// The thin track under the header: the session's share already shown, with a rounded leading
/// edge so the fill reads as progress rather than a border.
fn progress_track(theme: &Theme, fraction: f32) -> El {
    let mut track_el = el().w_full().h(3.0).fill(theme.border.alpha(0.55));
    if fraction > 0.0 {
        track_el = track_el.child(
            el().w_frac(fraction)
                .h(3.0)
                .corners([0.0, 1.5, 1.5, 0.0])
                .fill(theme.accent),
        );
    }
    track_el
}

/// The note a card comes from, as quiet text with its key. A press opens it at the card, which
/// closes the session.
fn source_link(theme: &Theme, note: &str) -> El {
    row()
        .key("study:source")
        .role("button")
        .label(i18n::t(Msg::StudyOpenNote))
        .focusable(true)
        .min_w(0.0)
        .shrink()
        .h(24.0)
        .px(4.0)
        .ml(-4.0)
        .gap(6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_scale(0.98)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_card_note(tx))
        .child(
            text(note.to_owned())
                .font(small(theme, 500.0))
                .color(theme.text_muted)
                .min_w(0.0)
                .max_w(320.0)
                .truncate(),
        )
        .child(keycap(theme, "o"))
}

/// The quiet "Explain with AI" action beside the card's source, with its `e` keycap.
fn explain_button(theme: &Theme, label: &str) -> El {
    row()
        .key("study:ai-explain")
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .h(26.0)
        .pl(8.0)
        .pr(3.0)
        .gap(6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.accent_soft)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.explain_study_card_with_ai(tx))
        .child(
            icon(&icons::SPARKLE, 13.0)
                .color(theme.accent)
                .group_color(theme.accent),
        )
        .child(
            text(label.to_owned())
                .font(small(theme, 500.0))
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(keycap(theme, "e"))
}

/// Under the next question after an Again: a quiet line offering to explain the missed card.
fn missed_card_row(theme: &Theme) -> El {
    let note = match i18n::active() {
        i18n::Lang::Es => "¿Fallaste la tarjeta anterior?",
        i18n::Lang::En => "Missed the last card?",
    };
    row()
        .key("study:ai-missed")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text(note)
                .font(small(theme, 400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
        .child(explain_button(theme, Label::ExplainWithAi.text()))
}

/// A compact AI action on an exam: a sparkle and a short word, named in full for assistive
/// technology and in its tooltip.
fn ai_pill(
    theme: &Theme,
    key: String,
    short: &str,
    full: &str,
    run: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(full)
        .help(full)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .h(28.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.accent_soft)
        .hover_fill(theme.accent.alpha(0.22))
        .press_fill(theme.accent.alpha(0.28))
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.accent)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.study_ai_action(tx, |state, tx| run(state, tx));
        })
        .child(icon(&icons::SPARKLE, 12.0).color(theme.accent))
        .child(
            text(short.to_owned())
                .font(small(theme, 600.0))
                .color(theme.accent)
                .nowrap(),
        )
}

/// The quiet button that sends the card to the end of the session.
fn skip_button(theme: &Theme) -> El {
    row()
        .key("study:skip")
        .role("button")
        .label(strings::skip_card())
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .pl(9.0)
        .pr(3.0)
        .gap(6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .on_press_tx(State::skip_card_from_input)
        .child(
            text(strings::skip_card())
                .font(small(theme, 500.0))
                .color(theme.text_muted)
                .nowrap(),
        )
        .child(keycap(theme, "s"))
}

/// The question side of the card, drawn with Markdown, code, images, LaTeX and cloze pills.
fn front_body(theme: &Theme, state: &State, note: &str, front: &str) -> El {
    rich::render_front(theme, state, note, front, "study:front")
}

/// The answer side, shown under the rule that separates it from the question.
fn back_body(theme: &Theme, state: &State, note: &str, back: &str) -> El {
    rich::render_back(theme, state, note, back, "study:back")
}

/// The rule between the question and the answer: the answer's label in the accent, then a
/// hairline that runs to the sheet's edge.
fn reveal_rule(theme: &Theme) -> El {
    row()
        .key("study:reveal-rule")
        .w_full()
        .pt(6.0)
        .items_center()
        .gap(10.0)
        .child(side_label(theme, strings::answer_label(), theme.accent))
        .child(el().h(1.0).grow(1.0).fill(theme.border))
}

/// The small label that names a side of the card: a dot and a tracked word in the side's ink.
fn side_label(theme: &Theme, label: &str, tone: Color) -> El {
    row()
        .gap(7.0)
        .items_center()
        .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
        .child(
            text(label.to_owned())
                .font(eyebrow(theme))
                .color(tone)
                .nowrap(),
        )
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
        .py(16.0)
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
    footer
}

fn reveal_button(theme: &Theme) -> El {
    let label = i18n::t(Msg::StudyShowAnswer);
    el().key("study:reveal")
        .role("button")
        .label(label)
        .help(label)
        .help_keys([i18n::t(Msg::StudyKeySpace)])
        .help_above()
        .focusable(true)
        .autofocus()
        .press_on_return()
        .w_full()
        .h(48.0)
        .radius(RADIUS)
        .center()
        .fill(theme.accent)
        .hover_fill(theme.accent_hover)
        .press_fill(theme.accent_press)
        .press_scale(0.985)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(theme.on_accent.alpha(0.6))
        .on_press(|state: &mut State| state.reveal_card())
        .child(
            row()
                .items_center()
                .gap(10.0)
                .child(
                    text(label)
                        .font(theme.ui(600.0))
                        .color(theme.on_accent)
                        .press_color(theme.on_accent)
                        .nowrap(),
                )
                .child(
                    el().h(20.0)
                        .min_w(20.0)
                        .px(6.0)
                        .radius(4.0)
                        .center()
                        .fill(theme.on_accent.alpha(0.14))
                        .border_sides([1.0, 1.0, 2.0, 1.0], theme.on_accent.alpha(0.26))
                        .child(
                            text(i18n::t(Msg::StudyKeySpace))
                                .font(small(theme, 600.0))
                                .color(theme.on_accent)
                                .nowrap(),
                        ),
                ),
        )
}

fn rating_row(theme: &Theme, intervals: Option<[u32; 4]>) -> El {
    let mut buttons = row().w_full().gap(10.0);
    for (slot, rating) in RATINGS.into_iter().enumerate() {
        buttons = buttons.child(rating_button(
            theme,
            rating,
            intervals.map(|days| days[slot]),
        ));
    }
    buttons
}

/// The rest, hover and press tints a rating button mixes into the raised fill. The tone tests
/// hold every label to AA on all three.
const RATING_TINTS: [f32; 3] = [0.04, 0.06, 0.09];

fn rating_button(theme: &Theme, rating: Rating, interval: Option<u32>) -> El {
    let tone = rating_tone(theme, rating);
    let name = strings::rating_name(rating);
    // The name leads in the rating's hue, the interval it schedules sits under it in the
    // body ink, and the key rides on the right, so the four read as one calm row of choices.
    let mut caption = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(text(name).font(theme.ui(600.0)).color(tone).nowrap());
    let mut label = name.to_owned();
    if let Some(days) = interval {
        let interval = strings::interval(days);
        label = format!("{name}, {interval}");
        caption = caption.child(
            text(interval)
                .key(format!("study:rate-interval:{}", rating.level()))
                .font(small(theme, 500.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .nowrap(),
        );
    }
    let caption = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(caption)
        .child(tone_keycap(theme, rating.level().to_string(), tone));
    let [rest, hover, press] = RATING_TINTS;
    col()
        .key(format!("study:rate:{}", rating.level()))
        .role("button")
        .help(strings::rating_help(rating))
        .help_keys([rating.level().to_string()])
        .help_above()
        .label(label)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .min_w(0.0)
        .h(if interval.is_some() { 58.0 } else { 46.0 })
        .pl(14.0)
        .pr(12.0)
        .justify_center()
        .radius(RADIUS)
        // A neutral raised fill carrying a hint of the rating's hue: the label keeps its
        // contrast in every state, where a stronger tint of the label's own color washed it out.
        .fill(theme.bg_elevated.mix(tone, rest))
        .border(1.0, tone.alpha(if theme.dark { 0.30 } else { 0.28 }))
        .hover_fill(theme.bg_elevated.mix(tone, hover))
        .hover_border(tone.alpha(if theme.dark { 0.62 } else { 0.50 }))
        .press_fill(theme.bg_elevated.mix(tone, press))
        .press_scale(0.97)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
        .focus_border(tone.alpha(if theme.dark { 0.62 } else { 0.50 }))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| state.rate_card(rating, tx.clock()))
        .child(caption)
}

/// The four ratings, at AA text contrast on their own tinted fill in every state. A palette that
/// gives its headings hues of their own (Material Gruvbox) lends them: red, orange, green and
/// its aqua accent. Any other palette keeps the neutral set below.
fn rating_tone(theme: &Theme, rating: Rating) -> Color {
    if hued(theme) {
        let heading = match rating {
            Rating::Again => theme.md.headings[0],
            Rating::Hard => theme.md.headings[1],
            Rating::Good => theme.md.headings[2],
            Rating::Easy => theme.accent,
        };
        return legible_on_tint(theme, heading);
    }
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

/// Whether the palette paints its headings in hues of their own, as Material Gruvbox does
/// (red, orange, green, aqua, purple). A neutral palette draws them all in one ink.
fn hued(theme: &Theme) -> bool {
    let [h1, h2, h3, ..] = theme.md.headings;
    h1 != h2 && h2 != h3 && h1 != h3
}

/// The warm ink of a title or a section heading: the palette's own title color (Gruvbox's
/// orange), or the body ink in a palette whose title is not legible on the modal.
fn heading_ink(theme: &Theme) -> Color {
    if hued(theme) {
        theme.md.title
    } else {
        theme.text_normal
    }
}

/// The hue a session mode wears in its header chip: review in the accent, a quick review in the
/// palette's purple when it has one, a mock exam in the warning ink because it is timed.
fn mode_tone(theme: &Theme, mode: Mode) -> Color {
    match mode {
        Mode::Review => theme.accent,
        Mode::Quick if hued(theme) => theme.md.headings[5],
        Mode::Quick => theme.text_muted,
        Mode::Mock => theme.warning,
    }
}

fn contrast(foreground: Color, background: Color) -> f32 {
    let (a, b) = (foreground.luminance(), background.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `tone` stepped toward the far end of the palette until it reads at AA on the strongest tint a
/// rating button paints with it.
fn legible_on_tint(theme: &Theme, tone: Color) -> Color {
    let far = if theme.dark {
        Color::WHITE
    } else {
        Color::BLACK
    };
    let strongest = RATING_TINTS[RATING_TINTS.len() - 1];
    let mut lifted = tone;
    for step in 1..=12 {
        if contrast(lifted, theme.bg_elevated.mix(lifted, strongest)) >= 4.6 {
            break;
        }
        lifted = tone.mix(far, 0.05 * step as f32);
    }
    lifted
}

/// The sheet a card is drawn on: the note's own surface, a step away from the modal around it.
fn stage_fill(theme: &Theme) -> Color {
    if theme.dark {
        theme.bg_primary.mix(theme.bg_elevated, 0.25)
    } else {
        theme.bg_primary
    }
}

/// A raised card inside a modal: a tile, a deck or an exam.
fn surface(theme: &Theme) -> Color {
    if theme.dark {
        theme.bg_elevated.mix(theme.text_normal, 0.012)
    } else {
        theme.bg_primary
    }
}

/// A small pill: a label on a faint wash of `tone`. A `strong` chip writes in the tone; a quiet
/// one keeps the muted ink on a neutral wash.
fn chip(theme: &Theme, label: &str, tone: Color, strong: bool) -> El {
    let (fill, ink, edge) = if strong {
        (
            tone.alpha(if theme.dark { 0.13 } else { 0.10 }),
            tone,
            tone.alpha(if theme.dark { 0.30 } else { 0.28 }),
        )
    } else {
        (theme.tint, theme.text_muted, theme.border)
    };
    el().h(22.0)
        .px(8.0)
        .radius(11.0)
        .center()
        .fill(fill)
        .border(1.0, edge)
        .child(
            text(label.to_owned())
                .font(small(theme, 600.0))
                .color(ink)
                .nowrap(),
        )
}

fn saving_row(theme: &Theme) -> El {
    row()
        .key("study:saving")
        .w_full()
        .h(46.0)
        .px(14.0)
        .gap(10.0)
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
        .press_scale(0.99)
        .press_motion(motion::PRESS_DOWN, motion::PRESS_UP)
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
        .pt(24.0)
        .pb(26.0)
        .gap(20.0);
    if summary.timed_out {
        content = content.child(warning_banner(
            theme,
            Some("study:time-up"),
            i18n::t(Msg::StudyTimeUp),
        ));
    }
    content = content.child(summary_hero(theme, summary));
    content = content.child(summary_breakdown(theme, summary));
    if summary.mode != Mode::Review {
        content = content.child(
            text(i18n::t(Msg::StudyScheduleUnchanged))
                .key("study:unscheduled")
                .font(small(theme, 400.0))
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
        state,
        620.0,
        title,
        plain_header(theme, title),
        scrolling(state, HEADER_HEIGHT + 70.0, content),
        Some(footer_bar(
            theme,
            row()
                .w_full()
                .gap(8.0)
                .child(hub_button(theme, Tier::Ghost))
                .child(spacer())
                .child(secondary(
                    theme,
                    "study:retry-quick",
                    strings::retry_quick(),
                    36.0,
                    move |state| state.start_session(scope.clone(), Mode::Quick),
                ))
                .child(
                    primary(
                        theme,
                        "study:done",
                        i18n::t(Msg::StudyDone),
                        36.0,
                        |state| state.close_study(),
                    )
                    .min_w(96.0)
                    .center()
                    .autofocus(),
                ),
        )),
    )
}

fn hub_button(theme: &Theme, tier: Tier) -> El {
    widgets::button_at(theme, "study:open-planner", strings::open_hub(), tier, 36.0)
        .on_press(State::open_planner)
}

/// The headline: the count or the score, large.
fn summary_hero(theme: &Theme, summary: &Summary) -> El {
    let headline = if summary.mode == Mode::Mock {
        let right: usize = summary.results.iter().map(|(_, right, _)| right).sum();
        let asked = summary.total() + summary.unanswered;
        strings::mock_score(right, asked)
    } else {
        strings::reviewed(summary.total())
    };
    text(headline)
        .font(figure(theme, 9.0))
        .color(theme.text_normal)
        .w_full()
        .wrap()
}

/// The proportional breakdown: one stacked bar of the four ratings over a row each, or a mock
/// exam's score by note.
fn summary_breakdown(theme: &Theme, summary: &Summary) -> El {
    let mut list = col().w_full().gap(10.0);
    if summary.mode == Mode::Mock {
        for (note, right, asked) in &summary.results {
            let share = *right as f32 / (*asked).max(1) as f32;
            list = list.child(bar_row(
                theme,
                note_label(theme, note),
                strings::score(*right, *asked),
                share,
                score_tone(theme, f64::from(share)),
            ));
        }
        return list;
    }
    let total = summary.total();
    let scale = total.max(1) as f32;
    for (slot, count) in summary.rated.iter().enumerate() {
        list = list.child(bar_row(
            theme,
            rating_label(theme, slot),
            count.to_string(),
            *count as f32 / scale,
            rating_tone(theme, RATINGS[slot]),
        ));
    }
    list
}

fn note_label(theme: &Theme, note: &str) -> El {
    text(note.to_owned())
        .font(theme.ui(500.0))
        .color(theme.text_normal)
        .w(200.0)
        .truncate()
}

fn rating_label(theme: &Theme, slot: usize) -> El {
    let tone = rating_tone(theme, RATINGS[slot]);
    row()
        .w(110.0)
        .gap(8.0)
        .items_center()
        .child(el().size(8.0, 8.0).radius(2.0).fill(tone))
        .child(
            text(strings::rating_name(RATINGS[slot]))
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .nowrap(),
        )
}

/// One row of a breakdown: its label, a proportional bar and the value.
fn bar_row(theme: &Theme, label: El, value: String, fraction: f32, tone: Color) -> El {
    row()
        .w_full()
        .items_center()
        .gap(12.0)
        .child(label)
        .child(meter(theme, fraction, tone, 6.0).grow(1.0))
        .child(
            text(value)
                .font(small(theme, 500.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .w(70.0)
                .align(Align::End)
                .nowrap(),
        )
}

/// A thin horizontal meter: the recessed track with a filled share.
fn meter(theme: &Theme, fraction: f32, tone: Color, height: f32) -> El {
    let fraction = fraction.clamp(0.0, 1.0);
    let mut bar = el().h(height).radius(height / 2.0).fill(track(theme));
    if fraction > 0.0 {
        bar = bar.child(
            el().w_frac(fraction)
                .h(height)
                .radius(height / 2.0)
                .fill(tone),
        );
    }
    bar
}

/// A score's tone: the rating colors, so a retention or a mock result reads like a rating.
fn score_tone(theme: &Theme, share: f64) -> Color {
    if share >= RETENTION_HEALTHY {
        rating_tone(theme, Rating::Good)
    } else if share >= RETENTION_AT_RISK {
        rating_tone(theme, Rating::Hard)
    } else {
        rating_tone(theme, Rating::Again)
    }
}

// The Study Hub.

fn planner(theme: &Theme, state: &State) -> El {
    let planner = &state.study.planner;
    let overview = match &planner.overview {
        Some(Ok(overview)) => Some(overview),
        _ => None,
    };
    let two_columns = state.window_width >= HUB_TWO_COLUMNS;
    let mut study = col().w_full().min_w(0.0).gap(0.0);
    if let Some(overview) = overview
        && !overview.decks.is_empty()
    {
        study = study.child(decks_section(theme, &overview.decks));
    }
    study = study
        .child(subject_section(theme, planner))
        .child(exams_section(theme, state, planner));
    let analytics = progress_section(theme, planner.overview.as_ref());
    let content = if two_columns {
        row()
            .key("study:planner")
            .w_full()
            .items_start()
            .child(study.grow(1.0).px(PAD).pb(PAD))
            .child(
                analytics
                    .grow(1.0)
                    .self_stretch()
                    .px(PAD)
                    .pb(PAD)
                    .fill(theme.bg_secondary.mix(theme.bg_elevated, 0.55))
                    .border_sides([0.0, 0.0, 0.0, 1.0], theme.border),
            )
    } else {
        col()
            .key("study:planner")
            .w_full()
            .child(study.px(PAD))
            .child(
                analytics
                    .px(PAD)
                    .pb(PAD)
                    .border_sides([1.0, 0.0, 0.0, 0.0], theme.border),
            )
    };
    modal(
        theme,
        state,
        HUB_WIDTH,
        strings::hub_title(),
        hub_hero(theme, overview, state.settings.config.ai.enabled),
        scrolling(state, HERO_HEIGHT, content),
        None,
    )
}

/// The fixed strip over the hub: the title, what today holds, and the daily review.
fn hub_hero(theme: &Theme, overview: Option<&Overview>, ai: bool) -> El {
    let mut figures = row().gap(6.0).items_center();
    match overview {
        Some(overview) => {
            let due = overview
                .forecast
                .first()
                .map_or(0, |day| day.overdue + day.due);
            // What asks for action today wears a hue; the size of the collection stays quiet.
            figures = figures
                .child(chip(
                    theme,
                    &strings::due_count(due),
                    rating_tone(theme, Rating::Hard),
                    due > 0,
                ))
                .child(chip(
                    theme,
                    &strings::new_count(overview.progress.new),
                    theme.accent,
                    overview.progress.new > 0,
                ))
                .child(chip(
                    theme,
                    &strings::cards(overview.cards),
                    theme.text_muted,
                    false,
                ));
            if overview.progress.streak > 0 {
                figures = figures.child(chip(
                    theme,
                    &strings::streak_badge(overview.progress.streak),
                    rating_tone(theme, Rating::Good),
                    true,
                ));
            }
        }
        None => {
            figures = figures.child(
                text(i18n::t(Msg::StudyLoading))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .nowrap(),
            );
        }
    }
    let mut hero = row()
        .key("study:hero")
        .w_full()
        .h(HERO_HEIGHT)
        .pl(PAD)
        .pr(PAD - 6.0)
        .gap(12.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(7.0)
                .child(
                    text(strings::hub_title())
                        .font(figure(theme, 5.0))
                        .color(heading_ink(theme))
                        .nowrap(),
                )
                .child(figures.key("study:today")),
        );
    if ai {
        hero = hero.child(
            widgets::button_at(
                theme,
                "study:ai-weak-topics",
                Label::PracticeWeakTopics.text(),
                Tier::Secondary,
                36.0,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.study_ai_action(tx, |state, tx| state.ai_practice_weak_topics(None, tx));
            }),
        );
    }
    hero.child(primary(
        theme,
        "study:start-vault",
        strings::start_daily(),
        36.0,
        |state| state.start_study(Scope::Vault),
    ))
    .child(close_icon(theme))
}

/// One hub section: its heading line over the content, under a full-bleed hairline when it is
/// not the first. A trailing count reads as quiet figures beside the title.
fn hub_section(theme: &Theme, key: &str, title: &str, count: Option<usize>, first: bool) -> El {
    hub_frame(theme, key, first).child(section_title(theme, title, count))
}

/// A hub section without its heading line, for a section that adds controls beside its title.
fn hub_frame(theme: &Theme, key: &str, first: bool) -> El {
    let section = col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .pt(20.0)
        .pb(4.0)
        .gap(12.0);
    if first {
        section
    } else {
        section.border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
    }
}

fn decks_section(theme: &Theme, decks: &[DeckSummary]) -> El {
    let section = hub_section(
        theme,
        "study:decks",
        strings::decks_title(),
        Some(decks.len()),
        true,
    )
    .pb(20.0);
    let mut list = col().w_full().gap(8.0);
    for deck in decks {
        let name = if deck.name == ROOT_DECK {
            strings::root_deck()
        } else {
            &deck.name
        };
        let review = Scope::Subject(deck.subject.clone());
        let quick = review.clone();
        let mastery = deck.mature as f32 / deck.total.max(1) as f32;
        let line = row()
            .key(format!("study:deck:{}", deck.name))
            .w_full()
            .pl(14.0)
            .pr(10.0)
            .py(10.0)
            .gap(10.0)
            .items_center()
            .radius(CARD_RADIUS - 2.0)
            .fill(surface(theme))
            .border(1.0, theme.border);
        let mut parts = vec![(strings::cards(deck.total), false)];
        if deck.due > 0 {
            parts.push((strings::due_count(deck.due), true));
        }
        if deck.new_cards > 0 {
            parts.push((strings::new_count(deck.new_cards), false));
        }
        let counts = dotted(theme, parts);
        let line = line
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(5.0)
                    .child(
                        text(name.to_owned())
                            .font(theme.ui(600.0))
                            .color(theme.text_normal)
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .items_center()
                            .child(counts)
                            .child(spacer())
                            .child(if deck.mature > 0 {
                                meter(theme, mastery, rating_tone(theme, Rating::Good), 4.0)
                                    .w(DECK_METER)
                                    .label(strings::mature_share(f64::from(mastery)))
                            } else {
                                // An empty track reads as a stray line: the slot keeps its width.
                                el().w(DECK_METER)
                            }),
                    ),
            )
            .child(secondary(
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
            ));
        list = list.child(line);
    }
    section.child(list)
}

/// A line of small figures joined by quiet middle dots. A part marked `true` takes the normal
/// ink, so the one number that asks for action leads.
fn dotted(theme: &Theme, parts: Vec<(String, bool)>) -> El {
    let mut line = row().gap(6.0).items_center();
    for (index, (part, strong)) in parts.into_iter().enumerate() {
        if index > 0 {
            line = line.child(separator(theme));
        }
        line = line.child(
            text(part)
                .font(small(theme, if strong { 600.0 } else { 400.0 }).features("'tnum' 1"))
                .color(if strong {
                    rating_tone(theme, Rating::Hard)
                } else {
                    theme.text_muted
                })
                .nowrap(),
        );
    }
    line
}

/// The quiet middle dot between two figures or labels.
fn separator(theme: &Theme) -> El {
    text("\u{00b7}")
        .font(small(theme, 600.0))
        .color(theme.text_faint)
        .a11y_hidden()
        .nowrap()
}

fn subject_section(theme: &Theme, planner: &Planner) -> El {
    // The decks lead the column when there are any; otherwise this section does.
    let first = !matches!(&planner.overview, Some(Ok(overview)) if !overview.decks.is_empty());
    hub_section(
        theme,
        "study:filter-card",
        i18n::t(Msg::StudyFilterTitle),
        None,
        first,
    )
    .pb(20.0)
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
            .child(secondary(
                theme,
                "study:filter-review",
                i18n::t(Msg::StudyReview),
                theme::CONTROL_HEIGHT,
                |state| state.study_filter(Mode::Review),
            ))
            .child(secondary(
                theme,
                "study:filter-quick",
                strings::quick(),
                theme::CONTROL_HEIGHT,
                |state| state.study_filter(Mode::Quick),
            )),
    )
}

fn exams_section(theme: &Theme, state: &State, planner: &Planner) -> El {
    let trailing = match &planner.overview {
        Some(Ok(overview)) => Some(overview.exams.len()),
        _ => None,
    };
    let calendar = state.study.calendar_open;
    let mut section = hub_frame(theme, "study:exams-card", false).child(
        section_title(theme, i18n::t(Msg::StudyExams), trailing)
            .child(spacer())
            .child(exams_view_toggle(theme, calendar)),
    );
    let final_week = state
        .settings
        .config
        .study
        .desired_retention
        .max(state.settings.config.study.exam_retention);
    match &planner.overview {
        None => section = section.child(hint(theme, i18n::t(Msg::StudyLoading))),
        Some(Err(error)) => section = section.child(warning_banner(theme, None, error)),
        Some(Ok(_)) if calendar => {
            if let Some(month) = state.study.calendar_month_model() {
                section = section.child(exam_calendar(theme, planner, &month));
            }
        }
        Some(Ok(overview)) => {
            if overview.exams.is_empty() {
                section = section.child(hint(theme, i18n::t(Msg::StudyNoExams)));
            }
            for (index, exam) in overview.exams.iter().enumerate() {
                let editing = planner.editing_id.as_deref() == Some(exam.exam.id.as_str());
                section = section.child(exam_row(
                    theme,
                    exam,
                    final_week,
                    editing,
                    index == 0,
                    state.settings.config.ai.enabled,
                ));
            }
        }
    }
    section.child(exam_form(theme, planner)).pb(PAD)
}

/// List or Calendar beside the exams title: two quiet words, the shown one in full ink.
fn exams_view_toggle(theme: &Theme, calendar: bool) -> El {
    let choice = |key: &'static str, label: &str, active: bool| {
        el().key(key)
            .role("radio")
            .label(label.to_owned())
            .checked(active)
            .focusable(true)
            .press_on_return()
            .h(24.0)
            .px(6.0)
            .center()
            .radius(theme::CONTROL_RADIUS)
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .focus_border(theme.text_faint)
            .on_press(move |state: &mut State| {
                if !active {
                    state.study.toggle_calendar();
                }
            })
            .child(
                text(label.to_owned())
                    .font(small(theme, if active { 600.0 } else { 400.0 }))
                    .color(if active {
                        theme.text_normal
                    } else {
                        theme.text_muted
                    })
                    .nowrap(),
            )
    };
    row()
        .key("study:exams-view")
        .role("radiogroup")
        .label(i18n::t(Msg::StudyExams))
        .gap(2.0)
        .items_center()
        .child(choice(
            "study:exams-list-toggle",
            i18n::t(Msg::StudyList),
            !calendar,
        ))
        .child(separator(theme))
        .child(choice(
            "study:exams-calendar-toggle",
            i18n::t(Msg::StudyCalendar),
            calendar,
        ))
}

/// The month heading in the interface language.
fn month_title(year: i32, month: u8) -> String {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const ES: [&str; 12] = [
        "Enero",
        "Febrero",
        "Marzo",
        "Abril",
        "Mayo",
        "Junio",
        "Julio",
        "Agosto",
        "Septiembre",
        "Octubre",
        "Noviembre",
        "Diciembre",
    ];
    let index = usize::from(month.clamp(1, 12)) - 1;
    match i18n::active() {
        i18n::Lang::Es => format!("{} {year}", ES[index]),
        i18n::Lang::En => format!("{} {year}", EN[index]),
    }
}

/// The weekday heading of the calendar, Monday first.
fn weekday_short(index: usize) -> &'static str {
    const EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const ES: [&str; 7] = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"];
    match i18n::active() {
        i18n::Lang::Es => ES[index % 7],
        i18n::Lang::En => EN[index % 7],
    }
}

/// The exam calendar: the month with quiet arrows, the weekday row, then a hairline grid of
/// days with their due cards and exams.
fn exam_calendar(theme: &Theme, planner: &Planner, month: &core_review::CalendarMonth) -> El {
    let arrow = |key: &'static str, label: Msg, glyph: &'static rune::Icon, delta: i32| {
        el().key(key)
            .role("button")
            .label(i18n::t(label))
            .focusable(true)
            .press_on_return()
            .size(28.0, 28.0)
            .center()
            .radius(theme::CONTROL_RADIUS)
            .border(1.0, theme.border)
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .focus_border(theme.text_faint)
            .on_press(move |state: &mut State| state.study.shift_calendar_month(delta))
            .child(icon(glyph, 13.0).color(theme.text_muted))
    };
    let heading = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            text(month_title(month.year, month.month))
                .key("study:calendar-month")
                .font(title_font(theme))
                .color(theme.text_normal)
                .nowrap(),
        )
        .child(spacer())
        .child(arrow(
            "study:calendar-prev",
            Msg::PrevMonth,
            &icons::ARROW_LEFT,
            -1,
        ))
        .child(arrow(
            "study:calendar-next",
            Msg::NextMonth,
            &icons::ARROW_RIGHT,
            1,
        ));
    let mut weekdays = row().w_full().a11y_hidden();
    for index in 0..7 {
        weekdays = weekdays.child(
            text(weekday_short(index))
                .font(eyebrow(theme))
                .color(if index >= 5 {
                    theme.text_faint
                } else {
                    theme.text_muted
                })
                .grow(1.0)
                .min_w(0.0)
                .px(8.0)
                .nowrap(),
        );
    }
    let exams: &[ExamRow] = match &planner.overview {
        Some(Ok(overview)) => &overview.exams,
        _ => &[],
    };
    // The month as one framed sheet: rounded, with hairlines between its days.
    let mut grid = col()
        .key("study:calendar")
        .role("grid")
        .label(month_title(month.year, month.month))
        .w_full()
        .radius(CARD_RADIUS - 2.0)
        .clip_rounded(CARD_RADIUS - 2.0)
        .fill(surface(theme))
        .border(1.0, theme.border);
    for (week_index, week) in month.days.chunks(7).enumerate() {
        let mut line = row().w_full().items_stretch();
        if week_index > 0 {
            line = line.border_sides([1.0, 0.0, 0.0, 0.0], theme.border.alpha(0.7));
        }
        for (index, day) in week.iter().enumerate() {
            line = line.child(calendar_day(theme, day, exams, index));
        }
        grid = grid.child(line);
    }
    col()
        .w_full()
        .gap(10.0)
        .pb(6.0)
        .child(heading)
        .child(weekdays)
        .child(grid)
}

/// One day: its number, the cards due and the exams dated on it. Days of the neighbouring months
/// recede, the weekend sits on a faint wash, today's number sits on an accent disc, and an exam
/// is a pill that starts its review.
fn calendar_day(
    theme: &Theme,
    day: &core_review::CalendarDay,
    exams: &[ExamRow],
    weekday: usize,
) -> El {
    let ink = if day.in_month {
        theme.text_normal
    } else {
        theme.text_faint.alpha(0.7)
    };
    let number_text = text(day.date.day().to_string())
        .font(small(theme, if day.is_today { 700.0 } else { 500.0 }).features("'tnum' 1"))
        .color(if day.is_today { theme.on_accent } else { ink })
        .nowrap();
    let number = el()
        .size(22.0, 22.0)
        .ml(-3.0)
        .radius(11.0)
        .center()
        .child(number_text);
    let number = if day.is_today {
        number.fill(theme.accent)
    } else {
        number
    };
    let mut head = row().w_full().gap(4.0).items_center().child(number);
    if day.due_cards > 0 {
        head = head.child(spacer()).child(
            el().h(16.0)
                .px(5.0)
                .radius(8.0)
                .center()
                .fill(theme.tint)
                .label(strings::due_count(day.due_cards))
                .child(
                    text(day.due_cards.to_string())
                        .font(small(theme, 600.0).features("'tnum' 1"))
                        .color(if day.in_month {
                            theme.text_muted
                        } else {
                            theme.text_faint
                        })
                        .nowrap(),
                ),
        );
    }
    let mut cell = col()
        .key(format!("study:calendar-day:{}", format_date(day.date)))
        .role("gridcell")
        .label(format_date(day.date))
        .grow(1.0)
        .min_w(0.0)
        .min_h(CALENDAR_CELL_HEIGHT)
        .px(7.0)
        .py(6.0)
        .gap(4.0)
        .child(head);
    if weekday > 0 {
        cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], theme.border.alpha(0.7));
    }
    if day.is_today {
        cell = cell.fill(theme.accent.alpha(if theme.dark { 0.08 } else { 0.06 }));
    } else if !day.in_month {
        cell = cell.fill(Color::BLACK.alpha(if theme.dark { 0.10 } else { 0.025 }));
    } else if weekday >= 5 {
        cell = cell.fill(
            theme
                .text_normal
                .alpha(if theme.dark { 0.012 } else { 0.02 }),
        );
    }
    for exam in &day.exams {
        let soon = (0..=7).contains(&exam.days_until);
        let past = exam.days_until < 0;
        let tone = if past {
            theme.text_faint
        } else if soon {
            rating_tone(theme, Rating::Hard)
        } else {
            theme.accent
        };
        let scope = exams
            .iter()
            .find(|row| row.exam.id == exam.id)
            .map(|row| Scope::Exam(row.exam.clone()));
        let mut label = el()
            .key(format!("study:calendar-exam:{}", exam.id))
            .role("button")
            .label(exam.name.clone())
            .focusable(true)
            .press_on_return()
            .w_full()
            .min_w(0.0)
            .h(20.0)
            .mx(-3.0)
            .px(5.0)
            .center_y()
            .radius(4.0)
            .fill(tone.alpha(if past { 0.08 } else { 0.14 }))
            .border_sides([0.0, 0.0, 0.0, 2.0], tone)
            .hover_fill(tone.alpha(0.24))
            .press_fill(tone.alpha(0.30))
            .focus_border(theme.text_faint)
            .help(exam.name.clone())
            .child(
                text(exam.name.clone())
                    .font(small(theme, 600.0))
                    .color(if past { theme.text_faint } else { tone })
                    .w_full()
                    .nowrap()
                    .truncate(),
            );
        if let Some(scope) = scope {
            label = label.on_press(move |state: &mut State| state.start_study(scope.clone()));
        }
        cell = cell.child(label);
    }
    cell
}

/// The add or edit form under the exam list.
fn exam_form(theme: &Theme, planner: &Planner) -> El {
    let editing = planner.editing_id.as_deref().map(|id| {
        match &planner.overview {
            Some(Ok(overview)) => overview
                .exams
                .iter()
                .find(|row| row.exam.id == id)
                .map(|row| row.exam.name.clone()),
            _ => None,
        }
        .unwrap_or_else(|| planner.name.text.clone())
    });
    let head = text(match &editing {
        Some(name) => strings::editing_exam(name),
        None => strings::new_exam_title().to_owned(),
    })
    .key(if editing.is_some() {
        "study:exam-editing"
    } else {
        "study:exam-new"
    })
    .font(theme.ui(600.0))
    .color(if editing.is_some() {
        theme.accent
    } else {
        theme.text_normal
    })
    .w_full()
    .truncate();
    let save_label = if editing.is_some() {
        strings::save_exam()
    } else {
        i18n::t(Msg::StudyAddExam)
    };
    let mut actions = row().w_full().gap(8.0).items_center().child(spacer());
    if editing.is_some() {
        actions = actions.child(secondary(
            theme,
            "study:exam-cancel",
            i18n::t(Msg::Cancel),
            theme::CONTROL_HEIGHT,
            State::cancel_edit_exam,
        ));
    }
    actions = actions.child(primary(
        theme,
        "study:exam-add",
        save_label,
        theme::CONTROL_HEIGHT,
        State::add_exam,
    ));
    let mut form = col()
        .key("study:exam-form")
        .w_full()
        .mt(6.0)
        .pt(16.0)
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border.alpha(0.6))
        .child(head)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_start()
                .child(
                    labelled(
                        theme,
                        i18n::t(Msg::StudyExamName),
                        field(
                            theme,
                            "study:exam-name",
                            i18n::t(Msg::StudyExamName),
                            i18n::t(Msg::StudyExamName),
                            &planner.name,
                            |state| &mut state.study.planner.name,
                        ),
                    )
                    .grow(1.0)
                    .min_w(0.0),
                )
                .child(
                    labelled(
                        theme,
                        i18n::t(Msg::StudyExamDate),
                        field(
                            theme,
                            "study:exam-date",
                            i18n::t(Msg::StudyExamDate),
                            "YYYY-MM-DD",
                            &planner.date,
                            |state| &mut state.study.planner.date,
                        ),
                    )
                    .w(132.0)
                    .min_w(132.0),
                ),
        )
        .child(labelled(
            theme,
            i18n::t(Msg::StudyExamScope),
            field(
                theme,
                "study:exam-scope",
                i18n::t(Msg::StudyExamScope),
                i18n::t(Msg::StudyScopeExample),
                &planner.subject,
                |state| &mut state.study.planner.subject,
            )
            .on_submit(|state: &mut State, _: &mut Tx| state.add_exam()),
        ))
        .child(labelled(
            theme,
            strings::priority_notes_field(),
            field(
                theme,
                "study:exam-priority",
                strings::priority_notes_field(),
                strings::priority_notes_field(),
                &planner.priority,
                |state| &mut state.study.planner.priority,
            )
            .on_submit(|state: &mut State, _: &mut Tx| state.add_exam()),
        ))
        .child(actions);
    if let Some(error) = &planner.error {
        form = form.child(warning_banner(theme, Some("study:planner-error"), error));
    }
    form
}

/// One exam as a flat row between hairlines: the name and its subject, the countdown, one line of
/// figures, the coverage meter and the actions.
fn exam_row(
    theme: &Theme,
    row_data: &ExamRow,
    final_week: f64,
    editing: bool,
    first: bool,
    ai: bool,
) -> El {
    let exam = &row_data.exam;
    let plan = &row_data.plan;
    let status = plan.status();
    let in_window = status != PlanStatus::Past && plan.days_left() <= EXAM_WINDOW_DAYS;
    let title = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            text(exam.name.clone())
                .font(theme.ui(600.0))
                .color(if editing {
                    theme.accent
                } else {
                    theme.text_normal
                })
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(exam.subject.to_string())
                .font(small(theme, 400.0))
                .color(theme.text_faint)
                .min_w(0.0)
                .max_w(160.0)
                .truncate(),
        )
        .child(spacer());
    let title = if in_window {
        title
            .child(
                figure_text(theme, strings::final_week(final_week), true)
                    .key(format!("study:exam-final-week:{}", exam.id)),
            )
            .child(separator(theme))
    } else {
        title
    };
    // The countdown as a pill: the accent once the exam is inside its final stretch, the warning
    // ink when the plan falls behind, and quiet otherwise.
    let (countdown_tone, countdown_strong) = match status {
        PlanStatus::Past => (theme.text_faint, false),
        _ if !plan.is_feasible() => (theme.warning, true),
        PlanStatus::Today => (theme.accent, true),
        PlanStatus::Ahead => (theme.accent, in_window),
    };
    let title = title.child(
        chip(
            theme,
            &strings::exam_countdown(plan),
            countdown_tone,
            countdown_strong,
        )
        .key(format!("study:exam-when:{}", exam.id)),
    );
    // Only the figures that say something: a zero pace or workload is left out.
    let mut parts = vec![(format_date(exam.date), None)];
    if plan.new_cards_per_day() > 0 {
        parts.push((strings::new_per_day(plan.new_cards_per_day()), None));
    }
    if row_data.due_today > 0 {
        parts.push((strings::due_today(row_data.due_today), None));
    }
    if !exam.priority_notes.is_empty() {
        parts.push((
            strings::priority_notes_badge(exam.priority_notes.len()),
            Some(format!("study:exam-priority:{}", exam.id)),
        ));
    }
    let mut figures = row().w_full().gap(6.0).items_center().flex_wrap();
    for (index, (part, key)) in parts.into_iter().enumerate() {
        if index > 0 {
            figures = figures.child(separator(theme));
        }
        let mut part = figure_text(theme, part, false);
        if let Some(key) = key {
            part = part.key(key);
        }
        figures = figures.child(part);
    }
    let coverage = plan.reviewed() as f32 / plan.scope.max(1) as f32;
    let coverage_row = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            meter(
                theme,
                coverage,
                if plan.is_feasible() || status == PlanStatus::Past {
                    theme.accent
                } else {
                    theme.warning
                },
                4.0,
            )
            .grow(1.0),
        )
        .child(
            text(strings::score(plan.reviewed(), plan.scope))
                .label(strings::coverage(plan.reviewed(), plan.scope))
                .font(small(theme, 500.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .nowrap(),
        );
    let mut info = col()
        .w_full()
        .gap(8.0)
        .child(title)
        .child(figures)
        .child(coverage_row.mt(2.0));
    if !plan.is_feasible() {
        let warning = match status {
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
    let behind = !plan.is_feasible() && status != PlanStatus::Past;
    let mut actions = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(secondary(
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
        ));
    if ai {
        let oral_id = exam.id.clone();
        actions = actions.child(ai_pill(
            theme,
            format!("study:exam:mock-oral:{}", exam.id),
            match i18n::active() {
                i18n::Lang::Es => "Simulacro oral",
                i18n::Lang::En => "Mock oral",
            },
            Label::MockOralExam.text(),
            move |state, tx| state.ai_start_mock_oral(Some(oral_id.clone()), tx),
        ));
        if behind {
            let triage_id = exam.id.clone();
            actions = actions.child(ai_pill(
                theme,
                format!("study:exam:triage:{}", exam.id),
                match i18n::active() {
                    i18n::Lang::Es => "Priorizar con IA",
                    i18n::Lang::En => "Prioritize with AI",
                },
                Label::TriageExam.text(),
                move |state, tx| state.ai_triage_exam(&triage_id, tx),
            ));
        }
    }
    let actions = actions
        .child(spacer())
        .child(
            widgets::button_at(
                theme,
                &format!("study:exam-edit:{}", exam.id),
                strings::edit_exam(),
                Tier::Ghost,
                28.0,
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.begin_edit_exam(&edit_id);
                tx.scroll_into_view_in("study:body", "study:exam-name");
                tx.focus("study:exam-name", true);
            }),
        )
        .child(
            widgets::button_at(
                theme,
                &format!("study:exam-remove:{}", exam.id),
                i18n::t(Msg::Delete),
                Tier::Ghost,
                28.0,
            )
            .on_press(move |state: &mut State| state.remove_exam(&id)),
        );
    let line = col()
        .key(format!("study:exam:{}", exam.id))
        .w_full()
        .px(14.0)
        .pt(12.0)
        .pb(10.0)
        .gap(12.0)
        .radius(CARD_RADIUS - 2.0)
        .fill(surface(theme))
        .border(
            1.0,
            if editing {
                theme.accent.alpha(0.55)
            } else {
                theme.border
            },
        )
        .child(info)
        .child(
            actions
                .pt(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], theme.border.alpha(0.7)),
        );
    if first { line } else { line.mt(8.0) }
}

/// A small figure in running text: muted, or in the accent when it marks something live.
fn figure_text(theme: &Theme, value: String, live: bool) -> El {
    text(value)
        .font(small(theme, if live { 600.0 } else { 400.0 }).features("'tnum' 1"))
        .color(if live { theme.accent } else { theme.text_muted })
        .nowrap()
}

// Progress and analytics.

fn progress_section(theme: &Theme, overview: Option<&Result<Overview, String>>) -> El {
    let mut section = col()
        .key("study:stats")
        .min_w(0.0)
        .pt(20.0)
        .gap(22.0)
        .child(section_title(theme, i18n::t(Msg::StudyProgress), None));
    let overview = match overview {
        None => return section.child(hint(theme, i18n::t(Msg::StudyLoading))),
        Some(Err(error)) => return section.child(warning_banner(theme, None, error)),
        Some(Ok(overview)) => overview,
    };
    let progress = &overview.progress;
    let states = progress.new + progress.learning + progress.mature;
    let mature = progress.mature as f64 / states.max(1) as f64;
    section = section
        .child(
            col()
                .w_full()
                .gap(14.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(stat(
                            theme,
                            "study:stat:streak",
                            strings::kpi_streak(),
                            progress.streak.to_string(),
                        ))
                        .child(stat(
                            theme,
                            "study:stat:today",
                            strings::kpi_today(),
                            progress.reviews_today.to_string(),
                        ))
                        .child(stat(
                            theme,
                            "study:stat:retention",
                            strings::kpi_retention(),
                            strings::observed_retention(progress.retention),
                        ))
                        .child(stat(
                            theme,
                            "study:stat:states",
                            strings::kpi_maturity(),
                            strings::retention(Some(mature)),
                        )),
                )
                .child(maturity_bar(
                    theme,
                    progress.new,
                    progress.learning,
                    progress.mature,
                )),
        )
        .child(activity_section(theme, &overview.activity))
        .child(forecast_section(theme, &overview.forecast, &overview.exams))
        .child(retention_section(theme, &overview.retention));
    if !progress.failed.is_empty() {
        section = section.child(failed_section(theme, &progress.failed));
    }
    section
}

/// New, learning and mature as one proportional bar with a legend under it.
fn maturity_bar(theme: &Theme, new: usize, learning: usize, mature: usize) -> El {
    let parts = [
        (new, CardMaturity::New, theme.text_faint.alpha(0.55)),
        (
            learning,
            CardMaturity::Learning,
            rating_tone(theme, Rating::Hard),
        ),
        (
            mature,
            CardMaturity::Mature,
            rating_tone(theme, Rating::Good),
        ),
    ];
    let mut bar = row()
        .w_full()
        .h(4.0)
        .gap(2.0)
        .radius(2.0)
        .clip_rounded(2.0)
        .fill(track(theme))
        .label(strings::card_states(new, learning, mature));
    let mut legend = row().w_full().gap(14.0).items_center().flex_wrap();
    for (count, state, tone) in parts {
        if count > 0 {
            bar = bar.child(el().grow(count as f32).h(4.0).fill(tone));
        }
        legend = legend.child(
            row()
                .gap(6.0)
                .items_center()
                .child(el().w(8.0).h(2.0).radius(1.0).fill(tone))
                .child(
                    text(strings::maturity_count(count, state))
                        .font(small(theme, 400.0).features("'tnum' 1"))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        );
    }
    col().w_full().gap(8.0).child(bar).child(legend)
}

/// One headline figure over its short label, on a small raised tile.
fn stat(theme: &Theme, key: &str, label: &str, value: String) -> El {
    col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .pt(10.0)
        .pb(9.0)
        .gap(2.0)
        .radius(CARD_RADIUS - 2.0)
        .fill(surface(theme))
        .border(1.0, theme.border)
        .child(
            text(value)
                .font(figure(theme, 7.0))
                .color(theme.text_normal)
                .nowrap(),
        )
        .child(
            text(label.to_owned())
                .font(small(theme, 400.0))
                .color(theme.text_muted)
                .w_full()
                .truncate(),
        )
}

/// The twelve-week activity grid: one rounded cell per day, shaded by how many reviews it holds.
fn activity_section(theme: &Theme, days: &[ActivityDay]) -> El {
    let total: usize = days.iter().map(|day| day.reviews).sum();
    col()
        .key("study:activity")
        .w_full()
        .gap(10.0)
        .child(sub_title(
            theme,
            strings::heatmap_title(),
            Some(
                text(strings::heatmap_summary(total))
                    .font(small(theme, 400.0).features("'tnum' 1"))
                    .color(theme.text_muted)
                    .nowrap(),
            ),
        ))
        .child(activity_grid(theme, days))
        .child(row().w_full().child(spacer()).child(heatmap_legend(theme)))
}

fn activity_grid(theme: &Theme, days: &[ActivityDay]) -> El {
    let total: usize = days.iter().map(|day| day.reviews).sum();
    // Rows are fixed to Monday through Sunday, as a calendar's are: the first column starts
    // with blank slots up to the first day's weekday, so the margin labels always name their row.
    let lead = days.first().map_or(0, |day| {
        day.date.weekday().number_days_from_monday() as usize
    });
    let weeks = (lead + days.len()).div_ceil(7);
    let mut labels = col().gap(HEATMAP_GAP).a11y_hidden();
    let mut grid = col()
        .key("study:heatmap")
        .role("img")
        .label(strings::heatmap_summary(total))
        .grow(1.0)
        .min_w(0.0)
        .gap(HEATMAP_GAP);
    for weekday in 0..7 {
        labels = labels.child(
            el().h(HEATMAP_CELL).center_y().child(
                // Monday, Wednesday and Friday, as a calendar's margin reads.
                text(if matches!(weekday, 0 | 2 | 4) {
                    weekday_short(weekday)
                } else {
                    ""
                })
                .font(small(theme, 500.0))
                .color(theme.text_faint)
                .nowrap(),
            ),
        );
        let mut line = row().w_full().gap(HEATMAP_GAP);
        for week in 0..weeks {
            let slot = (week * 7 + weekday).checked_sub(lead);
            line = line.child(match slot.and_then(|index| days.get(index)) {
                Some(day) => heatmap_cell(theme, *day),
                None => el().grow(1.0).h(HEATMAP_CELL),
            });
        }
        grid = grid.child(line);
    }
    row()
        .w_full()
        .gap(8.0)
        .items_start()
        .child(labels)
        .child(grid)
}

fn heatmap_cell(theme: &Theme, day: ActivityDay) -> El {
    let date = format_date(day.date);
    let tone = heatmap_tone(theme, day.reviews);
    let label = strings::heatmap_day(&date, day.reviews);
    el().key(format!("study:heatmap-day:{date}"))
        .label(label.clone())
        .help(label)
        .grow(1.0)
        .h(HEATMAP_CELL)
        .radius(3.0)
        .fill(tone)
}

/// The four heatmap tiers: no review sits in the recessed track, and the three shaded tiers step
/// the accent up so a busy week reads before any number does.
fn heatmap_tone(theme: &Theme, reviews: usize) -> Color {
    // A quiet day is a faint wash, not the meters' darker track: twelve empty weeks should read
    // as calm paper, not a wall of tiles.
    match reviews {
        0 => theme
            .bg_secondary
            .mix(theme.text_normal, if theme.dark { 0.028 } else { 0.06 }),
        1..=3 => theme.accent.alpha(if theme.dark { 0.36 } else { 0.30 }),
        4..=9 => theme.accent.alpha(if theme.dark { 0.64 } else { 0.56 }),
        _ => theme.accent.alpha(if theme.dark { 0.95 } else { 0.85 }),
    }
}

/// The recessed track of the charts and meters: a step below the surface in any palette.
/// Derived from the card's own fill and the text color, because a theme's track token can sit
/// too close to its surface to read as a grid.
fn track(theme: &Theme) -> Color {
    theme
        .bg_secondary
        .mix(theme.text_normal, if theme.dark { 0.07 } else { 0.10 })
}

fn heatmap_legend(theme: &Theme) -> El {
    let mut legend = row().gap(4.0).items_center().child(
        text(strings::legend_less())
            .font(small(theme, 400.0))
            .color(theme.text_faint)
            .mr(2.0)
            .nowrap(),
    );
    for reviews in [0, 1, 4, 10] {
        legend = legend.child(
            el().size(11.0, 11.0)
                .radius(3.0)
                .fill(heatmap_tone(theme, reviews)),
        );
    }
    legend.child(
        text(strings::legend_more())
            .font(small(theme, 400.0))
            .color(theme.text_faint)
            .ml(2.0)
            .nowrap(),
    )
}

/// Observed retention of each folder and exam over the last 30 days, one row each, with a dash
/// before a subject has a review in the window.
fn retention_section(theme: &Theme, rows: &[SubjectRetention]) -> El {
    let mut section = col()
        .key("study:retention")
        .w_full()
        .gap(4.0)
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
                .font(small(theme, 400.0))
                .color(theme.text_faint)
                .w_full()
                .mt(4.0),
        );
    }
    section
}

fn retention_header(theme: &Theme) -> El {
    let column = |label: &str, width: f32| {
        text(label.to_owned())
            .font(small(theme, 500.0))
            .color(theme.text_faint)
            .w(width)
            .align(Align::End)
            .nowrap()
    };
    row()
        .w_full()
        .pt(6.0)
        .pb(6.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(strings::subject_column())
                .font(small(theme, 500.0))
                .color(theme.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .nowrap(),
        )
        .child(column(strings::reviews_column(), REVIEWS_WIDTH))
        .child(column(
            strings::retention_column(),
            RETENTION_BAR + RETENTION_VALUE + 10.0,
        ))
}

fn retention_row(theme: &Theme, subject: &SubjectRetention) -> El {
    let (bar, tone) = match subject.retention {
        Some(share) => (
            meter(theme, share as f32, score_tone(theme, share), 4.0),
            score_tone(theme, share),
        ),
        None => (meter(theme, 0.0, theme.text_faint, 4.0), theme.text_faint),
    };
    row()
        .key(format!("study:retention-row:{}", subject.subject))
        .w_full()
        .h(32.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.55))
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
                .font(small(theme, 500.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .w(REVIEWS_WIDTH)
                .align(Align::End)
                .nowrap(),
        )
        .child(bar.w(RETENTION_BAR))
        .child(
            text(strings::observed_retention(subject.retention))
                .font(small(theme, 600.0).features("'tnum' 1"))
                .color(if subject.retention.is_some() {
                    tone
                } else {
                    theme.text_faint
                })
                .w(RETENTION_VALUE)
                .align(Align::End)
                .nowrap(),
        )
}

/// The next 30 days of due cards as one bar each: the first day stacks whatever is already
/// overdue above the cards due today, and the rest grow from the baseline. An exam inside the
/// window marks its day under the axis.
fn forecast_section(theme: &Theme, days: &[ForecastDay], exams: &[ExamRow]) -> El {
    let overdue = days.first().map_or(0, |day| day.overdue);
    let due: usize = days.iter().map(|day| day.due).sum();
    let daily: Vec<usize> = days
        .iter()
        .enumerate()
        .map(|(index, day)| day.due + if index == 0 { day.overdue } else { 0 })
        .collect();
    let peak = daily.iter().copied().max().unwrap_or(0);
    let mut figures = row().gap(6.0).items_center().child(
        text(strings::forecast_total(due))
            .font(small(theme, 400.0).features("'tnum' 1"))
            .color(theme.text_muted)
            .nowrap(),
    );
    if overdue > 0 {
        figures = figures.child(separator(theme)).child(
            text(strings::forecast_overdue(overdue))
                .key("study:forecast-overdue")
                .font(small(theme, 600.0).features("'tnum' 1"))
                .color(theme.warning)
                .nowrap(),
        );
    }
    let section = col()
        .key("study:forecast")
        .w_full()
        .gap(10.0)
        .child(sub_title(
            theme,
            strings::forecast_title(),
            (due + overdue > 0).then_some(figures),
        ));
    if due + overdue == 0 {
        return section.child(hint(theme, strings::forecast_empty()));
    }
    let peak_label = daily
        .iter()
        .position(|count| *count == peak)
        .map(|index| strings::forecast_peak(peak, &format_date(days[index].date)));
    // Exams whose day falls inside the window, by the bar they sit under.
    let start = days.first().map(|day| day.date);
    let marks: Vec<(usize, &ExamRow)> = exams
        .iter()
        .filter_map(|row| {
            let offset = (row.exam.date - start?).whole_days();
            (0..days.len() as i64)
                .contains(&offset)
                .then_some((offset as usize, row))
        })
        .collect();
    let mut section = section
        .child(forecast_bars(theme, days, peak, &marks))
        .child(forecast_axis(theme, days, peak_label));
    if !marks.is_empty() {
        let mut legend = row().w_full().gap(12.0).items_center().flex_wrap();
        for (_, mark) in &marks {
            legend = legend.child(
                row()
                    .key(format!("study:forecast-exam:{}", mark.exam.id))
                    .gap(6.0)
                    .items_center()
                    .child(el().size(6.0, 6.0).radius(3.0).fill(theme.accent))
                    .child(
                        text(strings::exam_marker(
                            &mark.exam.name,
                            &format_date(mark.exam.date),
                        ))
                        .font(small(theme, 400.0).features("'tnum' 1"))
                        .color(theme.text_muted)
                        .nowrap(),
                    ),
            );
        }
        section = section.child(legend);
    }
    section
}

fn forecast_bars(
    theme: &Theme,
    days: &[ForecastDay],
    peak: usize,
    marks: &[(usize, &ExamRow)],
) -> El {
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
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.text_faint.alpha(0.45));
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
    let mut lane = row().w_full().h(8.0).gap(FORECAST_BAR_GAP).items_center();
    for index in 0..days.len() {
        let mut slot = el().grow(1.0).min_w(0.0).h(8.0).center();
        if marks.iter().any(|(mark, _)| *mark == index) {
            slot = slot.child(el().size(6.0, 6.0).radius(3.0).fill(theme.accent));
        }
        lane = lane.child(slot);
    }
    col().w_full().gap(3.0).child(bars).child(lane)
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
        .fill(if fraction > 0.0 { tone } else { track(theme) })
}

/// The axis under the forecast: today, the busiest day, and the window's last day.
fn forecast_axis(theme: &Theme, days: &[ForecastDay], peak: Option<String>) -> El {
    let label = |value: String| {
        text(value)
            .font(small(theme, 400.0).features("'tnum' 1"))
            .color(theme.text_faint)
            .nowrap()
    };
    let mut axis = row()
        .key("study:forecast-range")
        .w_full()
        .items_center()
        .child(label(strings::today_label().to_owned()))
        .child(spacer());
    if let Some(peak) = peak {
        axis = axis
            .child(
                text(peak)
                    .font(small(theme, 500.0).features("'tnum' 1"))
                    .color(theme.text_muted)
                    .nowrap(),
            )
            .child(spacer());
    }
    if let Some(last) = days.last() {
        axis = axis.child(label(format_date(last.date)));
    }
    axis
}

/// The notes whose cards were rated Again most often, each with a quick review and a way back
/// to the note.
fn failed_section(theme: &Theme, failed: &[(String, usize)]) -> El {
    // The rows name the note, so a note with several failed cards is one row with the failures
    // added up.
    let mut by_note: BTreeMap<&str, usize> = BTreeMap::new();
    for (card_id, count) in failed {
        let note = card_id.split("#^").next().unwrap_or(card_id);
        *by_note.entry(note).or_default() += count;
    }
    let mut notes: Vec<(&str, usize)> = by_note.into_iter().collect();
    notes.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    let mut list = col().key("study:failed").w_full().gap(4.0).child(sub_title(
        theme,
        i18n::t(Msg::StudyMostFailed),
        None,
    ));
    let again = rating_tone(theme, Rating::Again);
    for (index, (note, count)) in notes.into_iter().take(FAILED_SHOWN).enumerate() {
        let review = note.to_owned();
        let open = review.clone();
        let mut line = row()
            .key(format!("study:failed:{note}"))
            .w_full()
            .h(38.0)
            .gap(8.0)
            .items_center();
        if index > 0 {
            line = line.border_sides([1.0, 0.0, 0.0, 0.0], theme.border.alpha(0.55));
        }
        list = list.child(
            line.child(
                text(note.to_owned())
                    .font(theme.ui(400.0))
                    .color(theme.text_normal)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            )
            .child(
                text(count.to_string())
                    .label(strings::failures(count))
                    .font(theme.ui(600.0).features("'tnum' 1"))
                    .color(again)
                    .w(28.0)
                    .align(Align::End)
                    .nowrap(),
            )
            .child(secondary(
                theme,
                format!("study:failed-review:{note}"),
                strings::quick(),
                26.0,
                move |state| {
                    state.start_session(Scope::Note(review.clone()), Mode::Quick);
                },
            ))
            .child(
                widgets::button_at(
                    theme,
                    &format!("study:failed-open:{note}"),
                    strings::open_short(),
                    Tier::Ghost,
                    26.0,
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.close_study();
                    state.open_search_match(&open, None, tx);
                }),
            ),
        );
    }
    list
}

// Pieces the screens share.

/// A small label above a chart or a table, with an optional trailing summary.
fn sub_title(theme: &Theme, title: &str, trailing: Option<El>) -> El {
    let mut line = row().w_full().gap(8.0).items_center().child(
        text(title.to_owned())
            .font(theme.ui(600.0))
            .color(theme.text_normal)
            .nowrap(),
    );
    if let Some(trailing) = trailing {
        line = line.child(spacer()).child(trailing);
    }
    line
}

fn section_title(theme: &Theme, title: &str, count: Option<usize>) -> El {
    let mut row = row().w_full().h(24.0).gap(8.0).items_center().child(
        text(title.to_owned())
            .font(title_font(theme))
            .color(heading_ink(theme))
            .nowrap(),
    );
    if let Some(count) = count {
        // The count as a quiet badge beside the heading, as Obsidian counts a pane's items.
        row = row.child(
            el().h(18.0)
                .min_w(18.0)
                .px(6.0)
                .radius(9.0)
                .center()
                .fill(theme.tint)
                .child(
                    text(count.to_string())
                        .font(small(theme, 600.0).features("'tnum' 1"))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        );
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
        .px(12.0)
        .py(9.0)
        .gap(9.0)
        .items_start()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.warning.alpha(if theme.dark { 0.11 } else { 0.08 }))
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.warning)
        .child(
            icon(&icons::CALLOUT_WARNING, 13.0)
                .color(theme.warning)
                .mt(2.0),
        )
        .child(
            text(message.to_owned())
                .font(theme.ui(500.0))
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

/// The scope of a session in words, except a single note: the card's source already names it.
fn scope_label(scope: &Scope) -> Option<String> {
    matches!(scope, Scope::Subject(_) | Scope::Exam(_) | Scope::Vault)
        .then(|| strings::scope_label(scope))
}

/// A raised keycap: the shell's hotkey chip with a second edge under it.
fn keycap(theme: &Theme, glyph: &str) -> El {
    el().h(18.0)
        .min_w(18.0)
        .px(5.0)
        .radius(4.0)
        .fill(theme.bg_elevated)
        .border_sides([1.0, 1.0, 2.0, 1.0], theme.border)
        .center()
        .child(
            text(glyph.to_owned())
                .font(small(theme, 600.0))
                .color(theme.text_muted)
                .nowrap(),
        )
}

/// The same chip tinted with a rating's color.
fn tone_keycap(theme: &Theme, glyph: String, tone: Color) -> El {
    el().h(18.0)
        .min_w(18.0)
        .px(5.0)
        .radius(4.0)
        .fill(tone.alpha(0.10))
        .border_sides([1.0, 1.0, 2.0, 1.0], tone.alpha(0.32))
        .center()
        .child(text(glyph).font(small(theme, 600.0)).color(tone).nowrap())
}

fn primary(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    height: f32,
    press: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    widgets::button_at(theme, &key, label, Tier::Primary, height).on_press(press)
}

fn secondary(
    theme: &Theme,
    key: impl Into<String>,
    label: &str,
    height: f32,
    press: impl Fn(&mut State) + 'static,
) -> El {
    let key = key.into();
    widgets::button_at(theme, &key, label, Tier::Secondary, height).on_press(press)
}

/// A form field under a short visible label, so what it expects stays on screen once typing
/// replaces the placeholder.
fn labelled(theme: &Theme, label: &str, field: El) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(
            text(label.to_owned())
                .font(small(theme, 500.0))
                .color(theme.text_muted)
                .truncate()
                .a11y_hidden(),
        )
        .child(field.grow(0.0).w_full())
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
        .px(10.0)
        .py(5.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .no_focus_ring()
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
            .pin(Some(16.0), None, None, Some(16.0))
            .max_w(560.0)
            .pl(14.0)
            .pr(8.0)
            .py(8.0)
            .gap(10.0)
            .items_center()
            .radius(RADIUS + 2.0)
            .fill(theme.bg_elevated)
            .border(1.0, theme.warning.alpha(0.55))
            .box_shadow(theme.menu_shadow())
            .child(icon(&icons::CALLOUT_WARNING, 14.0).color(theme.warning))
            .child(
                text(label)
                    .font(theme.ui(500.0))
                    .color(theme.text_normal)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            )
            .child(secondary(
                theme,
                "study:unsaved-discard",
                i18n::t(Msg::StudyDiscard),
                28.0,
                |state| state.discard_unsaved(),
            ))
            .child(primary(
                theme,
                "study:unsaved-retry",
                i18n::t(Msg::StudyRetry),
                28.0,
                |state| state.retry_unsaved(),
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
        for (preset, dark) in [
            (core_config::DEFAULT_THEME, true),
            ("obsidian-light", false),
            ("gruvbox-material-dark-hard", true),
        ] {
            let mut config = core_config::Settings::default();
            config.appearance.theme = preset.to_owned();
            if !dark {
                config.appearance.mode = core_config::ThemeMode::Light;
            }
            let theme = Theme::from_config(&config, dark);
            for rating in RATINGS {
                let tone = rating_tone(&theme, rating);
                // The three fills the button paints: at rest, hovered and pressed.
                for tint in RATING_TINTS {
                    let fill = theme.bg_elevated.mix(tone, tint);
                    let ratio = contrast(tone, fill);
                    assert!(
                        ratio >= 4.5,
                        "{rating:?} at {tint:.2} is {ratio:.2}:1 ({preset})"
                    );
                }
            }
        }
    }

    #[test]
    fn material_gruvbox_lends_its_heading_hues_to_the_ratings() {
        let mut config = core_config::Settings::default();
        config.appearance.theme = "gruvbox-material-dark-hard".to_owned();
        let theme = Theme::from_config(&config, true);
        assert!(hued(&theme));
        let tones = RATINGS.map(|rating| rating_tone(&theme, rating));
        for (index, tone) in tones.iter().enumerate() {
            assert!(
                tones[index + 1..].iter().all(|other| other != tone),
                "every rating keeps a hue of its own"
            );
        }
        assert_eq!(heading_ink(&theme), theme.md.title);

        let neutral = Theme::from_config(&core_config::Settings::default(), true);
        assert!(!hued(&neutral), "a neutral palette keeps the neutral set");
    }

    #[test]
    fn the_hub_and_the_card_follow_the_configured_ui_size() {
        let mut config = core_config::Settings::default();
        config.appearance.ui_font_size = 16.0;
        let large = Theme::from_config(&config, true);
        config.appearance.ui_font_size = 12.0;
        let compact = Theme::from_config(&config, true);
        assert!(small(&large, 400.0).size > small(&compact, 400.0).size);
        assert!(figure(&large, 9.0).size > figure(&compact, 9.0).size);
        assert_eq!(small(&large, 400.0).family, large.ui_family);
    }
}

#[cfg(test)]
mod calendar_tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rune::{Env, Runtime};

    use super::super::*;

    struct TempVault(PathBuf);

    impl TempVault {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "margen-study-calendar-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).expect("temp calendar vault");
            Self(dir)
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing study control {key}"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.0);
    }

    #[test]
    fn calendar_view_toggles_shifts_months_and_starts_exam_study() {
        let vault = TempVault::new();
        std::fs::write(
            vault.0.join("Networks.md"),
            "#flashcards\n\nTCP handshake :: 3-way\n",
        )
        .unwrap();

        let mut state = State::open_with(vec![vault.0.clone()], true, false);
        state.study = Study::new(true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);

        rt.update(|state, _| state.open_planner());
        rt.frame(0.0);
        let today = rt.state.study.calendar_today;
        let exam = core_review::Exam {
            id: "cal-test".to_owned(),
            name: "Networks midterm".to_owned(),
            date: today,
            subject: core_review::Subject::parse("Networks.md"),
            priority_notes: Vec::new(),
        };
        std::fs::create_dir_all(vault.0.join(".app/study")).unwrap();
        std::fs::write(
            vault.0.join(core_review::EXAMS_PATH),
            format!("{}\n", exam.to_jsonl()),
        )
        .unwrap();

        rt.update(|state, _| state.open_planner());
        rt.frame(0.0);

        click(&mut rt, "study:exams-calendar-toggle");
        assert!(rt.state.study.calendar_open);
        assert!(rt.find("study:calendar").is_some());
        assert!(rt.find("study:calendar-exam:cal-test").is_some());

        let (year0, month0) = (rt.state.study.calendar_year, rt.state.study.calendar_month);
        click(&mut rt, "study:calendar-next");
        assert_eq!(
            (rt.state.study.calendar_year, rt.state.study.calendar_month),
            core_review::shift_month(year0, month0, 1)
        );
        click(&mut rt, "study:calendar-prev");
        assert_eq!(
            (rt.state.study.calendar_year, rt.state.study.calendar_month),
            (year0, month0)
        );

        click(&mut rt, "study:calendar-exam:cal-test");
        assert!(matches!(
            &rt.state.study.overlay,
            Some(Overlay::Card(session)) if matches!(&session.scope, Scope::Exam(found) if found.id == "cal-test")
        ));

        rt.update(|state, _| state.open_planner());
        rt.frame(0.0);
        click(&mut rt, "study:exams-list-toggle");
        assert!(!rt.state.study.calendar_open);
        assert!(rt.find("study:calendar").is_none());
    }
}
