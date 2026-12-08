//! The right sidebar's AI panel: a compact header (model, Ask/Agent, study style, history), a
//! contextual welcome, the conversation with rich Markdown, tool traces and reviewable
//! proposals, the flashcard tray, the folder drawer and a multiline composer with context chips
//! and `@`/`/` popups.
//!
//! The panel only reads state. Every press calls a `State` method that dispatches to the worker
//! or edits the note through the editor, so nothing here blocks the frame.

use core_ai::QuickAction;
use core_config::{AiMode, AiPedagogy, FlashcardTarget};
use rune::{
    Align, Color, El, HasPopup, Key, KeyEvent, ScrollSpec, Side, TextEdit, Tx, WheelEvent, col, el,
    icon, row, spacer, text, text_input,
};

use super::folder::{self, FolderDraft};
use super::markdown::{self, MarkdownActions};
use super::mentions::{ComposerPopup, ContextChip, SlashCommand};
use super::proposals::{
    self, CreateNoteLabels, DiffCardLabels, GradeCardLabels, PrecachedCardView, QuizCardLabels,
};
use super::shell::{Disclosure, Notice};
use super::strings::{self, Label};
use super::tools::ToolProposal;
use super::{AuthPhase, ChatTurn, RequestPhase, UiProposal};
use crate::i18n::{self, Lang};
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};
use crate::{State, pane_key};

/// The scrolling conversation; the jump pill scrolls it to the end.
const MESSAGES_KEY: &str = "ai:messages";
/// The composer's height grows with its text between these bounds.
const COMPOSER_MIN_H: f32 = 36.0;
const COMPOSER_MAX_H: f32 = 130.0;

/// Text the shared catalog in `strings.rs` does not have yet, in the active language.
fn loc(en: &'static str, es: &'static str) -> &'static str {
    match i18n::active() {
        Lang::En => en,
        Lang::Es => es,
    }
}

fn lang_es() -> bool {
    i18n::active() == Lang::Es
}

// ---------------------------------------------------------------------------------------------
// Panel and connection states
// ---------------------------------------------------------------------------------------------

/// The whole panel. It fills the sidebar body: a compact header, a scrolling conversation and a
/// composer pinned below.
pub fn panel(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let root = col().key("ai-panel").w_full().h_full().min_h(0.0).gap(8.0);
    if ai.auth_in_progress() {
        return root.child(waiting_card(theme, state));
    }
    if ai.ui.auth_phase == AuthPhase::Loading {
        return root.child(status_line(theme, "ai:status", Label::Loading.text()));
    }
    if ai.ui.auth_phase == AuthPhase::SigningOut {
        return root.child(status_line(theme, "ai:status", Label::SigningOut.text()));
    }
    if !state.ai_connected() {
        return root.child(not_connected_card(theme, state));
    }
    if !state.settings.config.ai.enabled {
        return root.child(disabled_card(theme));
    }
    ready(theme, state, root)
}

fn provider(state: &State) -> &str {
    match state.settings.config.ai.provider.trim() {
        "openai" => "openai",
        "ollama" => "ollama",
        _ => "chatgpt",
    }
}

/// Signed out of ChatGPT, or no OpenAI API key on this device. Ollama needs no credential, so
/// its problems (server down, no models) show inside the ready panel instead.
fn not_connected_card(theme: &Theme, state: &State) -> El {
    if provider(state) == "openai" {
        return card(theme, "ai:no-key")
            .child(heading(theme, Label::ProviderOpenAi.text()))
            .child(paragraph(
                theme,
                "ai:no-key-text",
                loc(
                    "Add your OpenAI API key in AI settings to start. It is stored on this device only.",
                    "Agregá tu clave de API de OpenAI en Ajustes de IA para empezar. Se guarda solo en este dispositivo.",
                ),
                theme.text_muted,
            ))
            .child(
                widgets::button_at(
                    theme,
                    "ai:sign-in",
                    Label::OpenSettings.text(),
                    Tier::Primary,
                    32.0,
                )
                .w_full()
                .on_press_tx(open_ai_settings),
            );
    }
    signed_out_card(theme, state)
}

fn signed_out_card(theme: &Theme, state: &State) -> El {
    let mut card = card(theme, "ai:signed-out")
        .child(heading(theme, Label::Title.text()))
        .child(paragraph(
            theme,
            "ai:intro",
            Label::Intro.text(),
            theme.text_muted,
        ));
    if let AuthPhase::Failed(error) = &state.ai.ui.auth_phase {
        card = card.child(banner(
            theme,
            "ai:auth-error",
            &strings::error(error),
            theme.text_error,
            None,
        ));
    }
    card.child(sign_in_button(theme, "ai:sign-in"))
        .child(settings_link(theme))
}

fn disabled_card(theme: &Theme) -> El {
    card(theme, "ai:disabled")
        .child(heading(theme, Label::Title.text()))
        .child(paragraph(
            theme,
            "ai:disabled-text",
            Label::Disabled.text(),
            theme.text_muted,
        ))
        .child(
            widgets::button_at(
                theme,
                "ai:enable",
                Label::TurnOn.text(),
                Tier::Primary,
                32.0,
            )
            .w_full()
            .on_press(|state: &mut State| {
                state.ai_set_enabled(true);
                state.ai_on_shown();
            }),
        )
        .child(settings_link(theme))
}

fn waiting_card(theme: &Theme, state: &State) -> El {
    let phase = &state.ai.ui.auth_phase;
    let message = match phase {
        AuthPhase::Starting => Label::Starting.text(),
        AuthPhase::WaitingForBrowser => Label::Waiting.text(),
        _ => Label::Connecting.text(),
    };
    let mut card = card(theme, "ai:waiting")
        .child(heading(theme, Label::ChatGpt.text()))
        .child(status_line(theme, "ai:status", message));
    if *phase == AuthPhase::WaitingForBrowser {
        card = card.child(paragraph(
            theme,
            "ai:waiting-help",
            Label::WaitingHelp.text(),
            theme.text_muted,
        ));
    }
    let mut buttons = row().w_full().gap(6.0);
    if state.ai.last_auth_url.is_some() {
        buttons = buttons.child(
            widgets::button(
                theme,
                "ai:reopen",
                Label::ReopenBrowser.text(),
                Tier::Secondary,
            )
            .grow(1.0)
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_reopen_browser(tx)),
        );
    }
    buttons = buttons.child(
        widgets::button(theme, "ai:cancel", Label::Cancel.text(), Tier::Ghost)
            .grow(1.0)
            .on_press(|state: &mut State| state.ai_cancel()),
    );
    card.child(buttons)
}

// ---------------------------------------------------------------------------------------------
// Ready layout
// ---------------------------------------------------------------------------------------------

fn ready(theme: &Theme, state: &State, root: El) -> El {
    let ai = &state.ai;
    let disclosure = state.ai_disclosure();
    let selection = disclosure.as_ref().is_some_and(|d| d.selection);
    let folder_open = ai.folder_draft.is_some();

    let mut root = root.child(header(theme, state));
    for alert in top_alerts(theme, state, folder_open) {
        root = root.child(alert);
    }

    let mut messages = col().w_full().gap(12.0).pb(4.0);
    if let Some(draft) = &ai.folder_draft {
        messages = messages.child(folder_drawer(theme, state, draft));
    } else if ai.ui.turns.is_empty() {
        messages = messages.child(empty_state(theme, state, disclosure.is_some()));
    }
    let mut ordinal = 0;
    for (index, turn) in ai.ui.turns.iter().enumerate() {
        messages = messages.child(turn_view(theme, state, index, turn, ordinal, selection));
        ordinal += turn.proposals.len();
    }
    if ai.ui.flashcards_busy() && !folder_open {
        messages = messages.child(status_line(
            theme,
            "ai:generating",
            Label::Generating.text(),
        ));
    }
    if !ai.ui.proposals.is_empty() {
        messages = messages.child(proposals_tray(theme, state));
    }

    root = root
        .child(conversation(theme, state, messages))
        .child(composer(theme, state, disclosure.as_ref()));
    if ai.ui.model_popover_open {
        root = root.child(model_menu(theme, state));
    }
    if ai.ui.sessions_popover_open {
        root = root.child(sessions_menu(theme, state));
    }
    root
}

/// Status, provider problems, errors that belong to no turn, and notices, under the header.
fn top_alerts(theme: &Theme, state: &State, folder_open: bool) -> Vec<El> {
    let ai = &state.ai;
    let mut alerts = Vec::new();
    if ai.ui.auth_phase == AuthPhase::Connecting {
        alerts.push(status_line(theme, "ai:status", Label::Refreshing.text()));
    }
    let error = request_or_auth_error(state);
    if let Some(error) = &error {
        // A failed chat turn shows its error in place, with Retry; everything else shows here.
        let on_turn = ai
            .ui
            .turns
            .last()
            .is_some_and(|turn| turn.failed.as_ref() == Some(error));
        if !on_turn && !folder_open {
            let action = strings::needs_reconnect(error)
                .then(|| reconnect_button(theme, state, "ai:reconnect"));
            alerts.push(banner(
                theme,
                "ai:error",
                &strings::error(error),
                theme.text_error,
                action,
            ));
        }
    }
    if ai.ui.models.is_empty()
        && !ai.ui.is_busy()
        && error.is_none()
        && ai.ui.auth_phase != AuthPhase::Connecting
    {
        alerts.push(provider_status(theme, state));
    }
    if !folder_open && let Some(notice) = &ai.notice {
        let (message, color) = notice_parts(theme, notice);
        alerts.push(banner(theme, "ai:notice", message, color, None));
    }
    alerts
}

fn notice_parts<'a>(theme: &Theme, notice: &'a Notice) -> (&'a str, Color) {
    match notice {
        Notice::Info(message) => (message, theme.accent),
        Notice::Error(message) => (message, theme.text_error),
    }
}

