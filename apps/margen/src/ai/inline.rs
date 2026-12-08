//! The inline AI bar (`Mod+K`): a floating card over the editor that rewrites the selection or
//! writes at the caret.
//!
//! The bar only reads [`super::InlineAiState`] and calls the `State::ai_inline_*` methods in
//! `shell.rs`, which own the request, the diff and the undoable apply. It floats near the top of
//! the note's pane, centered, at most [`MAX_WIDTH`] wide, and its diff preview is capped so the
//! card never grows past the window.

use rune::{Align, Color, El, Key, KeyEvent, Mods, Side, Tx, col, el, icon, row, spacer, text};

use super::diff::{DiffLineKind, NoteDiff};
use super::proposals;
use super::shell::INLINE_PROMPT_KEY;
use super::strings::{self, Label};
use crate::i18n::{self, Lang};
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};
use crate::{State, pane_viewport};

/// The widest the bar grows; a narrow pane gets its width less the margins.
const MAX_WIDTH: f32 = 520.0;
const MIN_WIDTH: f32 = 280.0;
const SIDE_MARGIN: f32 = 16.0;
/// The most diff or preview lines the card draws; the rest is counted.
const MAX_PREVIEW_LINES: usize = 12;
/// The tail of a streaming answer shown while it arrives.
const STREAM_TAIL_CHARS: usize = 280;

/// One quick instruction offered while the field is empty.
struct Suggestion {
    key: &'static str,
    label: &'static str,
    instruction: &'static str,
}

fn suggestions() -> [Suggestion; 4] {
    let es = i18n::active() == Lang::Es;
    let pick = |en: &'static str, spanish: &'static str| if es { spanish } else { en };
    [
        Suggestion {
            key: "ai:inline:chip:improve",
            label: Label::Improve.text(),
            instruction: pick(
                "Improve the writing: clearer and more concise, same meaning and facts.",
                "Mejorá la redacción: más clara y concisa, con el mismo significado y los mismos datos.",
            ),
        },
        Suggestion {
            key: "ai:inline:chip:explain",
            label: Label::Explain.text(),
            instruction: pick(
                "Keep the text and add a short plain-language explanation right after it.",
                "Conservá el texto y agregá justo después una explicación breve y simple.",
            ),
        },
        Suggestion {
            key: "ai:inline:chip:organize",
            label: pick("Organize", "Ordenar"),
            instruction: pick(
                "Organize this into a clear structure with headings and lists, keeping every fact.",
                "Ordená esto en una estructura clara con títulos y listas, sin perder ningún dato.",
            ),
        },
        Suggestion {
            key: "ai:inline:chip:selftest",
            label: pick("Self-test", "Autoevaluación"),
            instruction: pick(
                "Keep the text and add after it a collapsed `> [!question]- Self-test` callout with three questions and their answers.",
                "Conservá el texto y agregá después un callout plegado `> [!question]- Autoevaluación` con tres preguntas y sus respuestas.",
            ),
        },
    ]
}

/// The pane whose editor shows the bar's note, or the active pane.
fn target_pane(state: &State) -> usize {
    let inline = &state.ai.ui.inline;
    if let Some(path) = &inline.note_path {
        let active = state
            .panes
            .get(state.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .is_some_and(|tab| tab.editor.path == path.as_str());
        if active {
            return state.active_pane;
        }
        if let Some(index) = state.panes.iter().position(|pane| {
            pane.tabs
                .get(pane.active)
                .is_some_and(|tab| tab.editor.path == path.as_str())
        }) {
            return index;
        }
    }
    state.active_pane
}

/// Whether an answer is ready to apply.
fn has_result(state: &State) -> bool {
    let inline = &state.ai.ui.inline;
    !busy(state) && (inline.diff.is_some() || !inline.streaming_text.trim().is_empty())
}

fn busy(state: &State) -> bool {
    state.ai.ui.inline.busy || state.ai.ui.inline_busy()
}

/// Enter in the field: applies a ready answer to the same instruction, otherwise sends the
/// instruction (a changed instruction asks again).
fn enter(state: &mut State, tx: &mut Tx) {
    if busy(state) {
        return;
    }
    let inline = &state.ai.ui.inline;
    let typed = inline.prompt.text.trim();
    let same_instruction = typed.is_empty() || typed == inline.instruction.trim();
    if has_result(state) && same_instruction {
        state.ai_inline_apply(tx);
    } else {
        state.ai_inline_submit(tx);
    }
}

/// Escape from any control in the bar dismisses it.
fn bar_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape && event.mods == Mods::default() {
        state.ai_inline_dismiss(tx);
        return true;
    }
    false
}

