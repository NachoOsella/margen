//! The right sidebar's AI panel: one-click sign-in, the context bar, quick actions, flashcard
//! review, the chat and the composer.
//!
//! The panel only reads state. Every press calls a `State` method that dispatches to the worker
//! or edits the note through the editor, so nothing here blocks the frame.

use core_ai::QuickAction;
use rune::{Color, El, ScrollSpec, Tx, col, el, icon, row, spacer, text, text_input};

use super::shell::{Disclosure, Notice};
use super::strings::{self, Label};
use super::{AuthPhase, RequestPhase};
use crate::State;
use crate::icons;
use crate::theme::{self, Theme};
use crate::widgets::{self, Tier};

/// The whole panel. It fills the sidebar body: a scrolling middle and a composer pinned below.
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
    if !ai.signed_in() {
        return root.child(signed_out_card(theme, state));
    }
    if !state.settings.config.ai.enabled {
        return root.child(disabled_card(theme));
    }
    ready(theme, state, root)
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
        .child(spinner_dot(theme))
        .child(
            text(message.to_owned())
                .font(theme.ui_at(12.5, 400.0).lh(17.0))
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

fn spinner_dot(theme: &Theme) -> El {
    el().size(8.0, 8.0)
        .radius(4.0)
        .fill(theme.accent)
        .a11y_hidden()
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

fn settings_link(theme: &Theme) -> El {
    widgets::button(
        theme,
        "ai:open-settings",
        Label::OpenSettings.text(),
        Tier::Ghost,
    )
    .w_full()
    .on_press_tx(|state: &mut State, tx: &mut Tx| {
        state.open_settings(tx);
        state.select_page(crate::settings::Page::Ai, tx);
    })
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

fn ready(theme: &Theme, state: &State, root: El) -> El {
    let ai = &state.ai;
    let busy = ai.ui.is_busy();
    let disclosure = state.ai_disclosure();

    let label = model_label(state);
    let mut header = row()
        .key("ai:header")
        .w_full()
        .gap(4.0)
        .items_center()
        .child(
            row()
                .key("ai:model")
                .role("button")
                .label(format!("{}: {label}", Label::Model.text()))
                .help(Label::OpenSettings.text())
                .focusable(true)
                .press_on_return()
                .h(26.0)
                .px(6.0)
                .gap(6.0)
                .min_w(0.0)
                .shrink()
                .items_center()
                .radius(theme::CONTROL_RADIUS)
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .focus_border(theme.text_faint)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    state.open_settings(tx);
                    state.select_page(crate::settings::Page::Ai, tx);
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
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(theme.text_faint)),
        )
        .child(spacer());
    if !ai.ui.turns.is_empty() && !busy {
        header = header.child(
            widgets::icon_button(theme, "ai:clear", Label::ClearChat.text(), &icons::TRASH)
                .on_press(|state: &mut State| state.ai_clear_chat()),
        );
    }

    let mut top = col().w_full().gap(8.0).child(header);
    top = top.child(context_bar(theme, state, disclosure.as_ref()));
    top = top.child(quick_actions(theme, state, disclosure.is_some(), busy));
    if ai.ui.auth_phase == AuthPhase::Connecting {
        top = top.child(status_line(theme, "ai:status", Label::Refreshing.text()));
    }
    if let Some(error) = request_or_auth_error(state) {
        let action = strings::needs_reconnect(&error).then(|| {
            widgets::button(
                theme,
                "ai:reconnect",
                Label::Reconnect.text(),
                Tier::Secondary,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_sign_in(tx))
        });
        top = top.child(banner(
            theme,
            "ai:error",
            &strings::error(&error),
            theme.text_error,
            action,
        ));
    }
    match &ai.notice {
        Some(Notice::Info(message)) => {
            top = top.child(banner(theme, "ai:notice", message, theme.accent, None));
        }
        Some(Notice::Error(message)) => {
            top = top.child(banner(theme, "ai:notice", message, theme.text_error, None));
        }
        None => {}
    }

    let mut middle = col().w_full().gap(10.0).pb(4.0);
    if ai.ui.request_phase == RequestPhase::Streaming
        && ai.ui.turns.is_empty()
        && ai.ui.proposals.is_empty()
    {
        middle = middle.child(status_line(
            theme,
            "ai:generating",
            Label::Generating.text(),
        ));
    }
    if !ai.ui.proposals.is_empty() {
        middle = middle.child(proposals(theme, state));
    }
    if ai.ui.turns.is_empty() && ai.ui.proposals.is_empty() && !busy {
        middle = middle.child(paragraph(
            theme,
            "ai:empty",
            Label::EmptyChat.text(),
            theme.text_faint,
        ));
    }
    for (index, turn) in ai.ui.turns.iter().enumerate() {
        middle = middle.child(turn_view(theme, state, index, turn));
    }

    root.child(top)
        .child(
            col()
                .key("ai:scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(middle),
        )
        .child(composer(theme, state, disclosure.is_some()))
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

fn context_bar(theme: &Theme, state: &State, disclosure: Option<&Disclosure>) -> El {
    let include = state.ai.include_note_context;
    let mut info = col().grow(1.0).min_w(0.0).gap(1.0);
    match disclosure {
        Some(disclosure) => {
            let name = crate::vault::display_name(&disclosure.path, false);
            info = info
                .child(
                    text(name)
                        .font(theme.ui_at(12.5, 500.0).lh(17.0))
                        .color(theme.text_normal)
                        .w_full()
                        .truncate(),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_center()
                        .child(
                            text(strings::context_size(
                                disclosure.selection,
                                disclosure.chars,
                            ))
                            .key("ai:context-size")
                            .font(theme.ui_at(11.5, 400.0).lh(15.0))
                            .color(theme.text_muted)
                            .min_w(0.0)
                            .truncate(),
                        )
                        .child(if disclosure.truncated {
                            el().key("ai:context-truncated")
                                .px(5.0)
                                .h(15.0)
                                .center()
                                .radius(4.0)
                                .fill(theme.warning.alpha(0.15))
                                .child(
                                    text(Label::Truncated.text())
                                        .font(theme.ui_at(10.5, 500.0).lh(13.0))
                                        .color(theme.warning)
                                        .nowrap(),
                                )
                        } else {
                            el()
                        }),
                );
        }
        None => {
            let message = if include && state.active_path().is_none() {
                Label::NoNote.text()
            } else {
                Label::NoContext.text()
            };
            info = info.child(
                text(message)
                    .key("ai:context-size")
                    .font(theme.ui_at(12.0, 400.0).lh(16.0))
                    .color(theme.text_faint)
                    .w_full()
                    .wrap(),
            );
        }
    }
    let label = match disclosure {
        Some(disclosure) => format!(
            "{}: {}",
            crate::vault::display_name(&disclosure.path, false),
            strings::context_size(disclosure.selection, disclosure.chars)
        ),
        None => Label::NoContext.text().to_owned(),
    };
    row()
        .key("ai:context")
        .role("group")
        .label(label)
        .w_full()
        .gap(8.0)
        .px(10.0)
        .py(7.0)
        .items_center()
        .radius(8.0)
        .fill(theme.tint)
        .child(info)
        .child(crate::settings::controls::toggle(
            theme,
            "ai:context-toggle",
            Label::IncludeNote.text(),
            include,
            |state| state.ai.include_note_context = !state.ai.include_note_context,
        ))
}

fn quick_actions(theme: &Theme, state: &State, has_context: bool, busy: bool) -> El {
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
                    .label(Label::SuggestCards.text())
                    .help(Label::SuggestCards.text()),
                ),
        );
    if !has_context && !busy && state.ai.ui.turns.is_empty() {
        section = section.child(paragraph(
            theme,
            "ai:actions-hint",
            Label::NoteRequired.text(),
            theme.text_faint,
        ));
    }
    section
}

fn checkbox(theme: &Theme, key: &str, label: &str, checked: bool) -> El {
    el().key(key)
        .role("checkbox")
        .label(label)
        .checked(checked)
        .focusable(true)
        .press_on_return()
        .size(16.0, 16.0)
        .center()
        .radius(4.0)
        .fill(if checked {
            theme.accent
        } else {
            theme.input_bg
        })
        .border(
            1.0,
            if checked {
                theme.accent
            } else {
                theme.text_faint
            },
        )
        .focus_border(theme.text_normal)
        .child(if checked {
            icon(&icons::CHECK, 12.0).color(theme.on_accent)
        } else {
            el()
        })
}

fn proposals(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let selected = ai.ui.proposals.iter().filter(|p| p.selected).count();
    let mut list = col()
        .key("ai:proposals")
        .role("group")
        .label(Label::Proposals.text())
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .h(24.0)
                .gap(6.0)
                .items_center()
                .child(
                    text(Label::Proposals.text())
                        .font(theme.section_header())
                        .color(theme.text_muted)
                        .nowrap(),
                )
                .child(spacer())
                .child(widgets::count_pill(theme, ai.ui.proposals.len())),
        );
    for (index, proposal) in ai.ui.proposals.iter().enumerate() {
        let preview = proposal
            .card
            .to_study_markdown()
            .unwrap_or_else(|_| proposal.card.markdown.clone());
        let key = format!("ai:proposal:{index}");
        list = list.child(
            row()
                .key(key.clone())
                .w_full()
                .gap(8.0)
                .px(8.0)
                .py(7.0)
                .items_start()
                .radius(7.0)
                .fill(theme.bg_primary)
                .border(1.0, theme.border)
                .opacity(if proposal.selected { 1.0 } else { 0.6 })
                .child(
                    checkbox(
                        theme,
                        &format!("{key}:toggle"),
                        &strings::include_card(index),
                        proposal.selected,
                    )
                    .mt(1.0)
                    .on_press(move |state: &mut State| {
                        state.ai.ui.toggle_flashcard(index);
                    }),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            row().child(
                                el().px(5.0)
                                    .h(15.0)
                                    .center()
                                    .radius(4.0)
                                    .fill(theme.md.tag_bg)
                                    .child(
                                        text(strings::kind(proposal.card.kind))
                                            .font(theme.ui_at(10.5, 600.0).lh(13.0))
                                            .color(theme.md.tag)
                                            .nowrap(),
                                    ),
                            ),
                        )
                        .child(
                            text(preview)
                                .key(format!("{key}:preview"))
                                .font(theme.mono_at(12.0))
                                .color(theme.text_normal)
                                .w_full()
                                .wrap()
                                .selectable(true),
                        ),
                ),
        );
    }
    if state.ai_note_needs_tag() {
        let checked = ai.add_flashcards_tag;
        list = list.child(
            row()
                .key("ai:add-tag")
                .w_full()
                .gap(8.0)
                .px(2.0)
                .py(2.0)
                .items_start()
                .child(
                    checkbox(theme, "ai:add-tag:toggle", Label::AddTag.text(), checked)
                        .mt(1.0)
                        .on_press(|state: &mut State| {
                            state.ai.add_flashcards_tag = !state.ai.add_flashcards_tag;
                        }),
                )
                .child(
                    text(Label::AddTag.text())
                        .font(theme.ui_at(12.0, 400.0).lh(16.0))
                        .color(theme.text_muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    let mut insert = widgets::button_at(
        theme,
        "ai:insert-cards",
        &strings::insert_cards(selected),
        Tier::Primary,
        30.0,
    )
    .w_full();
    if selected > 0 {
        insert = insert.on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_insert_proposals(tx));
    } else {
        insert = insert.disabled(true).opacity(0.5);
    }
    list.child(insert).child(
        widgets::button_at(
            theme,
            "ai:dismiss",
            Label::Dismiss.text(),
            Tier::Ghost,
            28.0,
        )
        .w_full()
        .on_press(|state: &mut State| state.ai_dismiss_proposals()),
    )
}

fn turn_view(theme: &Theme, state: &State, index: usize, turn: &super::ChatTurn) -> El {
    let last = index + 1 == state.ai.ui.turns.len();
    let streaming = last && !turn.completed && state.ai.streaming();
    let prompt = col()
        .key(format!("ai:turn:{index}:prompt"))
        .w_full()
        .items_end()
        .child(
            text(turn.prompt.clone())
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
    let mut answer = col()
        .key(format!("ai:turn:{index}:answer"))
        .w_full()
        .gap(6.0)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(
                    icon(&icons::SPARKLE, 12.0)
                        .color(theme.accent)
                        .a11y_hidden(),
                )
                .child(
                    text(Label::ChatGpt.text())
                        .font(theme.ui_at(11.5, 600.0).lh(15.0))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        );
    if turn.response.is_empty() && streaming {
        answer = answer.child(status_line(
            theme,
            &format!("ai:turn:{index}:thinking"),
            Label::Thinking.text(),
        ));
    } else if !turn.response.is_empty() {
        answer = answer.child(
            text(turn.response.clone())
                .key(format!("ai:turn:{index}:response"))
                .font(theme.ui_at(13.0, 400.0).lh(19.0))
                .color(theme.text_normal)
                .w_full()
                .wrap()
                .selectable(true),
        );
    }
    if turn.completed && !turn.response.trim().is_empty() {
        answer = answer.child(
            row().w_full().child(
                widgets::ghost_button(
                    theme,
                    format!("ai:turn:{index}:insert"),
                    Label::InsertIntoNote.text(),
                )
                .on_press_tx(move |state: &mut State, tx: &mut Tx| state.ai_insert_turn(index, tx)),
            ),
        );
    }
    col()
        .key(format!("ai:turn:{index}"))
        .w_full()
        .gap(6.0)
        .child(prompt)
        .child(answer)
}

fn composer(theme: &Theme, state: &State, has_note: bool) -> El {
    let ai = &state.ai;
    let busy = ai.ui.is_busy();
    let placeholder = if has_note {
        Label::Placeholder.text()
    } else {
        Label::PlaceholderNoNote.text()
    };
    let field = text_input(&ai.prompt, theme.ui(400.0))
        .key("ai:prompt")
        .label(Label::Prompt.text())
        .placeholder(placeholder, theme.text_faint)
        .single_line()
        .h(theme::CONTROL_HEIGHT + 2.0)
        .grow(1.0)
        .min_w(0.0)
        .px(9.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .focus_border(theme.accent)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .on_edit(|state: &mut State| &mut state.ai.prompt)
        .on_submit(|state: &mut State, tx: &mut Tx| state.ai_send_prompt(tx));
    let button = if state.ai.streaming() {
        widgets::button_at(theme, "ai:stop", Label::Stop.text(), Tier::Secondary, 32.0)
            .on_press(|state: &mut State| state.ai_cancel())
    } else {
        let mut send =
            widgets::button_at(theme, "ai:send", Label::Send.text(), Tier::Primary, 32.0);
        if busy || ai.prompt.text.trim().is_empty() {
            send = send.disabled(true).opacity(0.5);
        } else {
            send = send.on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_send_prompt(tx));
        }
        send
    };
    row()
        .key("ai:composer")
        .w_full()
        .gap(6.0)
        .pt(6.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
        .child(field)
        .child(button)
}