/// No models loaded: the Ollama server is down or has none, or the list could not be fetched.
fn provider_status(theme: &Theme, state: &State) -> El {
    let message = if provider(state) == "ollama" {
        loc(
            "Ollama is not answering or has no models. Start it with `ollama serve`, pull a model, then refresh.",
            "Ollama no responde o no tiene modelos. Inicialo con `ollama serve`, descargá un modelo y actualizá.",
        )
    } else {
        Label::NoModels.text()
    };
    let actions = row()
        .w_full()
        .gap(6.0)
        .child(
            widgets::button_at(
                theme,
                "ai:refresh-models",
                Label::RefreshModels.text(),
                Tier::Secondary,
                28.0,
            )
            .grow(1.0)
            .on_press(|state: &mut State| state.ai_refresh_models()),
        )
        .child(
            widgets::button_at(
                theme,
                "ai:open-settings",
                Label::OpenSettings.text(),
                Tier::Ghost,
                28.0,
            )
            .on_press_tx(open_ai_settings),
        );
    banner(
        theme,
        "ai:provider-status",
        message,
        theme.warning,
        Some(actions),
    )
}

/// The newest failure worth showing: a request error, or an auth error after connecting.
fn request_or_auth_error(state: &State) -> Option<core_ai::AiError> {
    if let RequestPhase::Failed(error) = &state.ai.ui.request_phase {
        return Some(error.clone());
    }
    match &state.ai.ui.auth_phase {
        AuthPhase::Failed(error) => Some(error.clone()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Header
// ---------------------------------------------------------------------------------------------

/// Two compact rows: the model picker with history, new chat and settings; then Ask/Agent, the
/// study style and Clear.
fn header(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let chat_busy = ai.ui.chat_busy();
    let top = row()
        .w_full()
        .gap(2.0)
        .items_center()
        .child(model_button(theme, state))
        .child(spacer())
        .child(
            widgets::icon_toggle(
                theme,
                "ai:sessions",
                Label::ChatHistory.text(),
                &icons::HISTORY,
                ai.ui.sessions_popover_open,
            )
            .expanded(ai.ui.sessions_popover_open)
            .controls("ai:sessions:menu")
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                let open = !state.ai.ui.sessions_popover_open;
                state.ai.ui.sessions_popover_open = open;
                state.ai.ui.model_popover_open = false;
                if open {
                    state.ai_refresh_sessions();
                    let target = if state.ai.ui.saved_sessions.is_empty() {
                        "ai:sessions"
                    } else {
                        "ai:sessions:option:0"
                    };
                    tx.focus_when_shown(target, tx.focus_visible());
                }
            }),
        )
        .child(
            widgets::icon_button(theme, "ai:new-chat", Label::NewChat.text(), &icons::PLUS)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    state.ai.ui.sessions_popover_open = false;
                    state.ai_new_chat(tx);
                }),
        )
        .child(
            widgets::icon_button(
                theme,
                "ai:settings",
                Label::OpenSettings.text(),
                &icons::SETTINGS,
            )
            .on_press_tx(open_ai_settings),
        );

    let mut bottom = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(mode_toggle(theme, state))
        .child(pedagogy_button(theme, state))
        .child(spacer());
    if !ai.ui.turns.is_empty() && !chat_busy {
        bottom = bottom.child(
            widgets::icon_button(theme, "ai:clear", Label::ClearChat.text(), &icons::TRASH)
                .on_press(|state: &mut State| state.ai_clear_chat()),
        );
    }
    col()
        .key("ai:header")
        .role("toolbar")
        .label(Label::Title.text())
        .w_full()
        .gap(4.0)
        .pb(6.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(top)
        .child(bottom)
}

fn model_label(state: &State) -> String {
    let id = state.settings.config.ai.model.trim();
    if id.is_empty() {
        return Label::Model.text().to_owned();
    }
    state
        .ai
        .ui
        .models
        .iter()
        .find(|model| model.id == id)
        .map_or_else(|| id.to_owned(), |model| model.label.clone())
}

