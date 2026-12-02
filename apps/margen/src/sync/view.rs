//! The sync panel: the connection state, the last sync, the local change count and one button.
//!
//! The panel paints from [`SyncUi`](super::SyncUi) only. Every action queues an effect that runs
//! on a task thread, so pressing Sync returns the frame immediately and the panel keeps
//! reporting the phase the machine is in.

use rune::{Color, El, ScrollSpec, Tx, col, el, icon, row, text};

use super::{Pending, Phase};
use crate::State;
use crate::icons;
use crate::settings::controls;
use crate::theme::{self, Theme};

/// The whole modal layer: the scrim and the dialog.
pub fn view(theme: &Theme, state: &State) -> El {
    col()
        .key("sync:overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(theme.scrim())
        .child(modal(theme, state))
}

fn modal(theme: &Theme, state: &State) -> El {
    col()
        .key("sync:panel")
        .role("dialog")
        .label("GitHub sync")
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            state.close_sync_panel(tx)
        })
        .w(theme::SYNC_WIDTH)
        .max_h(theme::SYNC_MAX_HEIGHT)
        .radius(theme::SYNC_RADIUS)
        .clip_rounded(theme::SYNC_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(header(theme, state))
        .child(body(theme, state))
        .child(close_button(theme))
}

fn header(theme: &Theme, state: &State) -> El {
    row()
        .key("sync:header")
        .w_full()
        .h(theme::SYNC_HEADER_HEIGHT)
        .px(theme::SYNC_PAD)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(icon(&icons::SYNC, 16.0).color(theme.text_muted))
        .child(
            text("GitHub sync")
                .font(theme.ui(600.0))
                .color(theme.text_normal),
        )
        .child(if state.sync_ui.phase == Phase::SignedOut {
            el().w(0.0).h(0.0)
        } else {
            text(state.sync_ui.phase.title())
                .key("sync:phase")
                .font(theme::palette_footer())
                .color(theme.text_faint)
                .ml(6.0)
        })
}

fn body(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let mut body = col()
        .key("sync:body")
        .w_full()
        .min_h(0.0)
        .px(theme::SYNC_PAD)
        .pt(16.0)
        .pb(theme::SYNC_PAD)
        .gap(12.0)
        .scroll(ScrollSpec::default());

    if let Some(error) = &ui.error {
        body = body.child(banner(theme, "sync:error", error, theme.warning));
    }

    match ui.phase {
        Phase::Awaiting | Phase::RequestingCode => body = body.child(device_flow(theme, state)),
        Phase::SignedOut => body = body.child(signed_out(theme, state)),
        _ => body = body.child(connected(theme, state)),
    }

    if !ui.copies.is_empty() {
        let mut copies = col().key("sync:copies").w_full().gap(2.0);
        copies = copies.child(
            text("Conflict copies kept")
                .font(theme::palette_footer())
                .color(theme.text_faint),
        );
        for (index, copy) in ui.copies.iter().take(4).enumerate() {
            copies = copies.child(
                text(copy.clone())
                    .key(format!("sync:copy:{index}"))
                    .font(theme::mono(11.5))
                    .color(theme.text_muted)
                    .w_full()
                    .wrap_anywhere(),
            );
        }
        body = body.child(copies);
    }

    body
}

fn signed_out(theme: &Theme, state: &State) -> El {
    let waiting = state.sync_ui.phase == Phase::RequestingCode;
    col()
        .key("sync:signed-out")
        .w_full()
        .gap(12.0)
        .child(
            text("Connect this vault to a GitHub repository to sync it across devices.")
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
        .child(target_fields(theme, state))
        .child(row().w_full().child(primary(
            theme,
            "Sign in with GitHub",
            !waiting,
            |state: &mut State, _: &mut Tx| state.sign_in_github(),
        )))
        .child(if waiting {
            text("Requesting a code from GitHub")
                .font(theme::palette_footer())
                .color(theme.text_faint)
        } else {
            el().h(0.0)
        })
}

fn device_flow(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let code = ui.user_code.clone().unwrap_or_default();
    let url = ui.verification_uri.clone().unwrap_or_default();
    let mut card = col()
        .key("sync:device")
        .w_full()
        .gap(10.0)
        .padding(16.0)
        .radius(theme::SYNC_RADIUS)
        .fill(theme.code_bg)
        .border(1.0, theme.border);
    if code.is_empty() {
        card = card.child(
            text("Waiting for a code from GitHub")
                .font(theme.ui(400.0))
                .color(theme.text_muted),
        );
    } else {
        card = card
            .child(
                text("Enter this code at GitHub")
                    .font(theme::palette_footer())
                    .color(theme.text_faint),
            )
            .child(
                text(code)
                    .key("sync:code")
                    .font(theme::mono(theme::SYNC_CODE_SIZE).tracking(2.0))
                    .color(theme.text_normal),
            )
            .child(
                text(url.clone())
                    .key("sync:url")
                    .font(theme::mono(12.0))
                    .color(theme.accent),
            )
            .child(
                secondary(
                    theme,
                    "Open the GitHub page",
                    true,
                    move |_: &mut State, tx: &mut Tx| {
                        let _ = tx.open_url(&url);
                    },
                )
                .key("sync:open-page"),
            )
            .child(
                text("The panel continues by itself once GitHub confirms the code.")
                    .font(theme::palette_footer())
                    .color(theme.text_faint)
                    .w_full()
                    .wrap(),
            );
    }
    card.child(
        secondary(theme, "Cancel", true, |state: &mut State, _: &mut Tx| {
            for effect in state.sync_ui.cancel_sign_in() {
                state.run_sync_effect(effect);
            }
        })
        .key("sync:cancel")
        .autofocus(),
    )
}

fn connected(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let running = ui.phase == Phase::Running;
    let mut body = col().key("sync:connected").w_full().gap(10.0);

    body = body.child(info_row(
        theme,
        "sync:account",
        "Account",
        match ui.login() {
            Some(login) => format!("Signed in as {login}"),
            None => "Signed in".to_owned(),
        },
    ));
    body = body.child(info_row(
        theme,
        "sync:last",
        "Last sync",
        match ui.last_synced_at() {
            Some(then) => super::engine::relative_time(then, ui.now),
            None => "never".to_owned(),
        },
    ));
    body = body.child(info_row(
        theme,
        "sync:pending",
        "Local changes",
        match &ui.pending {
            Pending::Known(changes) if changes.total() == 0 => "None".to_owned(),
            pending => pending.describe(),
        },
    ));
    if let Some(notice) = &ui.notice {
        body = body.child(info_row(theme, "sync:notice", "Result", notice.clone()));
    }
    body = body.child(target_fields(theme, state));
    if let Some(repository) = &ui.public_repository {
        body = body.child(
            secondary(
                theme,
                &format!("Upload to public {repository} anyway"),
                !running,
                |state: &mut State, _: &mut Tx| {
                    for effect in state.sync_ui.confirm_public() {
                        state.run_sync_effect(effect);
                    }
                },
            )
            .key("sync:confirm-public"),
        );
    }
    body = body.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(primary(
                theme,
                if running { "Syncing" } else { "Sync now" },
                !running && ui.is_linked(),
                |state: &mut State, tx: &mut Tx| state.sync_now(tx),
            ))
            .child(secondary(
                theme,
                "Sign out",
                !running,
                |state: &mut State, _| {
                    state.sign_out_github();
                },
            )),
    );
    body
}