/// The floating bar over the editor, while it is open.
pub fn overlay(theme: &Theme, state: &State) -> Option<El> {
    if !state.ai.ui.inline.open {
        return None;
    }
    let pane = target_pane(state);
    let pane_width = state.pane_width(pane);
    let width = if pane_width > 0.0 {
        (pane_width - 2.0 * SIDE_MARGIN).clamp(MIN_WIDTH.min(pane_width), MAX_WIDTH)
    } else {
        MAX_WIDTH
    };
    let anchor = el()
        .key("ai:inline:anchor")
        .size(1.0, 1.0)
        .anchored(pane_viewport(pane), Side::Top, Align::Center, 0.0)
        .a11y_hidden();
    Some(
        el().key("ai:inline:layer")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .hover_passes_below()
            .child(anchor)
            .child(bar(theme, state, width).anchored_fit(
                "ai:inline:anchor",
                Side::Bottom,
                Align::Center,
                10.0,
            )),
    )
}

/// The card itself.
pub fn bar(theme: &Theme, state: &State, width: f32) -> El {
    let inline = &state.ai.ui.inline;
    let busy = busy(state);
    let mut card = col()
        .key("ai:inline:bar")
        .role("dialog")
        .label(Label::Title.text())
        .w(width)
        .padding(10.0)
        .gap(8.0)
        .radius(10.0)
        .fill(theme.bg_elevated)
        .border(
            1.0,
            theme.accent.alpha(if theme.dark { 0.45 } else { 0.35 }),
        )
        .box_shadow(theme.menu_shadow())
        .on_key(bar_key)
        .child(header(theme, state))
        .child(prompt_row(theme, state, busy));

    if busy {
        card = card.child(proposals::thinking_indicator(
            theme,
            "ai:inline",
            Label::Thinking.text(),
            state.settings.config.appearance.motion,
        ));
        if !inline.streaming_text.trim().is_empty() {
            card = card.child(stream_tail(theme, &inline.streaming_text));
        }
    } else if let Some(error) = &inline.error {
        card = card.child(error_row(theme, error));
    } else if has_result(state) {
        card = card
            .child(match &inline.diff {
                Some(diff) => diff_preview(theme, diff),
                None => text_preview(theme, &inline.streaming_text),
            })
            .child(actions(theme));
    } else if inline.prompt.text.trim().is_empty() {
        card = card.child(chips(theme));
    }
    crate::motion::popover(card, state)
}

fn header(theme: &Theme, state: &State) -> El {
    let inline = &state.ai.ui.inline;
    let chars = inline.selected_text.chars().count();
    let badge = if chars > 0 {
        strings::context_size(true, chars)
    } else {
        "Cursor".to_owned()
    };
    let note = inline
        .note_path
        .as_ref()
        .map(|path| crate::vault::display_name(path.as_str(), false))
        .unwrap_or_default();
    row()
        .w_full()
        .h(22.0)
        .gap(8.0)
        .items_center()
        .child(icon(&icons::WAND, 14.0).color(theme.accent))
        .child(
            text(note)
                .font(theme.ui(600.0))
                .color(theme.text_normal)
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .child(
            el().key("ai:inline:target")
                .h(18.0)
                .px(7.0)
                .radius(9.0)
                .center()
                .fill(theme.accent_soft)
                .child(
                    text(badge)
                        .font(theme.ui_small(500.0))
                        .color(theme.accent)
                        .nowrap(),
                ),
        )
        .child(spacer())
        .child(
            widgets::icon_button(
                theme,
                "ai:inline:close",
                Label::Dismiss.text(),
                &icons::CLOSE,
            )
            .help_keys(["Esc"])
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_dismiss(tx)),
        )
}