/// The inline model picker: a press opens the list right here instead of Settings.
fn model_button(theme: &Theme, state: &State) -> El {
    let label = model_label(state);
    let open = state.ai.ui.model_popover_open;
    row()
        .key("ai:model")
        .role("combobox")
        .label(format!("{}: {label}", Label::Model.text()))
        .help(Label::ModelHelp.text())
        .expanded(open)
        .controls("ai:model:menu")
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .px(6.0)
        .gap(6.0)
        .min_w(0.0)
        .shrink()
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(if open {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .focus_border(theme.text_faint)
        .on_press_tx(|state: &mut State, tx: &mut Tx| {
            let open = !state.ai.ui.model_popover_open;
            state.ai.ui.model_popover_open = open;
            state.ai.ui.sessions_popover_open = false;
            if open {
                let current = state.settings.config.ai.model.trim();
                let selected = state
                    .ai
                    .ui
                    .models
                    .iter()
                    .position(|model| model.id == current)
                    .unwrap_or(0);
                let target = if state.ai.ui.models.is_empty() {
                    "ai:model:refresh".to_owned()
                } else {
                    format!("ai:model:option:{selected}")
                };
                tx.focus_when_shown(target, tx.focus_visible());
            }
        })
        .child(
            icon(&icons::SPARKLE, 14.0)
                .color(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text(label)
                .font(theme.ui_at(12.5, 500.0).lh(17.0))
                .color(theme.text_normal)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            icon(&icons::CHEVRON_DOWN, 12.0)
                .color(theme.text_faint)
                .a11y_hidden(),
        )
}

/// Ask and Agent as one switch drawn as a two-segment pill.
fn mode_toggle(theme: &Theme, state: &State) -> El {
    let mode = state.ai_mode();
    let agent = mode == AiMode::Agent;
    let segment = |label: &'static str, glyph: Option<&'static rune::Icon>, active: bool| {
        let mut segment = row()
            .h(22.0)
            .px(8.0)
            .gap(4.0)
            .items_center()
            .radius(theme::CONTROL_RADIUS - 1.0)
            .fill(if active {
                theme.bg_primary
            } else {
                Color::TRANSPARENT
            })
            .a11y_hidden();
        if let Some(glyph) = glyph {
            segment = segment.child(icon(glyph, 12.0).color(if active {
                theme.accent
            } else {
                theme.text_faint
            }));
        }
        segment.child(
            text(label)
                .font(
                    theme
                        .ui_at(11.5, if active { 600.0 } else { 500.0 })
                        .lh(15.0),
                )
                .color(if active {
                    theme.text_normal
                } else {
                    theme.text_muted
                })
                .nowrap(),
        )
    };
    row()
        .key("ai:mode-toggle")
        .role("switch")
        .label(Label::ModeAgent.text())
        .help(Label::ModeHelp.text())
        .checked(agent)
        .focusable(true)
        .press_on_return()
        .padding(2.0)
        .gap(2.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.tint)
        .hover_fill(theme.item_hover)
        .focus_border(theme.text_faint)
        .press_scale(0.97)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press(|state: &mut State| state.ai_toggle_mode())
        .child(segment(Label::ModeAsk.text(), None, !agent))
        .child(segment(Label::ModeAgent.text(), Some(&icons::BOT), agent))
}

fn next_pedagogy(pedagogy: AiPedagogy) -> AiPedagogy {
    match pedagogy {
        AiPedagogy::Standard => AiPedagogy::SocraticTutor,
        AiPedagogy::SocraticTutor => AiPedagogy::Feynman,
        AiPedagogy::Feynman => AiPedagogy::ExamCoach,
        AiPedagogy::ExamCoach => AiPedagogy::Standard,
    }
}

/// The study style; a press cycles Assistant → Tutor → Feynman → Exam coach. Accented while a
/// study style is on.
fn pedagogy_button(theme: &Theme, state: &State) -> El {
    let pedagogy = state.ai_pedagogy();
    let studying = pedagogy != AiPedagogy::Standard;
    let label = strings::pedagogy_label(pedagogy);
    row()
        .key("ai:pedagogy")
        .role("button")
        .label(format!("{}: {label}", Label::PedagogyLabel.text()))
        .help(Label::PedagogyHelp.text())
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .px(7.0)
        .gap(5.0)
        .min_w(0.0)
        .shrink()
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(if studying {
            theme.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(if studying {
            theme.accent.alpha(0.22)
        } else {
            theme.item_hover
        })
        .press_fill(theme.item_active)
        .focus_border(theme.text_faint)
        .press_scale(0.97)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press(|state: &mut State| {
            let next = next_pedagogy(state.ai_pedagogy());
            state.ai_set_pedagogy(next);
        })
        .child(
            icon(&icons::GRADUATION_CAP, 13.0)
                .color(if studying {
                    theme.accent
                } else {
                    theme.text_faint
                })
                .a11y_hidden(),
        )
        .child(
            text(label)
                .font(theme.ui_at(11.5, 500.0).lh(15.0))
                .color(if studying {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .min_w(0.0)
                .truncate(),
        )
}

// ---------------------------------------------------------------------------------------------
// Header popovers
// ---------------------------------------------------------------------------------------------

/// The shared popover surface anchored under `trigger`. A press outside or Escape closes it and
/// returns focus to the trigger.
fn popover_surface(
    theme: &Theme,
    state: &State,
    key: &str,
    trigger: &'static str,
    label: &str,
    count: usize,
    close: fn(&mut State),
) -> El {
    let menu = col()
        .key(key)
        .role("listbox")
        .label(label)
        .anchored_fit(trigger, Side::Bottom, Align::Start, 4.0)
        .min_w(220.0)
        .max_w(300.0)
        .max_h(320.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .padding(4.0)
        .gap(1.0)
        .radius(8.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, move |state: &mut State, tx: &mut Tx| {
            close(state);
            tx.focus(trigger, true);
        })
        .on_key(move |_: &mut State, event: &KeyEvent, tx: &mut Tx| {
            let step: isize = match event.key {
                Key::Down => 1,
                Key::Up => -1,
                _ => return false,
            };
            if event.mods != rune::Mods::default() || count == 0 {
                return false;
            }
            let prefix = format!("{trigger}:option:");
            let current = tx
                .focused()
                .and_then(|key| key.strip_prefix(prefix.as_str()))
                .and_then(|index| index.parse::<isize>().ok());
            let next = current.map_or(0, |current| (current + step).rem_euclid(count as isize));
            tx.focus(format!("{prefix}{next}"), true);
            true
        });
    crate::motion::popover(menu, state)
}

fn menu_row(theme: &Theme, key: String, label: &str, selected: bool) -> El {
    row()
        .key(key)
        .role("option")
        .label(label)
        .checked(selected)
        .focusable(true)
        .press_on_return()
        .no_focus_ring()
        .w_full()
        .min_h(28.0)
        .px(8.0)
        .py(4.0)
        .gap(8.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(if selected {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.menu_hover())
        .focus_fill(theme.menu_hover())
}

fn menu_divider(theme: &Theme) -> El {
    el().w_full()
        .h(1.0)
        .my(3.0)
        .fill(theme.border)
        .a11y_hidden()
}

fn model_menu(theme: &Theme, state: &State) -> El {
    let current = state.settings.config.ai.model.trim();
    let mut menu = popover_surface(
        theme,
        state,
        "ai:model:menu",
        "ai:model",
        Label::Model.text(),
        state.ai.ui.models.len(),
        |state| state.ai.ui.model_popover_open = false,
    );
    if state.ai.ui.models.is_empty() {
        menu = menu.child(
            text(Label::NoModels.text())
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_faint)
                .px(8.0)
                .py(6.0),
        );
    }
    for (index, model) in state.ai.ui.models.iter().enumerate() {
        let selected = model.id == current;
        let id = model.id.clone();
        let mut item = menu_row(
            theme,
            format!("ai:model:option:{index}"),
            &model.label,
            selected,
        )
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.ai_set_model(id.clone());
            tx.focus("ai:model", tx.focus_visible());
        })
        .child(
            text(model.label.clone())
                .font(
                    theme
                        .ui_at(12.5, if selected { 600.0 } else { 400.0 })
                        .lh(17.0),
                )
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
        if selected {
            item = item.child(icon(&icons::CHECK, 13.0).color(theme.accent));
        }
        menu = menu.child(item);
    }
    menu.child(menu_divider(theme))
        .child(
            menu_row(
                theme,
                "ai:model:refresh".to_owned(),
                Label::RefreshModels.text(),
                false,
            )
            .on_press(|state: &mut State| {
                state.ai.ui.model_popover_open = false;
                state.ai_refresh_models();
            })
            .child(icon(&icons::REFRESH, 13.0).color(theme.text_faint))
            .child(menu_text(theme, Label::RefreshModels.text())),
        )
        .child(
            menu_row(
                theme,
                "ai:model:settings".to_owned(),
                Label::OpenSettings.text(),
                false,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.ai.ui.model_popover_open = false;
                open_ai_settings(state, tx);
            })
            .child(icon(&icons::SETTINGS, 13.0).color(theme.text_faint))
            .child(menu_text(
                theme,
                &format!("{}…", Label::OpenSettings.text()),
            )),
        )
}

fn menu_text(theme: &Theme, label: &str) -> El {
    text(label.to_owned())
        .font(theme.ui_at(12.5, 400.0).lh(17.0))
        .color(theme.text_normal)
        .grow(1.0)
        .min_w(0.0)
        .truncate()
}

fn sessions_menu(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let mut menu = popover_surface(
        theme,
        state,
        "ai:sessions:menu",
        "ai:sessions",
        Label::ChatHistory.text(),
        ai.ui.saved_sessions.len(),
        |state| state.ai.ui.sessions_popover_open = false,
    );
    if ai.ui.saved_sessions.is_empty() {
        return menu.child(
            text(Label::NoSavedSessions.text())
                .key("ai:sessions:empty")
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_faint)
                .px(8.0)
                .py(8.0),
        );
    }
    let busy = ai.ui.chat_busy();
    for (index, session) in ai.ui.saved_sessions.iter().enumerate() {
        let current = session.id == ai.ui.session_id;
        let title = if session.title.trim().is_empty() {
            Label::UntitledChat.text().to_owned()
        } else {
            session.title.clone()
        };
        let mut meta = row().gap(6.0).items_center().child(
            text(turn_count(session.turn_count))
                .font(theme.ui_at(10.5, 400.0).lh(13.0))
                .color(theme.text_faint)
                .nowrap(),
        );
        if session.pedagogy != AiPedagogy::Standard {
            meta = meta.child(pill(
                theme,
                strings::pedagogy_label(session.pedagogy),
                theme.accent,
            ));
        }
        let load_id = session.id.clone();
        let delete_id = session.id.clone();
        let item = menu_row(
            theme,
            format!("ai:sessions:option:{index}"),
            &title,
            current,
        )
        .disabled(busy)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.ai.ui.sessions_popover_open = false;
            state.ai_load_session(&load_id);
            tx.focus_when_shown("ai:prompt", tx.focus_visible());
        })
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title.clone())
                        .font(
                            theme
                                .ui_at(12.5, if current { 600.0 } else { 400.0 })
                                .lh(17.0),
                        )
                        .color(theme.text_normal)
                        .w_full()
                        .truncate(),
                )
                .child(meta),
        );
        menu = menu.child(
            row()
                .w_full()
                .gap(2.0)
                .items_center()
                .child(item.grow(1.0).min_w(0.0))
                .child(
                    widgets::icon_button(
                        theme,
                        &format!("ai:sessions:delete:{index}"),
                        Label::DeleteSession.text(),
                        &icons::TRASH,
                    )
                    .disabled(busy && current)
                    .on_press(move |state: &mut State| state.ai_delete_session(&delete_id)),
                ),
        );
    }
    menu
}

fn turn_count(count: usize) -> String {
    let number = strings::number(count);
    match (i18n::active(), count) {
        (Lang::En, 1) => "1 message".to_owned(),
        (Lang::En, _) => format!("{number} messages"),
        (Lang::Es, 1) => "1 mensaje".to_owned(),
        (Lang::Es, _) => format!("{number} mensajes"),
    }
}

// ---------------------------------------------------------------------------------------------
// Empty state
// ---------------------------------------------------------------------------------------------

/// The welcome a new chat shows: quick actions on the open note, study starters and, when the
/// review history has something to work on, the exam and weak-topics card. It disappears with
/// the first turn so a conversation gets the whole height.
fn empty_state(theme: &Theme, state: &State, has_context: bool) -> El {
    let mut section = col()
        .key("ai:welcome")
        .w_full()
        .gap(12.0)
        .pt(4.0)
        .child(paragraph(
            theme,
            "ai:empty",
            Label::EmptyChat.text(),
            theme.text_faint,
        ))
        .child(quick_actions(theme, state, has_context));
    if let Some(card) = study_card(theme, state) {
        section = section.child(card);
    }
    section.child(study_starters(theme, state))
}

fn section_title(theme: &Theme, title: &str) -> El {
    text(title.to_owned())
        .role("heading")
        .font(theme.section_header())
        .color(theme.text_muted)
        .nowrap()
}

fn quick_actions(theme: &Theme, state: &State, has_context: bool) -> El {
    let busy = state.ai.ui.is_busy();
    let enabled = has_context && !busy;
    let action = |key: &str, label: &'static str, run: fn(&mut State)| {
        let mut button = widgets::button_at(theme, key, label, Tier::Secondary, 28.0)
            .grow(1.0)
            .w(1.0)
            .min_w(0.0);
        if enabled {
            button = button.on_press(move |state: &mut State| run(state));
        } else {
            button = button.disabled(true).opacity(0.5);
        }
        button
    };
    let mut section = col()
        .key("ai:actions")
        .role("group")
        .label(Label::QuickActions.text())
        .w_full()
        .gap(6.0)
        .child(section_title(theme, Label::QuickActions.text()))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(action(
                    "ai:action:summarize",
                    Label::Summarize.text(),
                    |s| s.ai_quick_action(QuickAction::Summarize),
                ))
                .child(action("ai:action:explain", Label::Explain.text(), |s| {
                    s.ai_quick_action(QuickAction::Explain)
                })),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(action("ai:action:improve", Label::Improve.text(), |s| {
                    s.ai_quick_action(QuickAction::ImproveWriting)
                }))
                .child(
                    action(
                        "ai:action:flashcards",
                        Label::CardsShort.text(),
                        State::ai_suggest_flashcards,
                    )
                    .disabled(
                        !enabled
                            || state.ai.saving_cards
                            || state.active_path() == Some(super::cards::PATH),
                    )
                    .label(Label::SuggestCards.text())
                    .help(Label::SuggestCards.text()),
                ),
        )
        .child(
            widgets::button_at(
                theme,
                "ai:action:folder-cards",
                Label::FolderCards.text(),
                Tier::Secondary,
                28.0,
            )
            .w_full()
            .disabled(busy || state.ai.saving_cards)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                let folder = state.explorer_folder(tx).unwrap_or_default();
                state.ai_open_folder_cards(&folder, tx);
            }),
        );
    if !has_context && !busy {
        section = section.child(paragraph(
            theme,
            "ai:actions-hint",
            Label::NoteRequired.text(),
            theme.text_faint,
        ));
    }
    section
}

/// Runs a slash command from a starter: whatever is typed in the composer becomes its topic.
fn run_starter(state: &mut State, tx: &mut Tx, command: SlashCommand) {
    let typed = state.ai.prompt.text.trim().to_owned();
    let trigger = command.trigger(lang_es());
    let text = if typed.is_empty() {
        format!("{trigger} ")
    } else {
        format!("{trigger} {typed}")
    };
    let caret = text.len();
    state.ai.prompt = TextEdit::new(text);
    state.ai.prompt.set_caret(caret);
    state.ai.ui.composer_popup = ComposerPopup::None;
    state.ai_send_prompt(tx);
}