fn target_fields(theme: &Theme, state: &State) -> El {
    let editable = state.sync_ui.phase != Phase::Running;
    col()
        .key("sync:target")
        .w_full()
        .gap(8.0)
        .child(field_row(
            theme,
            "Repository",
            controls::text_field(
                theme,
                "sync:repository",
                "Repository",
                &state.sync_ui.repository_field,
                "owner/name",
                editable,
                |state| &mut state.sync_ui.repository_field,
                |state| state.save_sync_target(),
            ),
        ))
        .child(field_row(
            theme,
            "Branch",
            controls::text_field(
                theme,
                "sync:branch",
                "Branch",
                &state.sync_ui.branch_field,
                "main",
                editable,
                |state| &mut state.sync_ui.branch_field,
                |state| state.save_sync_target(),
            ),
        ))
}

fn field_row(theme: &Theme, label: &str, control: El) -> El {
    row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w(theme::SYNC_LABEL_WIDTH),
        )
        .child(control.grow(1.0))
}

fn info_row(theme: &Theme, key: &str, label: &str, value: String) -> El {
    row()
        .key(key)
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .w(theme::SYNC_LABEL_WIDTH),
        )
        .child(
            text(value)
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .grow(1.0)
                .wrap(),
        )
}

fn banner(theme: &Theme, key: &str, message: &str, color: Color) -> El {
    row()
        .key(key)
        .w_full()
        .padding(10.0)
        .radius(4.0)
        .fill(theme.code_bg)
        .items_start()
        .child(
            text(message.to_owned())
                .font(theme::palette_meta())
                .color(color)
                .w_full()
                .wrap(),
        )
}

fn primary(
    theme: &Theme,
    label: &str,
    enabled: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = row()
        .key("sync:primary")
        .role("button")
        .label(label.to_owned())
        .h(theme::SYNC_BUTTON_HEIGHT)
        .px(14.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(if enabled { theme.accent } else { theme.border })
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(if enabled {
                    theme.on_accent
                } else {
                    theme.text_muted
                }),
        );
    if enabled {
        button = button
            .focusable(true)
            .press_on_return()
            .autofocus()
            .hover_fill(theme.accent_hover)
            .press_fill(theme.accent_press)
            .press_scale(0.97)
            .on_press_tx(press);
    } else {
        button = button.disabled(true);
    }
    button
}

fn secondary(
    theme: &Theme,
    label: &str,
    enabled: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = row()
        .role("button")
        .label(label.to_owned())
        .h(theme::SYNC_BUTTON_HEIGHT)
        .px(12.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .border(1.0, theme.border)
        .fill(theme.control_bg)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(if enabled {
                    theme.text_normal
                } else {
                    theme.text_faint
                }),
        );
    if enabled {
        button = button
            .focusable(true)
            .press_on_return()
            .hover_fill(theme.control_hover)
            .hover_border(theme.text_faint)
            .press_fill(theme.control_press)
            .press_scale(0.97)
            .on_press_tx(press);
    } else {
        button = button.disabled(true);
    }
    button
}

fn close_button(theme: &Theme) -> El {
    el().key("sync:close")
        .role("button")
        .label("Close the sync panel")
        .focusable(true)
        .press_on_return()
        .pin(None, Some(12.0), Some(12.0), None)
        .size(26.0, 26.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(rune::Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.92)
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_sync_panel(tx))
        .child(icon(&icons::CLOSE, 16.0).color(theme.text_muted))
}