fn prompt_row(theme: &Theme, state: &State, busy: bool) -> El {
    let inline = &state.ai.ui.inline;
    let field = rune::text_input(&inline.prompt, theme.ui(400.0))
        .key(INLINE_PROMPT_KEY)
        .label(Label::InlinePlaceholder.text())
        .placeholder(Label::InlinePlaceholder.text(), theme.text_faint)
        .single_line()
        .h(theme::CONTROL_HEIGHT + 4.0)
        .grow(1.0)
        .min_w(0.0)
        .px(9.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(|state: &mut State| &mut state.ai.ui.inline.prompt)
        // The field would take Escape to blur itself before the bar's `on_key` sees it,
        // leaving the bar open with nothing focused.
        .on_input_key(bar_key)
        .on_submit(enter);
    let action = if busy {
        widgets::button_at(
            theme,
            "ai:inline:stop",
            Label::Stop.text(),
            Tier::Secondary,
            32.0,
        )
        .on_press(|state: &mut State| state.ai_cancel())
    } else {
        let mut send = widgets::button_at(
            theme,
            "ai:inline:send",
            Label::Send.text(),
            Tier::Secondary,
            32.0,
        );
        if inline.prompt.text.trim().is_empty() {
            send = send.disabled(true).opacity(0.5);
        } else {
            send = send.on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_submit(tx));
        }
        send
    };
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(field)
        .child(action)
}

fn chips(theme: &Theme) -> El {
    let mut chips = row()
        .key("ai:inline:chips")
        .w_full()
        .gap(6.0)
        .items_center()
        .flex_wrap();
    for suggestion in suggestions() {
        let instruction = suggestion.instruction;
        chips = chips.child(
            row()
                .key(suggestion.key)
                .role("button")
                .label(suggestion.label)
                .help(instruction)
                .focusable(true)
                .press_on_return()
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .items_center()
                .radius(12.0)
                .fill(theme.tint)
                .border(1.0, theme.border)
                .hover_fill(theme.accent_soft)
                .hover_border(theme.accent.alpha(0.4))
                .press_fill(theme.item_active)
                .press_scale(0.97)
                .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                .focus_border(theme.accent)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    let mut prompt = rune::TextEdit::new(instruction.to_owned());
                    prompt.set_selection(instruction.len(), instruction.len());
                    state.ai.ui.inline.prompt = prompt;
                    state.ai_inline_submit(tx);
                    tx.focus_when_shown(INLINE_PROMPT_KEY, tx.focus_visible());
                })
                .child(icon(&icons::SPARKLE, 11.0).color(theme.accent))
                .child(
                    text(suggestion.label)
                        .font(theme.ui_small(500.0))
                        .color(theme.text_normal)
                        .nowrap(),
                ),
        );
    }
    chips
}

fn preview_font(theme: &Theme) -> rune::TextStyle {
    theme.mono_at(12.0 * theme.ui_scale())
}