fn study_starters(theme: &Theme, state: &State) -> El {
    let es = lang_es();
    let busy = state.ai.ui.is_busy();
    let starter = |command: SlashCommand,
                   name: &'static str,
                   title: &'static str,
                   glyph: &'static rune::Icon| {
        let trigger = command.trigger(es);
        row()
            .key(format!("ai:starter:{name}"))
            .role("button")
            .label(format!("{title} ({trigger})"))
            .help(command.description(es))
            .focusable(true)
            .press_on_return()
            .disabled(busy)
            .grow(1.0)
            .w(1.0)
            .min_w(0.0)
            .px(8.0)
            .py(6.0)
            .gap(7.0)
            .items_center()
            .radius(7.0)
            .fill(theme.bg_primary)
            .border(1.0, theme.border)
            .hover_fill(theme.item_hover)
            .hover_border(theme.text_faint)
            .press_fill(theme.item_active)
            .press_scale(0.98)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
            .focus_border(theme.text_faint)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| run_starter(state, tx, command))
            .child(icon(glyph, 14.0).color(theme.accent).a11y_hidden())
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(
                        text(title)
                            .font(theme.ui_at(12.0, 500.0).lh(16.0))
                            .color(theme.text_normal)
                            .w_full()
                            .truncate(),
                    )
                    .child(
                        text(trigger)
                            .font(theme.mono_at(10.5))
                            .color(theme.text_faint)
                            .w_full()
                            .truncate(),
                    ),
            )
    };
    col()
        .key("ai:starters")
        .role("group")
        .label(loc("Study", "Estudiar"))
        .w_full()
        .gap(6.0)
        .child(section_title(theme, loc("Study", "Estudiar")))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(starter(
                    SlashCommand::Tutor,
                    "tutor",
                    Label::PedagogySocratic.text(),
                    &icons::GRADUATION_CAP,
                ))
                .child(starter(
                    SlashCommand::Feynman,
                    "feynman",
                    loc("Feynman check", "Prueba Feynman"),
                    &icons::LIGHTBULB,
                )),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .child(starter(
                    SlashCommand::Quiz,
                    "quiz",
                    Label::QuizQuestionTitle.text(),
                    &icons::HELP,
                ))
                .child(starter(
                    SlashCommand::Organize,
                    "organize",
                    Label::OrganizeNote.text(),
                    &icons::WAND,
                )),
        )
}

/// The nearest exam and today's reviews from the planner, with one-click practice. Only shown
/// when the review history has something to work on.
fn study_card(theme: &Theme, state: &State) -> Option<El> {
    let Some(Ok(overview)) = &state.study.planner.overview else {
        return None;
    };
    let exam = overview
        .exams
        .iter()
        .filter(|exam| exam.plan.days_left() >= 0)
        .min_by_key(|exam| exam.plan.days_left());
    let due = overview
        .forecast
        .first()
        .map_or(0, |day| day.overdue + day.due);
    if exam.is_none() && due == 0 && overview.progress.learning == 0 {
        return None;
    }
    let busy = state.ai.ui.is_busy();
    let mut card = col()
        .key("ai:study-card")
        .role("group")
        .label(Label::PracticeWeakTopics.text())
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .fill(theme.accent.alpha(if theme.dark { 0.10 } else { 0.06 }))
        .border(1.0, theme.accent.alpha(0.25));
    let scope = exam.map(|exam| exam.exam.id.clone());
    if let Some(upcoming) = exam {
        let days = upcoming.plan.days_left();
        let when = match (i18n::active(), days) {
            (Lang::En, 0) => "today".to_owned(),
            (Lang::En, 1) => "tomorrow".to_owned(),
            (Lang::En, _) => format!("in {days} days"),
            (Lang::Es, 0) => "hoy".to_owned(),
            (Lang::Es, 1) => "mañana".to_owned(),
            (Lang::Es, _) => format!("en {days} días"),
        };
        card = card.child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    icon(&icons::CALENDAR, 13.0)
                        .color(theme.accent)
                        .a11y_hidden(),
                )
                .child(
                    text(upcoming.exam.name.clone())
                        .font(theme.ui_at(12.5, 600.0).lh(17.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(pill(theme, &when, theme.accent)),
        );
        if let Some(warning) = upcoming.plan.warning() {
            let id = upcoming.exam.id.clone();
            card = card
                .child(paragraph(
                    theme,
                    "ai:study-warning",
                    &warning,
                    theme.warning,
                ))
                .child(
                    widgets::button_at(
                        theme,
                        "ai:triage-exam",
                        Label::TriageExam.text(),
                        Tier::Secondary,
                        28.0,
                    )
                    .w_full()
                    .disabled(busy)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        state.ai_triage_exam(&id, tx)
                    }),
                );
        }
    }
    if due > 0 {
        let count = strings::number(due);
        let line = match (i18n::active(), due) {
            (Lang::En, 1) => "1 card due today".to_owned(),
            (Lang::En, _) => format!("{count} cards due today"),
            (Lang::Es, 1) => "1 tarjeta para hoy".to_owned(),
            (Lang::Es, _) => format!("{count} tarjetas para hoy"),
        };
        card = card.child(paragraph(theme, "ai:study-due", &line, theme.text_muted));
    }
    let weak_scope = scope.clone();
    card = card
        .child(
            widgets::button_at(
                theme,
                super::shell::WEAK_TOPICS,
                Label::PracticeWeakTopics.text(),
                Tier::Primary,
                28.0,
            )
            .w_full()
            .disabled(busy)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.ai_practice_weak_topics(weak_scope.clone(), tx)
            }),
        )
        .child(
            widgets::button_at(
                theme,
                "ai:mock-oral",
                Label::MockOralExam.text(),
                Tier::Secondary,
                28.0,
            )
            .w_full()
            .disabled(busy)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.ai_start_mock_oral(scope.clone(), tx)
            }),
        );
    Some(card)
}

// ---------------------------------------------------------------------------------------------
// Conversation
// ---------------------------------------------------------------------------------------------

/// The scrolling middle. It follows the stream while `auto_scroll` is on; scrolling up turns
/// that off and shows a pill that jumps back to the latest message.
fn conversation(theme: &Theme, state: &State, messages: El) -> El {
    let ai = &state.ai;
    let follow = ai.ui.auto_scroll;
    let scroller = col()
        .key(MESSAGES_KEY)
        .role("group")
        .label(Label::Title.text())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: follow,
        })
        .on_wheel(|state: &mut State, event: WheelEvent, _: &mut Tx| {
            // Positive `dy` turns the wheel away from the user: the reader goes back in time.
            if event.dy > 0.0 && !state.ai.ui.turns.is_empty() {
                state.ai.ui.auto_scroll = false;
            }
            false
        })
        .child(messages);
    let mut area = col()
        .key("ai:conversation")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroller);
    if !follow && !ai.ui.turns.is_empty() {
        area = area.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(8.0))
                .justify_center()
                .hover_passes_below()
                .child(
                    row()
                        .key("ai:jump-bottom")
                        .role("button")
                        .label(Label::JumpToBottom.text())
                        .focusable(true)
                        .press_on_return()
                        .h(26.0)
                        .px(10.0)
                        .gap(5.0)
                        .items_center()
                        .radius(13.0)
                        .fill(theme.bg_elevated)
                        .border(1.0, theme.modal_border)
                        .box_shadow(theme.menu_shadow())
                        .hover_fill(theme.menu_hover())
                        .press_scale(0.96)
                        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                        .on_press_tx(|state: &mut State, tx: &mut Tx| {
                            state.ai.ui.auto_scroll = true;
                            tx.scroll_to_instant(MESSAGES_KEY, 0.0, 1.0e7);
                        })
                        .child(icon(&icons::ARROW_DOWN, 12.0).color(theme.accent))
                        .child(
                            text(Label::JumpToBottom.text())
                                .font(theme.ui_at(11.5, 500.0).lh(15.0))
                                .color(theme.text_normal)
                                .nowrap(),
                        ),
                ),
        );
    }
    area
}

fn md_actions() -> MarkdownActions {
    MarkdownActions {
        on_open_wikilink: |state, tx, target| state.ai_open_wikilink(&target, tx),
        on_insert_code: |state, tx, code| state.ai_insert_text_at_cursor(&code, tx),
        copy_label: Label::Copy.text(),
        insert_label: Label::InsertAtCursor.text(),
    }
}

