//! The session overlay: a card, its answer, four rating buttons and the end-of-session summary.

use core_review::Rating;
use rune::{Color, El, Tx, col, el, row, spacer, text};

use super::{Overlay, Pending, RATINGS, Scope, Session, Summary};
use crate::State;
use crate::theme::Theme;

const WIDTH: f32 = 640.0;
const RATING_NAMES: [&str; 4] = ["Again", "Hard", "Good", "Easy"];

pub fn view(theme: &Theme, state: &State) -> El {
    let body = match &state.study.overlay {
        Some(Overlay::Loading(scope)) => message(theme, "Loading cards", &scope_label(scope)),
        Some(Overlay::Empty {
            scope,
            later,
            skipped,
        }) => empty(theme, scope, *later, *skipped),
        Some(Overlay::Error(error)) => message(theme, "Could not start the session", error),
        Some(Overlay::Card(session)) => card(
            theme,
            session,
            state.study.current_pending(),
            state.study.save_error.as_deref(),
        ),
        Some(Overlay::Summary(summary)) => summary_view(theme, summary, state),
        None => el(),
    };
    let panel = col()
        .key("study:modal")
        .role("dialog")
        .label("Study session")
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
        Scope::Vault => "Whole vault".to_owned(),
    }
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
        .child(close_button(theme, "Close"))
}

fn empty(theme: &Theme, scope: &Scope, later: usize, skipped: usize) -> El {
    let mut detail = if later > 0 {
        format!("Nothing is due. {later} reviewed cards are scheduled for later.")
    } else {
        match scope {
            Scope::Note(_) => {
                "This note has no flashcards. Tag it #flashcards and write Question :: Answer."
                    .to_owned()
            }
            Scope::Vault => "No note in this vault is tagged #flashcards.".to_owned(),
        }
    };
    if skipped > 0 {
        detail.push_str(&format!(" {skipped} notes could not be read."));
    }
    message(theme, "No cards to review", &detail).key("study:empty")
}

fn progress(theme: &Theme, session: &Session) -> El {
    let shown = (session.index + 1).min(session.cards.len());
    let fraction = shown.saturating_sub(1) as f32 / session.cards.len().max(1) as f32;
    col()
        .w_full()
        .gap(6.0)
        .child(
            text(format!("{shown} / {}", session.cards.len()))
                .key("study:progress")
                .font(theme.ui(500.0))
                .color(theme.text_faint),
        )
        .child(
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
        return message(theme, "No card", "");
    };
    let mut body = col()
        .w_full()
        .px(24.0)
        .py(24.0)
        .gap(16.0)
        .child(progress(theme, session))
        .child(
            text(current.note.clone())
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .truncate(),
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
                Some(pending) if pending.failed.is_none() => text("Saving")
                    .key("study:saving")
                    .font(theme.ui(500.0))
                    .color(theme.text_faint),
                _ => rating_row(theme),
            });
    } else {
        body = body.child(
            el().key("study:reveal")
                .role("button")
                .label("Show answer")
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
                    text("Show answer   space")
                        .font(theme.ui(500.0))
                        .color(theme.text_normal),
                ),
        );
    }
    if session.dropped > 0 {
        body = body.child(
            text(format!(
                "{} cards left the session because their note changed.",
                session.dropped
            ))
            .font(theme.ui(400.0))
            .color(theme.warning)
            .w_full()
            .wrap(),
        );
    }
    if let Some(error) = save_error {
        body = body.child(
            text(format!("Review not saved: {error}"))
                .key("study:save-error")
                .font(theme.ui(400.0))
                .color(theme.warning)
                .w_full()
                .wrap(),
        );
    }
    if pending.is_some_and(|pending| pending.failed.is_some()) {
        body = body.child(
            el().key("study:retry")
                .role("button")
                .label("Retry")
                .focusable(true)
                .w_full()
                .h(32.0)
                .radius(6.0)
                .center()
                .fill(theme.item_hover)
                .hover_fill(theme.item_active)
                .on_press(|state: &mut State| state.retry_unsaved())
                .child(
                    text("Retry save   r")
                        .font(theme.ui(500.0))
                        .color(theme.text_normal),
                ),
        );
    }
    body.child(
        text("o open note   esc close")
            .font(theme.ui(400.0))
            .color(theme.text_faint),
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
    let accent = match rating {
        Rating::Again => rune::color::hex("#e0605a").expect("valid hex"),
        Rating::Hard => theme.warning,
        Rating::Good => rune::color::hex("#4cb36b").expect("valid hex"),
        Rating::Easy => theme.accent,
    };
    col()
        .key(format!("study:rate:{}", rating.level()))
        .role("button")
        .label(RATING_NAMES[slot])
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
        .child(text(RATING_NAMES[slot]).font(theme.ui(600.0)).color(accent))
        .child(
            text(rating.level().to_string())
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        )
}

fn summary_view(theme: &Theme, summary: &Summary, state: &State) -> El {
    let mut body = col()
        .key("study:summary")
        .w_full()
        .px(24.0)
        .py(24.0)
        .gap(10.0)
        .child(
            text(format!("Reviewed {} cards", summary.total()))
                .font(theme.ui(600.0))
                .color(theme.text_normal),
        );
    for (slot, count) in summary.rated.iter().enumerate() {
        body = body.child(
            row()
                .w_full()
                .child(
                    text(RATING_NAMES[slot])
                        .font(theme.ui(400.0))
                        .color(theme.text_muted),
                )
                .child(spacer())
                .child(
                    text(count.to_string())
                        .font(theme.ui(500.0))
                        .color(theme.text_normal),
                ),
        );
    }
    if summary.dropped > 0 {
        body = body.child(
            text(format!(
                "{} cards left the session because their note changed.",
                summary.dropped
            ))
            .font(theme.ui(400.0))
            .color(theme.warning)
            .w_full()
            .wrap(),
        );
    }
    if let Some(error) = &state.study.save_error {
        body = body.child(
            text(format!("Some reviews were not saved: {error}"))
                .font(theme.ui(400.0))
                .color(theme.warning)
                .w_full()
                .wrap(),
        );
    }
    body.child(close_button(theme, "Done"))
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

/// The bar shown while a rating is not in the log, whether or not the overlay is open. It stays
/// until the worker writes the rating or the user discards it.
pub fn unsaved_bar(theme: &Theme, state: &State) -> Option<El> {
    let (count, writing) = state.study.unsaved();
    if count == 0 {
        return None;
    }
    let label = if writing {
        format!("Saving {count} study ratings")
    } else if state.study.close_when_saved.is_some() {
        format!("{count} study ratings are not saved. The window closes when they are.")
    } else {
        format!("{count} study ratings are not saved")
    };
    let button = |key: &'static str, label: &'static str, press: fn(&mut State)| {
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
    };
    Some(
        row()
            .key("study:unsaved")
            .role("status")
            .label("Unsaved study ratings")
            .pin(Some(12.0), None, None, Some(12.0))
            .px(12.0)
            .py(8.0)
            .gap(10.0)
            .items_center()
            .radius(8.0)
            .fill(theme.bg_secondary)
            .border(1.0, theme.warning)
            .child(text(label).font(theme.ui(500.0)).color(theme.warning))
            .child(button("study:unsaved-retry", "Retry", |state| {
                state.retry_unsaved()
            }))
            .child(button("study:unsaved-discard", "Discard", |state| {
                state.discard_unsaved()
            })),
    )
}