/// The last characters of the answer as it streams in.
fn stream_tail(theme: &Theme, streaming: &str) -> El {
    let chars = streaming.chars().count();
    let tail: String = if chars > STREAM_TAIL_CHARS {
        let skip = chars - STREAM_TAIL_CHARS;
        format!("…{}", streaming.chars().skip(skip).collect::<String>())
    } else {
        streaming.to_owned()
    };
    el().key("ai:inline:stream")
        .w_full()
        .px(8.0)
        .py(6.0)
        .radius(6.0)
        .fill(theme.tint)
        .child(
            text(tail)
                .font(preview_font(theme))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
}

/// One `+`, `−` or context line of the preview, on a single truncated line.
fn preview_line(theme: &Theme, key: String, kind: DiffLineKind, content: &str) -> El {
    let (sign, ink, fill) = match kind {
        DiffLineKind::Added => (
            "+",
            theme.added(),
            theme.added().alpha(if theme.dark { 0.13 } else { 0.10 }),
        ),
        DiffLineKind::Removed => (
            "−",
            theme.danger,
            theme.danger.alpha(if theme.dark { 0.13 } else { 0.08 }),
        ),
        DiffLineKind::Context => (" ", theme.text_faint, Color::TRANSPARENT),
    };
    let content = content.trim_end_matches(['\n', '\r']);
    row()
        .key(key)
        .w_full()
        .h(19.0)
        .items_center()
        .fill(fill)
        .child(
            text(sign)
                .font(preview_font(theme))
                .color(ink)
                .w(16.0)
                .pl(4.0)
                .a11y_hidden(),
        )
        .child(
            text(if content.is_empty() { " " } else { content }.to_owned())
                .font(preview_font(theme))
                .color(if kind == DiffLineKind::Context {
                    theme.text_muted
                } else {
                    theme.text_normal
                })
                .grow(1.0)
                .min_w(0.0)
                .pr(6.0)
                .truncate(),
        )
}

fn preview_frame(theme: &Theme, summary: String) -> El {
    col()
        .key("ai:inline:diff")
        .role("group")
        .label(summary)
        .w_full()
        .py(4.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
}

fn more_line(theme: &Theme, rest: usize) -> El {
    text(format!("… +{}", strings::number(rest)))
        .key("ai:inline:more")
        .font(preview_font(theme))
        .color(theme.text_faint)
        .pl(20.0)
        .pt(2.0)
        .nowrap()
}

/// The changed lines of the note, with context trimmed to keep the card short.
fn diff_preview(theme: &Theme, diff: &NoteDiff) -> El {
    let summary = format!("+{} −{}", diff.added_lines, diff.removed_lines);
    let changed: Vec<_> = diff
        .hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| line.kind != DiffLineKind::Context)
        .collect();
    let mut frame = preview_frame(theme, summary);
    for (index, line) in changed.iter().take(MAX_PREVIEW_LINES).enumerate() {
        frame = frame.child(preview_line(
            theme,
            format!("ai:inline:diff:{index}"),
            line.kind,
            &line.text,
        ));
    }
    if changed.len() > MAX_PREVIEW_LINES {
        frame = frame.child(more_line(theme, changed.len() - MAX_PREVIEW_LINES));
    }
    frame
}

/// The answer as plain additions, when no diff could be built.
fn text_preview(theme: &Theme, answer: &str) -> El {
    let lines: Vec<&str> = answer.trim_end().lines().collect();
    let mut frame = preview_frame(theme, format!("+{}", lines.len()));
    for (index, line) in lines.iter().take(MAX_PREVIEW_LINES).enumerate() {
        frame = frame.child(preview_line(
            theme,
            format!("ai:inline:diff:{index}"),
            DiffLineKind::Added,
            line,
        ));
    }
    if lines.len() > MAX_PREVIEW_LINES {
        frame = frame.child(more_line(theme, lines.len() - MAX_PREVIEW_LINES));
    }
    frame
}

fn actions(theme: &Theme) -> El {
    let hint = match i18n::active() {
        Lang::Es => "↵ aplicar · Esc descartar",
        Lang::En => "↵ apply · Esc dismiss",
    };
    row()
        .key("ai:inline:actions")
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            widgets::button(
                theme,
                "ai:inline:apply",
                Label::InlineApply.text(),
                Tier::Primary,
            )
            .help_keys(["Enter"])
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_apply(tx)),
        )
        .child(
            widgets::button(
                theme,
                "ai:inline:continue",
                Label::InlineContinueInPanel.text(),
                Tier::Secondary,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_continue_in_panel(tx)),
        )
        .child(
            widgets::button(
                theme,
                "ai:inline:dismiss",
                Label::Dismiss.text(),
                Tier::Ghost,
            )
            .help_keys(["Esc"])
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_dismiss(tx)),
        )
        .child(spacer())
        .child(
            text(hint)
                .font(theme.ui_small(400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
}

fn error_row(theme: &Theme, error: &str) -> El {
    row()
        .key("ai:inline:error")
        .role("alert")
        .label(error)
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.danger.alpha(if theme.dark { 0.12 } else { 0.07 }))
        .child(
            text(error.to_owned())
                .font(theme.ui(500.0))
                .color(theme.danger)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            widgets::button(
                theme,
                "ai:inline:retry",
                Label::Retry.text(),
                Tier::Secondary,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_inline_submit(tx)),
        )
}