/// One exchange: the user's bubble, the agent's trace, the answer, its proposals, and either
/// the error with Retry or the action bar. `first_slot` is the ordinal of the turn's first
/// proposal across the chat, which the proposal handlers address.
fn turn_view(
    theme: &Theme,
    state: &State,
    index: usize,
    turn: &ChatTurn,
    first_slot: usize,
    selection: bool,
) -> El {
    let ai = &state.ai;
    let last = index + 1 == ai.ui.turns.len();
    let streaming = last && !turn.completed && turn.failed.is_none() && ai.ui.chat_busy();

    let mut prompt = col()
        .key(format!("ai:turn:{index}:prompt"))
        .w_full()
        .gap(3.0)
        .items_end()
        .child(
            text(turn.shown_prompt().to_owned())
                .font(theme.ui_at(12.5, 400.0).lh(18.0))
                .color(theme.text_normal)
                .max_w(260.0)
                .px(10.0)
                .py(6.0)
                .radius(10.0)
                .fill(theme.accent_soft)
                .wrap()
                .selectable(true),
        );
    if let Some(context) = turn.context_label.as_deref().filter(|c| !c.is_empty()) {
        prompt = prompt.child(
            row()
                .key(format!("ai:turn:{index}:context"))
                .max_w(260.0)
                .gap(4.0)
                .items_center()
                .child(
                    icon(&icons::AT_SIGN, 10.0)
                        .color(theme.text_faint)
                        .a11y_hidden(),
                )
                .child(
                    text(context.to_owned())
                        .font(theme.ui_at(10.5, 400.0).lh(13.0))
                        .color(theme.text_faint)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }

    let mut view = col()
        .key(format!("ai:turn:{index}"))
        .w_full()
        .gap(8.0)
        .child(prompt);

    if !turn.tool_steps.is_empty() {
        let toggle = TRACE_TOGGLES.get(index).copied().unwrap_or(noop);
        view = view.child(proposals::tool_trace_card(
            theme,
            &format!("ai:turn:{index}"),
            &turn.tool_steps,
            turn.trace_expanded,
            Label::ToolStepsSummary.text(),
            toggle,
        ));
    }

    let mut answer = col()
        .key(format!("ai:turn:{index}:answer"))
        .w_full()
        .gap(6.0);
    if !turn.response.is_empty() {
        let doc = ai.ui.markdown_cache.parse(&turn.response);
        answer = answer.child(
            col()
                .key(format!("ai:turn:{index}:response"))
                .w_full()
                .child(markdown::render_markdown(
                    theme,
                    &format!("ai:msg:{index}"),
                    &doc,
                    &turn.response,
                    md_actions(),
                )),
        );
    }
    if streaming && (turn.response.is_empty() || turn.tool_steps.iter().any(|s| s.in_progress)) {
        let label = if ai.ui.current_step > 0 && ai.ui.max_steps > 0 {
            strings::step_progress(ai.ui.current_step, ai.ui.max_steps)
        } else {
            Label::Thinking.text().to_owned()
        };
        answer = answer.child(proposals::thinking_indicator(
            theme,
            &format!("ai:turn:{index}"),
            &label,
            state.settings.config.appearance.motion,
        ));
    }
    view = view.child(answer);

    for (offset, proposal) in turn.proposals.iter().enumerate() {
        view = view.child(proposal_view(theme, index, proposal, first_slot + offset));
    }

    if let Some(error) = &turn.failed {
        view = view.child(turn_error(theme, state, index, last, error));
    } else if turn.completed && !turn.response.trim().is_empty() {
        view = view.child(action_bar(theme, state, index, selection));
    }
    view
}

fn turn_error(
    theme: &Theme,
    state: &State,
    index: usize,
    last: bool,
    error: &core_ai::AiError,
) -> El {
    // The newest failure keeps the panel-wide keys the shell and tests address.
    let (key, reconnect_key) = if last {
        ("ai:error".to_owned(), "ai:reconnect".to_owned())
    } else {
        (
            format!("ai:turn:{index}:error"),
            format!("ai:turn:{index}:reconnect"),
        )
    };
    let busy = state.ai.ui.is_busy();
    let mut actions = row().w_full().gap(6.0);
    if last {
        actions = actions.child(
            widgets::button_at(
                theme,
                "ai:retry",
                Label::Retry.text(),
                Tier::Secondary,
                28.0,
            )
            .disabled(busy)
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_retry_last(tx)),
        );
    }
    if strings::needs_reconnect(error) {
        actions = actions.child(reconnect_button(theme, state, &reconnect_key));
    }
    banner(
        theme,
        &key,
        &strings::error(error),
        theme.text_error,
        Some(actions),
    )
}

/// Copy, insert at the caret (or replace the selection), append and regenerate.
fn action_bar(theme: &Theme, state: &State, index: usize, selection: bool) -> El {
    let busy = state.ai.ui.is_busy();
    let response = move |state: &State| {
        state
            .ai
            .ui
            .turns
            .get(index)
            .map(|turn| turn.response.clone())
    };
    let place = if selection {
        widgets::icon_button(
            theme,
            &format!("ai:turn:{index}:cursor"),
            Label::ReplaceSelection.text(),
            &icons::DIFF,
        )
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if let Some(text) = response(&*state) {
                state.ai_replace_selection(&text, tx);
            }
        })
    } else {
        widgets::icon_button(
            theme,
            &format!("ai:turn:{index}:cursor"),
            Label::InsertAtCursor.text(),
            &icons::PENCIL,
        )
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if let Some(text) = response(&*state) {
                state.ai_insert_text_at_cursor(&text, tx);
            }
        })
    };
    row()
        .key(format!("ai:turn:{index}:actions"))
        .role("toolbar")
        .w_full()
        .gap(2.0)
        .items_center()
        .child(
            widgets::icon_button(
                theme,
                &format!("ai:turn:{index}:copy"),
                Label::Copy.text(),
                &icons::COPY,
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                if let Some(text) = response(&*state) {
                    tx.copy_then(text, |state: &mut State, _result, _| {
                        state.ai.notice = Some(Notice::Info(Label::Copied.text().to_owned()));
                    });
                }
            }),
        )
        .child(place)
        .child(
            widgets::icon_button(
                theme,
                &format!("ai:turn:{index}:insert"),
                Label::AppendToNote.text(),
                &icons::ARROW_DOWN,
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| state.ai_insert_turn(index, tx)),
        )
        .child(spacer())
        .child(
            widgets::icon_button(
                theme,
                &format!("ai:turn:{index}:regenerate"),
                Label::Regenerate.text(),
                &icons::REFRESH,
            )
            .disabled(busy)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| state.ai_regenerate_turn(index, tx)),
        )
}

/// A proposal the agent made. `slot` is its ordinal across the chat; the card's buttons reach
/// it through the slot handlers below.
fn proposal_view(theme: &Theme, turn: usize, proposal: &UiProposal, slot: usize) -> El {
    let prefix = format!("ai:turn:{turn}:proposal:{}", proposal.id);
    let card = match &proposal.kind {
        ToolProposal::EditNote(edit, diff) => proposals::edit_diff_card(
            theme,
            &prefix,
            edit,
            diff,
            &proposal.status,
            DiffCardLabels {
                apply: Label::ApplyEdit.text(),
                dismiss: Label::Dismiss.text(),
                applied: Label::EditApplied.text(),
                dismissed: loc("Dismissed", "Descartado"),
                open_note: Label::OpenNote.text(),
            },
            APPLY.get(slot).copied().unwrap_or(noop_tx),
            DISMISS.get(slot).copied().unwrap_or(noop),
            |state, tx, path| state.ai_open_note_path(&path, tx),
        ),
        ToolProposal::CreateNote(create) => proposals::create_note_card(
            theme,
            &prefix,
            create,
            &proposal.status,
            CreateNoteLabels {
                create: Label::CreateNote.text(),
                dismiss: Label::Dismiss.text(),
                created: Label::NoteCreated.text(),
                dismissed: loc("Dismissed", "Descartado"),
            },
            APPLY.get(slot).copied().unwrap_or(noop_tx),
            DISMISS.get(slot).copied().unwrap_or(noop),
        ),
        ToolProposal::QuizQuestion(quiz) => proposals::quiz_question_card(
            theme,
            &prefix,
            quiz,
            proposal.revealed_hints,
            QuizCardLabels {
                title: Label::QuizQuestionTitle.text(),
                sources: Label::Sources.text(),
                hint_button: strings::hint_button(proposal.revealed_hints, quiz.hints.len()),
            },
            HINTS.get(slot).copied().unwrap_or(noop),
            |state, tx, target| state.ai_open_wikilink(&target, tx),
        ),
        ToolProposal::StudentGrade(grade) => proposals::student_grade_card(
            theme,
            &prefix,
            grade,
            proposal.cards_queued,
            GradeCardLabels {
                title: Label::RubricTitle.text(),
                score_label: strings::grade_label(grade.score_level),
                strengths: Label::Strengths.text(),
                gaps: Label::Gaps.text(),
                sources: Label::Sources.text(),
                create_cards: strings::create_gap_cards_label(grade.suggested_cards.len()),
                cards_added: Label::GapFlashcardsAdded.text(),
            },
            GAP_CARDS.get(slot).copied().unwrap_or(noop),
            |state, tx, target| state.ai_open_wikilink(&target, tx),
        ),
        ToolProposal::Flashcards(cards) => {
            // Valid suggestions already joined the tray below; this only notes them.
            row()
                .key(format!("{prefix}:cards"))
                .gap(6.0)
                .items_center()
                .child(
                    icon(&icons::CARDS, 12.0)
                        .color(theme.text_faint)
                        .a11y_hidden(),
                )
                .child(
                    text(format!(
                        "{} · {}",
                        Label::Proposals.text(),
                        strings::number(cards.cards.len())
                    ))
                    .font(theme.ui_at(11.5, 400.0).lh(15.0))
                    .color(theme.text_faint)
                    .nowrap(),
                )
        }
    };
    if proposal.applying {
        card.opacity(0.6)
    } else {
        card
    }
}

// ---------------------------------------------------------------------------------------------
// Slot handlers
// ---------------------------------------------------------------------------------------------
//
// The cards in `proposals.rs` take plain `fn` pointers, which cannot capture a turn index or a
// proposal id. Each handler below is monomorphized for one slot: the turn index for trace
// toggles, and the proposal's ordinal across the chat for everything else. Proposals are only
// ever appended to the newest turn, so an ordinal keeps naming the same proposal between the
// frame that drew a card and the press on it. Slots past the table get no-op handlers.

/// How many turns and proposals per chat get working card handlers.
const SLOTS: usize = 128;

fn noop(_: &mut State) {}

fn noop_tx(_: &mut State, _: &mut Tx) {}

/// The id of the proposal at `slot`, counting every turn's proposals in order.
fn proposal_at(state: &State, slot: usize) -> Option<u64> {
    state
        .ai
        .ui
        .turns
        .iter()
        .flat_map(|turn| turn.proposals.iter())
        .nth(slot)
        .map(|proposal| proposal.id)
}

fn toggle_trace_at<const N: usize>(state: &mut State) {
    state.ai_toggle_trace(N);
}

fn apply_at<const N: usize>(state: &mut State, tx: &mut Tx) {
    if let Some(id) = proposal_at(state, N) {
        state.ai_apply_proposal(id, tx);
    }
}

fn dismiss_at<const N: usize>(state: &mut State) {
    if let Some(id) = proposal_at(state, N) {
        state.ai_dismiss_proposal(id);
    }
}

fn hint_at<const N: usize>(state: &mut State) {
    if let Some(id) = proposal_at(state, N) {
        state.ai_reveal_quiz_hint(id);
    }
}

fn gap_cards_at<const N: usize>(state: &mut State) {
    if let Some(id) = proposal_at(state, N) {
        state.ai_queue_gap_flashcards(id);
    }
}

macro_rules! slot_tables {
    ($($n:literal)*) => {
        const TRACE_TOGGLES: [fn(&mut State); SLOTS] = [$(toggle_trace_at::<$n>),*];
        const APPLY: [fn(&mut State, &mut Tx); SLOTS] = [$(apply_at::<$n>),*];
        const DISMISS: [fn(&mut State); SLOTS] = [$(dismiss_at::<$n>),*];
        const HINTS: [fn(&mut State); SLOTS] = [$(hint_at::<$n>),*];
        const GAP_CARDS: [fn(&mut State); SLOTS] = [$(gap_cards_at::<$n>),*];
    };
}

slot_tables!(
    0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33
    34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64
    65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95
    96 97 98 99 100 101 102 103 104 105 106 107 108 109 110 111 112 113 114 115 116 117 118 119
    120 121 122 123 124 125 126 127
);

// ---------------------------------------------------------------------------------------------
// Flashcard tray
// ---------------------------------------------------------------------------------------------

fn proposals_tray(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let selected = ai.ui.proposals.iter().filter(|p| p.selected).count();
    let skipped = ai.ui.skipped_cards.max(ai.ui.folder_skipped_cards);
    let mut tray = col()
        .key("ai:proposals")
        .role("group")
        .label(Label::Proposals.text())
        .w_full()
        .gap(6.0)
        .padding(8.0)
        .radius(8.0)
        .fill(theme.tint)
        .child(
            row()
                .w_full()
                .h(24.0)
                .gap(6.0)
                .items_center()
                .child(icon(&icons::CARDS, 13.0).color(theme.accent).a11y_hidden())
                .child(section_title(theme, Label::Proposals.text()))
                .child(spacer())
                .child(widgets::count_pill(theme, ai.ui.proposals.len())),
        );
    if skipped > 0 {
        tray = tray.child(paragraph(
            theme,
            "ai:proposals-skipped",
            &strings::skipped_cards_note(skipped),
            theme.text_faint,
        ));
    }
    for (index, proposal) in ai.ui.proposals.iter().enumerate() {
        let include = strings::include_card(index);
        tray = tray.child(proposals::flashcard_proposal_card(
            theme,
            "ai:proposals",
            PrecachedCardView {
                index,
                source_path: proposal.source.as_str(),
                kind_label: strings::kind(proposal.card.kind),
                include_label: &include,
                rendered_markdown: &proposal.rendered_markdown,
                selected: proposal.selected,
            },
            |state, index| {
                // A save in flight keeps the selection it started with.
                if !state.ai.saving_cards {
                    state.ai.ui.toggle_flashcard(index);
                }
            },
        ));
    }
    let label = if ai.saving_cards {
        Label::SavingCards.text()
    } else {
        match state.settings.config.ai.flashcard_target {
            FlashcardTarget::CentralFile => Label::SaveCards.text(),
            FlashcardTarget::CurrentNote => loc(
                "Save to their source notes",
                "Guardar en sus notas de origen",
            ),
        }
    };
    tray.child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                widgets::button_at(theme, "ai:save-cards", label, Tier::Primary, 30.0)
                    .grow(1.0)
                    .min_w(0.0)
                    .disabled(selected == 0 || ai.saving_cards)
                    .on_press(|state: &mut State| state.ai_save_selected_cards()),
            )
            .child(
                widgets::button_at(
                    theme,
                    "ai:dismiss",
                    Label::Dismiss.text(),
                    Tier::Ghost,
                    30.0,
                )
                .disabled(ai.saving_cards)
                .on_press(|state: &mut State| state.ai_dismiss_proposals()),
            ),
    )
}

// ---------------------------------------------------------------------------------------------
// Folder drawer
// ---------------------------------------------------------------------------------------------

fn folder_drawer(theme: &Theme, state: &State, draft: &FolderDraft) -> El {
    let ai = &state.ai;
    let busy = ai.ui.flashcards_busy();
    let mut form = card(theme, "ai:folder-form")
        .role("group")
        .label(Label::FolderCards.text())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    el().grow(1.0)
                        .min_w(0.0)
                        .child(heading(theme, Label::FolderCards.text())),
                )
                .child(
                    widgets::icon_button(
                        theme,
                        "ai:folder-close",
                        Label::Cancel.text(),
                        &icons::CLOSE,
                    )
                    .disabled(busy)
                    .on_press_tx(close_folder_drawer),
                ),
        );

    if busy {
        form = form.child(paragraph(
            theme,
            "ai:folder-scope",
            &draft.path.text,
            theme.text_normal,
        ));
        form = form.child(folder_progress(theme, state));
        return form.child(
            widgets::button(theme, "ai:folder-stop", Label::Stop.text(), Tier::Secondary)
                .w_full()
                .on_press(|state: &mut State| state.ai_cancel()),
        );
    }

    if let Some(error) = request_or_auth_error(state) {
        form = form.child(banner(
            theme,
            "ai:folder-error",
            &strings::error(&error),
            theme.text_error,
            strings::needs_reconnect(&error)
                .then(|| reconnect_button(theme, state, "ai:folder-reconnect")),
        ));
    }
    if let Some(notice) = &ai.notice {
        let (message, color) = notice_parts(theme, notice);
        form = form.child(banner(theme, "ai:folder-notice", message, color, None));
    }
    if !ai.ui.folder_failures.is_empty() {
        form = form.child(banner(
            theme,
            "ai:folder-failures",
            &folder_failures(ai.ui.folder_failures.len()),
            theme.warning,
            None,
        ));
    }

    let field = |edit: &TextEdit, key, label: Label| {
        text_input(edit, theme.ui(400.0))
            .key(key)
            .label(label.text())
            .w_full()
            .px(8.0)
            .py(5.0)
            .radius(theme::CONTROL_RADIUS)
            .fill(theme.input_bg)
            .border(1.0, theme.border)
            .focus_border(theme.accent)
            .color(theme.text_normal)
            .caret(theme.accent, theme.accent.alpha(0.24))
    };
    form = form
        .child(paragraph(
            theme,
            "ai:folder-path-label",
            Label::FolderPath.text(),
            theme.text_muted,
        ))
        .child(
            field(&draft.path, "ai:folder-path", Label::FolderPath)
                .single_line()
                .h(theme::CONTROL_HEIGHT)
                .placeholder(
                    loc("Folder or #tag", "Carpeta o #etiqueta"),
                    theme.text_faint,
                )
                .has_popup(HasPopup::Listbox)
                .controls("ai:folder-suggestions")
                .on_edit(|state: &mut State| {
                    &mut state
                        .ai
                        .folder_draft
                        .as_mut()
                        .expect("folder form open")
                        .path
                }),
        );
    let query = draft.path.text.trim();
    let suggestions = folder::filter_folders(&state.index, query);
    let exact = suggestions.len() == 1 && suggestions[0] == query && !query.is_empty();
    if !suggestions.is_empty() && !exact {
        let mut list = col()
            .key("ai:folder-suggestions")
            .role("listbox")
            .label(Label::FolderPath.text())
            .w_full()
            .gap(1.0);
        for (index, suggestion) in suggestions.into_iter().enumerate() {
            let shown = if suggestion.is_empty() {
                loc("Whole vault", "Toda la bóveda").to_owned()
            } else {
                suggestion.clone()
            };
            let glyph = if suggestion.starts_with('#') {
                &icons::TAGS
            } else {
                &icons::FILES
            };
            list = list.child(
                menu_row(
                    theme,
                    format!("ai:folder-suggestion:{index}"),
                    &shown,
                    suggestion == query,
                )
                .min_h(26.0)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    if let Some(draft) = state.ai.folder_draft.as_mut() {
                        let caret = suggestion.len();
                        draft.path = TextEdit::new(suggestion.clone());
                        draft.path.set_caret(caret);
                    }
                    tx.focus("ai:folder-instructions", tx.focus_visible());
                })
                .child(icon(glyph, 12.0).color(theme.text_faint).a11y_hidden())
                .child(menu_text(theme, &shown)),
            );
        }
        form = form.child(list);
    }
    form.child(paragraph(
        theme,
        "ai:folder-instructions-label",
        Label::FolderInstructions.text(),
        theme.text_muted,
    ))
    .child(
        field(
            &draft.instructions,
            "ai:folder-instructions",
            Label::FolderInstructions,
        )
        .h(72.0)
        .placeholder(Label::FolderInstructionsExample.text(), theme.text_faint)
        .on_edit(|state: &mut State| {
            &mut state
                .ai
                .folder_draft
                .as_mut()
                .expect("folder form open")
                .instructions
        }),
    )
    .child(paragraph(
        theme,
        "ai:folder-disclosure",
        Label::FolderDisclosure.text(),
        theme.text_faint,
    ))
    .child(
        row()
            .w_full()
            .gap(6.0)
            .child(
                widgets::button_at(
                    theme,
                    "ai:folder-generate",
                    Label::GenerateCards.text(),
                    Tier::Primary,
                    30.0,
                )
                .grow(1.0)
                .min_w(0.0)
                .disabled(ai.ui.is_busy() || ai.saving_cards || draft.path.text.trim().is_empty())
                .on_press(|state: &mut State| state.ai_generate_folder_cards()),
            )
            .child(
                widgets::button_at(
                    theme,
                    "ai:folder-cancel",
                    Label::Cancel.text(),
                    Tier::Ghost,
                    30.0,
                )
                .on_press_tx(close_folder_drawer),
            ),
    )
}

fn close_folder_drawer(state: &mut State, tx: &mut Tx) {
    state.ai.folder_draft = None;
    state.ai.notice = None;
    state.open_ai_panel(tx);
}

fn folder_failures(count: usize) -> String {
    let number = strings::number(count);
    match (i18n::active(), count) {
        (Lang::En, 1) => "1 note could not be processed.".to_owned(),
        (Lang::En, _) => format!("{number} notes could not be processed."),
        (Lang::Es, 1) => "No se pudo procesar 1 nota.".to_owned(),
        (Lang::Es, _) => format!("No se pudieron procesar {number} notas."),
    }
}

/// The live status of a folder request: a bar and "Note 3 of 12 · path".
fn folder_progress(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let Some((current, total, note)) = &ai.ui.folder_progress else {
        return status_line(theme, "ai:folder-status", Label::Generating.text());
    };
    let (current, total) = (*current, (*total).max(1));
    let done = current.min(total) as f32;
    let mut section = col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .key("ai:folder-progress")
                .role("status")
                .label(Label::Generating.text())
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(theme.track)
                .child(
                    el().grow(done.max(0.001))
                        .h(4.0)
                        .radius(2.0)
                        .fill(theme.accent),
                )
                .child(el().grow((total as f32 - done).max(0.001)).h(4.0)),
        )
        .child(status_line(
            theme,
            "ai:folder-status",
            &strings::folder_progress(current, total, note),
        ));
    if !ai.ui.folder_failures.is_empty() {
        section = section.child(paragraph(
            theme,
            "ai:folder-failures",
            &folder_failures(ai.ui.folder_failures.len()),
            theme.warning,
        ));
    }
    section
}

// ---------------------------------------------------------------------------------------------
// Composer
// ---------------------------------------------------------------------------------------------

/// The composer's height for its text: one line at rest, up to about five before it scrolls.
fn composer_height(text: &str) -> f32 {
    const CHARS_PER_LINE: usize = 34;
    let lines: usize = text
        .split('\n')
        .map(|line| line.chars().count().div_ceil(CHARS_PER_LINE).max(1))
        .sum();
    (lines as f32 * 18.0 + 16.0).clamp(COMPOSER_MIN_H, COMPOSER_MAX_H)
}

fn composer(theme: &Theme, state: &State, disclosure: Option<&Disclosure>) -> El {
    let ai = &state.ai;
    let busy = ai.ui.is_busy();
    let popup_open = ai.ui.composer_popup.is_open();
    let placeholder = if disclosure.is_some() {
        Label::Placeholder.text()
    } else {
        Label::PlaceholderNoNote.text()
    };
    let field = text_input(&ai.prompt, theme.ui(400.0))
        .key("ai:prompt")
        .label(Label::Prompt.text())
        .help(Label::AddContextHint.text())
        .placeholder(placeholder, theme.text_faint)
        .has_popup(HasPopup::Listbox)
        .expanded(popup_open)
        .controls("ai:popup")
        .h(composer_height(&ai.prompt.text))
        .grow(1.0)
        .min_w(0.0)
        .px(9.0)
        .py(8.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(|state: &mut State| &mut state.ai.prompt)
        .on_input_change(|state: &mut State, _: &mut Tx| state.ai_update_composer_popup())
        .on_input_key(composer_key);

    let button = if ai.ui.chat_busy() || ai.streaming() {
        send_button(theme, "ai:stop", Label::Stop.text(), &icons::CLOSE, false)
            .on_press(|state: &mut State| state.ai_cancel())
    } else {
        let disabled = busy || ai.prompt.text.trim().is_empty();
        let send = send_button(theme, "ai:send", Label::Send.text(), &icons::SEND, true);
        if disabled {
            send.disabled(true).opacity(0.5)
        } else {
            send.on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_send_prompt(tx))
        }
    };

    let mut composer = col()
        .key("ai:composer")
        .w_full()
        .gap(6.0)
        .pt(6.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border);
    if popup_open {
        composer = composer.child(popup_view(theme, state));
    }
    composer
        .child(context_chips(theme, state, disclosure))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_end()
                .child(field)
                .child(button),
        )
}

fn send_button(
    theme: &Theme,
    key: &str,
    label: &str,
    glyph: &'static rune::Icon,
    primary: bool,
) -> El {
    let (fill, ink, hover) = if primary {
        (theme.accent, theme.on_accent, theme.accent_hover)
    } else {
        (theme.control_bg, theme.text_normal, theme.control_hover)
    };
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .press_on_return()
        .size(COMPOSER_MIN_H, COMPOSER_MIN_H)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(fill)
        .border(
            1.0,
            if primary {
                Color::TRANSPARENT
            } else {
                theme.border
            },
        )
        .hover_fill(hover)
        .press_scale(0.94)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .focus_border(theme.text_faint)
        .child(icon(glyph, 15.0).color(ink))
}

/// Keys in the composer. With the popup open the arrows move, Enter or Tab accepts and Escape
/// closes; otherwise Enter sends, Shift+Enter breaks the line, ↑ in an empty composer recalls
/// the last prompt and Escape stops the request or returns to the editor.
fn composer_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    let plain = mods == rune::Mods::default();
    if state.ai.ui.composer_popup.is_open() {
        match event.key {
            Key::Down if plain => {
                state.ai_move_popup(1);
                return true;
            }
            Key::Up if plain => {
                state.ai_move_popup(-1);
                return true;
            }
            Key::Enter | Key::Tab if plain => {
                if state.ai.ui.composer_popup.is_empty() {
                    state.ai_close_popup();
                    return event.key == Key::Tab;
                }
                let selected = state.ai.ui.composer_popup.selected();
                state.ai_accept_popup(selected, tx);
                return true;
            }
            Key::Escape => {
                state.ai_close_popup();
                return true;
            }
            _ => {}
        }
    }
    match event.key {
        Key::Enter if plain => {
            state.ai_send_prompt(tx);
            true
        }
        Key::Up
            if plain && state.ai.prompt.text.is_empty() && !state.ai.ui.last_prompt.is_empty() =>
        {
            // Edit the field in place: a new `TextEdit` is a new field to Rune, which would
            // drop the keyboard focus out of the composer.
            let last = state.ai.ui.last_prompt.clone();
            state.ai.prompt.replace_text(&last);
            state.ai.prompt.set_caret(last.len());
            state.ai_update_composer_popup();
            tx.focus("ai:prompt", tx.focus_visible());
            true
        }
        Key::Escape if plain => {
            if state.ai.ui.is_busy() {
                state.ai_cancel();
            } else {
                tx.focus(pane_key(state.active_pane, "editor"), tx.focus_visible());
            }
            true
        }
        _ => false,
    }
}

/// The `@` or `/` suggestions, right above the composer. Rows take a press without moving
/// focus out of the composer.
fn popup_view(theme: &Theme, state: &State) -> El {
    let popup = &state.ai.ui.composer_popup;
    let (title, rows): (&str, Vec<(El, String)>) = match popup {
        ComposerPopup::None => return el(),
        ComposerPopup::Mention { items, .. } => (
            Label::AddContextHint.text(),
            items
                .iter()
                .map(|item| {
                    let glyph = match &item.chip {
                        ContextChip::Note(_) => &icons::NEW_NOTE,
                        ContextChip::Folder(_) => &icons::FILES,
                        ContextChip::Tag(_) => &icons::TAGS,
                    };
                    let content = row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(7.0)
                        .items_center()
                        .child(icon(glyph, 13.0).color(theme.text_faint).a11y_hidden())
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(
                                    text(item.label.clone())
                                        .font(theme.ui_at(12.5, 500.0).lh(16.0))
                                        .color(theme.text_normal)
                                        .w_full()
                                        .truncate(),
                                )
                                .child(
                                    text(item.detail.clone())
                                        .font(theme.ui_at(10.5, 400.0).lh(14.0))
                                        .color(theme.text_faint)
                                        .w_full()
                                        .truncate(),
                                ),
                        );
                    (content, item.label.clone())
                })
                .collect(),
        ),
        ComposerPopup::Slash { items, .. } => (
            loc("Commands", "Comandos"),
            items
                .iter()
                .map(|item| {
                    let content = row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(8.0)
                        .items_center()
                        .child(
                            el().px(6.0)
                                .h(18.0)
                                .center()
                                .radius(4.0)
                                .fill(theme.md.tag_bg)
                                .child(
                                    text(item.trigger)
                                        .font(theme.mono_at(11.0))
                                        .color(theme.md.tag)
                                        .nowrap(),
                                ),
                        )
                        .child(
                            text(item.description.clone())
                                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                                .color(theme.text_muted)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        );
                    (content, format!("{} — {}", item.trigger, item.description))
                })
                .collect(),
        ),
    };
    let selected = popup.selected();
    let mut list = col()
        .key("ai:popup")
        .role("listbox")
        .label(title)
        .w_full()
        .max_h(220.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .padding(4.0)
        .gap(1.0)
        .radius(8.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.menu_shadow())
        .preserve_focus_on_press(true);
    if rows.is_empty() {
        list = list.child(
            text(loc("No matches", "Sin coincidencias"))
                .font(theme.ui_at(12.0, 400.0).lh(16.0))
                .color(theme.text_faint)
                .px(8.0)
                .py(6.0),
        );
    }
    for (index, (content, label)) in rows.into_iter().enumerate() {
        let active = index == selected;
        list = list.child(
            row()
                .key(format!("ai:popup:{index}"))
                .role("option")
                .label(label)
                .focus_selected(active)
                .w_full()
                .min_h(28.0)
                .px(8.0)
                .py(4.0)
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .fill(if active {
                    theme.accent_soft
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.item_hover)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| state.ai_accept_popup(index, tx))
                .child(content),
        );
    }
    crate::motion::popover(list, state)
}

/// What the next message sends: the note or selection (a toggle), its backlinks, and the
/// `@` attachments.
fn context_chips(theme: &Theme, state: &State, disclosure: Option<&Disclosure>) -> El {
    let ai = &state.ai;
    let include = ai.include_note_context;
    let chip = |key: String, active: bool| {
        row()
            .key(key)
            .h(24.0)
            .px(7.0)
            .gap(5.0)
            .min_w(0.0)
            .items_center()
            .radius(12.0)
            .fill(if active {
                theme.accent_soft
            } else {
                theme.tint
            })
            .border(
                1.0,
                if active {
                    theme.accent.alpha(0.35)
                } else {
                    theme.border
                },
            )
            .hover_fill(theme.item_hover)
            .focus_border(theme.text_faint)
    };

    let mut note = chip(
        "ai:context-toggle".to_owned(),
        include && disclosure.is_some(),
    )
    .role("switch")
    .checked(include)
    .label(Label::IncludeNote.text())
    .focusable(true)
    .press_on_return()
    .shrink()
    .on_press(|state: &mut State| state.ai.include_note_context = !state.ai.include_note_context);
    let group_label;
    match disclosure {
        Some(disclosure) => {
            let name = crate::vault::display_name(&disclosure.path, false);
            let size = strings::context_size(disclosure.selection, disclosure.chars);
            group_label = format!("{name}: {size}");
            note = note
                .help(format!(
                    "{} · {}",
                    disclosure.path,
                    strings::context_size(disclosure.selection, disclosure.total_chars)
                ))
                .child(
                    icon(
                        if disclosure.selection {
                            &icons::PENCIL
                        } else {
                            &icons::NEW_NOTE
                        },
                        12.0,
                    )
                    .color(theme.accent)
                    .a11y_hidden(),
                )
                .child(
                    text(name)
                        .font(theme.ui_at(11.5, 500.0).lh(15.0))
                        .color(theme.text_normal)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(size)
                        .key("ai:context-size")
                        .font(theme.ui_at(10.5, 400.0).lh(14.0))
                        .color(theme.text_muted)
                        .nowrap(),
                );
            if disclosure.truncated {
                note = note.child(
                    el().key("ai:context-truncated")
                        .px(4.0)
                        .h(14.0)
                        .center()
                        .radius(4.0)
                        .fill(theme.warning.alpha(0.15))
                        .child(
                            text(Label::Truncated.text())
                                .font(theme.ui_at(10.0, 500.0).lh(12.0))
                                .color(theme.warning)
                                .nowrap(),
                        ),
                );
            }
        }
        None => {
            let message = if include && state.active_path().is_none() {
                Label::NoNote.text()
            } else {
                Label::NoContext.text()
            };
            group_label = message.to_owned();
            note = note
                .child(
                    icon(&icons::NEW_NOTE, 12.0)
                        .color(theme.text_faint)
                        .a11y_hidden(),
                )
                .child(
                    text(message)
                        .key("ai:context-size")
                        .font(theme.ui_at(11.0, 400.0).lh(15.0))
                        .color(theme.text_faint)
                        .min_w(0.0)
                        .truncate(),
                );
        }
    }

    let mut first = row().w_full().gap(5.0).items_center().child(note);
    if let Some(disclosure) = disclosure {
        let on = ai.ui.include_backlinks;
        let mut backlinks = chip("ai:backlinks".to_owned(), on)
            .role("switch")
            .checked(on)
            .label(Label::IncludeBacklinks.text())
            .help(Label::IncludeBacklinks.text())
            .focusable(true)
            .press_on_return()
            .on_press(|state: &mut State| state.ai_toggle_backlinks())
            .child(
                icon(&icons::BACKLINKS, 12.0)
                    .color(if on { theme.accent } else { theme.text_faint })
                    .a11y_hidden(),
            );
        if on {
            backlinks = backlinks.child(
                text(strings::number(disclosure.backlinks))
                    .font(theme.ui_at(10.5, 500.0).lh(14.0))
                    .color(theme.text_muted)
                    .nowrap(),
            );
        }
        first = first.child(backlinks);
    }

    let mut section = col()
        .key("ai:context")
        .role("group")
        .label(group_label)
        .w_full()
        .gap(5.0)
        .child(first);
    if !ai.ui.context_chips.is_empty() {
        let mut attached = row()
            .key("ai:chips")
            .role("list")
            .w_full()
            .gap(5.0)
            .items_center();
        for (index, item) in ai.ui.context_chips.iter().enumerate() {
            let label = item.label();
            attached = attached.child(
                chip(format!("ai:chip:{index}"), true)
                    .role("listitem")
                    .label(label.clone())
                    .shrink()
                    .pr(3.0)
                    .child(
                        text(label)
                            .font(theme.ui_at(11.5, 500.0).lh(15.0))
                            .color(theme.text_normal)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        el().key(format!("ai:chip:{index}:remove"))
                            .role("button")
                            .label(Label::ContextChipRemove.text())
                            .help(Label::ContextChipRemove.text())
                            .focusable(true)
                            .press_on_return()
                            .size(16.0, 16.0)
                            .center()
                            .radius(8.0)
                            .hover_fill(theme.item_active)
                            .on_press(move |state: &mut State| state.ai_remove_chip(index))
                            .child(icon(&icons::CLOSE, 10.0).color(theme.text_muted)),
                    ),
            );
        }
        section = section.child(attached);
    }
    section
}

// ---------------------------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------------------------

fn open_ai_settings(state: &mut State, tx: &mut Tx) {
    state.ai.ui.model_popover_open = false;
    state.ai.ui.sessions_popover_open = false;
    state.open_settings(tx);
    state.select_page(crate::settings::Page::Ai, tx);
}

fn heading(theme: &Theme, title: &str) -> El {
    row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(
            icon(&icons::SPARKLE, 15.0)
                .color(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text(title.to_owned())
                .role("heading")
                .font(theme.ui_at(14.0, 600.0).lh(19.0))
                .color(theme.text_normal)
                .truncate(),
        )
}

fn paragraph(theme: &Theme, key: &str, message: &str, color: Color) -> El {
    text(message.to_owned())
        .key(key)
        .font(theme.ui_at(12.5, 400.0).lh(18.0))
        .color(color)
        .w_full()
        .wrap()
}

fn pill(theme: &Theme, label: &str, tint: Color) -> El {
    el().px(5.0)
        .h(15.0)
        .center()
        .radius(4.0)
        .fill(tint.alpha(if theme.dark { 0.18 } else { 0.12 }))
        .child(
            text(label.to_owned())
                .font(theme.ui_at(10.0, 600.0).lh(13.0))
                .color(tint)
                .nowrap(),
        )
}

fn card(theme: &Theme, key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .radius(8.0)
        .fill(theme.bg_primary)
        .border(1.0, theme.border)
}

fn status_line(theme: &Theme, key: &str, message: &str) -> El {
    row()
        .key(key)
        .role("status")
        .label(message)
        .w_full()
        .px(4.0)
        .py(8.0)
        .gap(8.0)
        .items_center()
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text(message.to_owned())
                .font(theme.ui_at(12.5, 400.0).lh(17.0))
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// A tinted message: an error with an optional fix, or a quiet confirmation.
fn banner(theme: &Theme, key: &str, message: &str, color: Color, action: Option<El>) -> El {
    let mut banner = col()
        .key(key)
        .role("alert")
        .label(message)
        .w_full()
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(7.0)
        .fill(color.alpha(if theme.dark { 0.12 } else { 0.08 }))
        .child(
            text(message.to_owned())
                .font(theme.ui_at(12.0, 500.0).lh(17.0))
                .color(color)
                .w_full()
                .wrap(),
        );
    if let Some(action) = action {
        banner = banner.child(action);
    }
    banner
}

fn sign_in_button(theme: &Theme, key: &str) -> El {
    widgets::button_at(theme, key, Label::SignIn.text(), Tier::Primary, 32.0)
        .w_full()
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_sign_in(tx))
}

/// The fix for rejected credentials: sign in again for ChatGPT, else the key in AI settings.
fn reconnect_button(theme: &Theme, state: &State, key: &str) -> El {
    let button = widgets::button_at(theme, key, Label::Reconnect.text(), Tier::Secondary, 28.0);
    if provider(state) == "chatgpt" {
        button.on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_sign_in(tx))
    } else {
        button.on_press_tx(open_ai_settings)
    }
}

fn settings_link(theme: &Theme) -> El {
    widgets::button(
        theme,
        "ai:open-settings",
        Label::OpenSettings.text(),
        Tier::Ghost,
    )
    .w_full()
    .on_press_tx(open_ai_settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_composer_grows_with_its_lines_up_to_a_limit() {
        assert_eq!(composer_height(""), COMPOSER_MIN_H);
        assert!(composer_height("one\ntwo\nthree") > COMPOSER_MIN_H);
        assert_eq!(composer_height(&"line\n".repeat(40)), COMPOSER_MAX_H);
    }

    #[test]
    fn the_study_style_cycles_through_every_mode() {
        let mut style = AiPedagogy::Standard;
        for _ in 0..4 {
            style = next_pedagogy(style);
        }
        assert_eq!(style, AiPedagogy::Standard);
        assert_eq!(next_pedagogy(AiPedagogy::Feynman), AiPedagogy::ExamCoach);
    }

    #[test]
    fn every_slot_table_covers_the_same_slots() {
        assert_eq!(TRACE_TOGGLES.len(), SLOTS);
        assert_eq!(APPLY.len(), SLOTS);
        assert_eq!(DISMISS.len(), SLOTS);
        assert_eq!(HINTS.len(), SLOTS);
        assert_eq!(GAP_CARDS.len(), SLOTS);
    }
}
