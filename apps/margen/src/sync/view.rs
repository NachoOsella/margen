//! The sync panel: the connection state, the last sync, the local change count, the pairing
//! scope, the branch action and the note's version history.
//!
//! The panel paints from [`SyncUi`](super::SyncUi) only. Every action queues an effect that runs
//! on a task thread, so pressing Sync returns the frame immediately and the panel keeps
//! reporting the phase the machine is in.

use std::path::PathBuf;

use core_sync::DiffLine;
use rune::{Color, Cursor, El, ScrollSpec, Shape, Tx, col, el, icon, row, text};

use super::history::restore_blocker;
use super::strings::{self, Label, label};
use super::{ConflictChoice, OAuthFailure, OAuthPhase, Pending, Phase, Scope};
use crate::State;
use crate::icons;
use crate::settings::controls;
use crate::theme::{self, Theme};
use crate::widgets;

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
        .label(title(state))
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            state.close_sync_panel(tx)
        })
        .w(theme::SYNC_WIDTH)
        .max_h(theme::SYNC_MAX_HEIGHT)
        .radius(theme::SYNC_RADIUS)
        .clip_rounded(theme::SYNC_RADIUS)
        .fill(theme.bg_elevated)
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
        .child(icon(&icons::SYNC, 16.0).color(theme.accent))
        .child(
            text(title(state))
                .font(theme.ui_at(theme.ui_size + 1.0, 600.0))
                .color(theme.text_normal),
        )
        .child(
            if state.sync_ui.phase == Phase::SignedOut
                || state.sync_ui.phase.is_waiting()
                || state.sync_ui.history.open
                || state.sync_ui.pairing.open
            {
                el().w(0.0).h(0.0)
            } else if state.sync_ui.credential.uses_keyring()
                && (state.sync_ui.oauth.phase == OAuthPhase::NeedsReconnect
                    || state.sync_ui.oauth.reconnect_required)
            {
                phase_pill(theme, Label::Reconnect.text(), theme.warning)
            } else {
                phase(theme, state.sync_ui.phase)
            },
        )
}

/// The dialog's title: the view on top names itself, and the connection is the default.
fn title(state: &State) -> &'static str {
    if state.sync_ui.pairing.open {
        strings::label(Label::PairTitle)
    } else if state.sync_ui.history.open {
        strings::label(Label::NoteHistory)
    } else {
        label(Label::Title)
    }
}

/// The machine's phase beside the title: a small dot in the phase's color and its name.
fn phase(theme: &Theme, phase: Phase) -> El {
    let ink = match phase {
        Phase::Idle | Phase::Running => theme.accent,
        Phase::Failed => theme.warning,
        _ => theme.text_faint,
    };
    phase_pill(theme, phase.title(), ink)
}

fn phase_pill(theme: &Theme, title: &str, ink: Color) -> El {
    let title = title.to_owned();
    row()
        .key("sync:phase")
        .role("status")
        .label(title.clone())
        .gap(6.0)
        .ml(4.0)
        .items_center()
        .child(el().size(6.0, 6.0).radius(3.0).fill(ink).a11y_hidden())
        .child(
            text(title)
                .font(theme.ui_small(400.0))
                .color(theme.text_muted)
                .nowrap(),
        )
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

    if ui.history.open {
        return body.child(history_view(theme, state));
    }
    if ui.conflict.open {
        return body.child(conflict_view(theme, state));
    }
    if ui.pairing.open {
        return body.child(pairing_view(theme, state));
    }
    if let Some(flow) = oauth_flow(theme, state) {
        return body.child(flow);
    }

    if ui.root().is_none() {
        if state.loading {
            return body.child(muted(theme, "sync:opening-vault", Label::OpeningVault));
        }
        if let Some(error) = &state.error {
            body =
                body.child(banner(theme, "sync:vault-error", error, theme.warning).role("alert"));
        }
        return body
            .child(muted(theme, "sync:no-vault", Label::NeedsVault))
            .child(
                row()
                    .gap(8.0)
                    .items_center()
                    .flex_wrap()
                    .child(primary(
                        theme,
                        crate::i18n::t(crate::i18n::Msg::OpenVault),
                        true,
                        |state, tx| state.open_vault_switcher(tx),
                    ))
                    .child(open_from_github_button(theme)),
            )
            .child(muted(
                theme,
                "sync:oauth:open-from-github-help",
                Label::OAuthOpenFromGitHubHelp,
            ));
    }

    if let Some(error) = &ui.error {
        body = body.child(banner(theme, "sync:error", error, theme.warning).role("alert"));
        if let Some(hint) = failure_hint(ui, error) {
            body = body.child(muted(theme, "sync:error-next", hint));
        }
    }

    if ui.phase == Phase::SignedOut
        && let Some(notice) = &ui.notice
    {
        body = body.child(
            banner(theme, "sync:signed-out-notice", notice, theme.text_normal).role("status"),
        );
    }
    let section = match ui.phase {
        Phase::Awaiting | Phase::RequestingCode => device_flow(theme, state),
        Phase::LoadingLink | Phase::Saving => banner(
            theme,
            "sync:connection-wait",
            ui.phase.title(),
            theme.text_normal,
        )
        .role("status"),
        Phase::SignedOut => signed_out(theme, state),
        _ => connected(theme, state),
    };
    body.child(section)
}

fn failure_hint(ui: &super::SyncUi, error: &str) -> Option<Label> {
    let detail = error.strip_prefix("GitHub: ").unwrap_or(error);
    if ui.offline || detail.starts_with("GitHub request failed:") {
        Some(Label::RetryGitHub)
    } else if ui.retry_count > 0 {
        Some(Label::RetryLater)
    } else if detail.starts_with("GitHub rejected the token:") {
        Some(if ui.phase == Phase::SignedOut {
            Label::RetryAuthorization
        } else {
            Label::ReplaceToken
        })
    } else if [
        "GitHub found nothing:",
        "GitHub denied access:",
        "the account cannot push",
    ]
    .iter()
    .any(|prefix| detail.starts_with(prefix))
    {
        Some(Label::CheckAccess)
    } else if detail.contains("has no branch") || detail.contains("its default branch is") {
        Some(Label::ChooseBranch)
    } else if ui.phase == Phase::SignedOut && detail.starts_with("device flow failed:") {
        Some(Label::RetryAuthorization)
    } else {
        None
    }
}

fn heading(theme: &Theme, label: Label) -> El {
    text(label.text())
        .font(theme.ui(600.0))
        .color(theme.text_normal)
        .wrap()
}

fn link_button(theme: &Theme, key: &str, label: Label, url: &'static str) -> El {
    secondary(theme, label.text(), true, move |state, tx| {
        state.open_sync_url(url, tx)
    })
    .key(key)
}

fn signed_out(theme: &Theme, state: &State) -> El {
    let fallback_open = state.sync_ui.oauth.show_pat_fallback;
    let mut view = col()
        .key("sync:signed-out")
        .w_full()
        .gap(12.0)
        .child(oauth_card(theme))
        .child(disclosure(
            theme,
            "sync:pat-toggle",
            if fallback_open {
                Label::OAuthFallbackHide
            } else {
                Label::OAuthFallbackShow
            },
            fallback_open,
            |state, tx| {
                let oauth = &mut state.sync_ui.oauth;
                oauth.show_pat_fallback = !oauth.show_pat_fallback;
                if oauth.show_pat_fallback {
                    tx.focus("sync:repository", true);
                }
            },
        ));
    if fallback_open {
        view = view.child(legacy_sign_in(theme, state));
    }
    view
}

/// The recommended path: one browser sign-in, then a repository picked from a list.
fn oauth_card(theme: &Theme) -> El {
    card(theme, "sync:oauth:card")
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(icon(&icons::SYNC, 14.0).color(theme.accent).a11y_hidden())
                .child(heading(theme, Label::OAuthSignIn)),
        )
        .child(muted(theme, "sync:oauth:help", Label::OAuthSignInHelp))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .flex_wrap()
                .child(
                    primary(theme, Label::OAuthSignIn.text(), true, |state, tx| {
                        state.sync_oauth_open_consent();
                        tx.focus("sync:oauth:continue", true);
                    })
                    .key("sync:oauth:start"),
                )
                .child(open_from_github_button(theme)),
        )
}

fn open_from_github_button(theme: &Theme) -> El {
    secondary(
        theme,
        Label::OAuthOpenFromGitHub.text(),
        true,
        |state, tx| {
            state.sync_oauth_start_open_from_github();
            tx.focus("sync:oauth:continue", true);
        },
    )
    .key("sync:oauth:open-from-github")
}

/// The fine-grained token and device code paths, for a strict single-repository grant.
fn legacy_sign_in(theme: &Theme, state: &State) -> El {
    let (client_id, github_app) = super::client_id();
    let bundled = client_id == super::BUNDLED_APP_CLIENT_ID;
    let mut auth = col()
        .key("sync:authorize")
        .w_full()
        .gap(8.0)
        .child(heading(theme, Label::Authorize))
        .child(muted(
            theme,
            "sync:authorize-help",
            match (github_app, bundled) {
                (true, true) => Label::InstallHelp,
                (true, false) => Label::CustomInstallHelp,
                (false, _) => Label::OAuthHelp,
            },
        ));
    if github_app && bundled {
        auth = auth.child(row().child(link_button(
            theme,
            "sync:install",
            Label::InstallApp,
            super::INSTALL_PAGE,
        )));
    }
    col()
        .key("sync:fallback")
        .w_full()
        .gap(12.0)
        .child(muted(theme, "sync:fallback-help", Label::OAuthFallbackHelp))
        .child(
            col()
                .key("sync:choose-repository")
                .w_full()
                .gap(8.0)
                .child(heading(theme, Label::ChooseRepo))
                .child(muted(theme, "sync:repo-help", Label::RepoHelp))
                .child(row().child(link_button(
                    theme,
                    "sync:new-repo",
                    Label::NewRepo,
                    super::NEW_REPO_PAGE,
                )))
                .child(target_fields(theme, state)),
        )
        .child(
            auth.child(
                row().child(
                    secondary(theme, Label::GetCode.text(), true, |state, tx| {
                        state.sign_in_github();
                        if state.sync_ui.phase == Phase::RequestingCode {
                            tx.focus("sync:cancel", true);
                        }
                    })
                    .key("sync:get-code"),
                ),
            ),
        )
        .child(or_rule(theme))
        .child(
            col()
                .key("sync:token")
                .w_full()
                .gap(8.0)
                .child(muted(theme, "sync:token-help", Label::TokenHelp))
                .child(row().child(link_button(
                    theme,
                    "sync:new-token",
                    Label::CreateToken,
                    super::NEW_TOKEN_PAGE,
                )))
                .child(pat_row(theme, state, true)),
        )
}

/// A hairline with "or" at its middle, between two ways to sign in.
fn or_rule(theme: &Theme) -> El {
    let line = || el().h(1.0).grow(1.0).fill(theme.border).a11y_hidden();
    row()
        .w_full()
        .gap(10.0)
        .my(2.0)
        .items_center()
        .child(line())
        .child(
            text(strings::label(Label::Or))
                .font(theme.palette_footer())
                .color(theme.text_faint),
        )
        .child(line())
}

/// Sign-in with a pasted personal access token. The field is secure, so the token is never
/// drawn, and it is cleared as soon as it is submitted.
fn pat_row(theme: &Theme, state: &State, enabled: bool) -> El {
    let mut submit = widgets::button(
        theme,
        "sync:pat-submit",
        strings::label(Label::PatButton),
        widgets::Tier::Secondary,
    )
    .h(controls::field_height(theme))
    .cursor(Cursor::Pointer);
    if enabled {
        submit = submit.on_press_tx(|state: &mut State, _: &mut Tx| state.submit_github_pat());
    } else {
        submit = submit.disabled(true);
    }
    row()
        .key("sync:pat")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            controls::text_field(
                theme,
                "sync:pat-field",
                strings::label(Label::PatInput),
                &state.sync_ui.pat_field,
                strings::label(Label::PatInput),
                enabled,
                |state| &mut state.sync_ui.pat_field,
                State::submit_github_pat,
            )
            .grow(1.0)
            .min_w(0.0),
        )
        .child(submit)
}

fn device_flow(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let mut card = col()
        .key("sync:device")
        .w_full()
        .gap(10.0)
        .padding(16.0)
        .radius(theme::SYNC_RADIUS)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .child(heading(
            theme,
            if ui.phase == Phase::Awaiting {
                Label::WaitingAuthorization
            } else {
                Label::ContactingGitHub
            },
        ));
    let mut actions = row().gap(8.0).items_center().flex_wrap();
    if let Some(code) = &ui.user_code {
        card = card
            .child(info_row(
                theme,
                "sync:device-repository",
                Label::Repository.text(),
                ui.repository().to_owned(),
            ))
            .child(muted(theme, "sync:enter-code", Label::EnterCode))
            .child(
                text(code.clone())
                    .key("sync:code")
                    .font(theme.mono_at(theme::SYNC_CODE_SIZE).tracking(2.0))
                    .color(theme.text_normal),
            )
            .child(muted(theme, "sync:auto-continue", Label::AutoContinue));
        actions = actions
            .child(link_button(
                theme,
                "sync:open-page",
                Label::OpenCodePage,
                super::DEVICE_PAGE,
            ))
            .child(
                secondary(
                    theme,
                    if ui.code_copied {
                        Label::CodeCopied
                    } else {
                        Label::CopyCode
                    }
                    .text(),
                    true,
                    |state, tx| {
                        state.copy_device_code(tx);
                    },
                )
                .key("sync:copy-code"),
            );
    } else {
        card =
            card.child(muted(theme, "sync:requesting-code", Label::RequestingCode).role("status"));
    }
    card.child(
        actions.child(
            secondary(theme, Label::Cancel.text(), true, |state, tx| {
                state.sync_ui.cancel_sign_in();
                state.focus_sync_panel(tx);
            })
            .key("sync:cancel")
            .autofocus(),
        ),
    )
}

fn connected(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let running = ui.phase == Phase::Running;
    let oauth_link = ui.credential.uses_keyring();
    let reconnect =
        oauth_link && (ui.oauth.phase == OAuthPhase::NeedsReconnect || ui.oauth.reconnect_required);
    let mut body = col().key("sync:connected").w_full().gap(10.0);
    if reconnect {
        body = body.child(reconnect_banner(theme));
    }
    if running {
        body = body
            .child(
                banner(
                    theme,
                    "sync:progress",
                    &strings::progress(ui.progress),
                    theme.accent,
                )
                .role("status"),
            )
            .child(muted(theme, "sync:background", Label::CanKeepWorking));
    }

    body = body.child(info_row(
        theme,
        "sync:account",
        Label::Account.text(),
        match ui.login() {
            Some(login) if oauth_link => strings::fill(Label::SignedInHandle, login),
            Some(login) => strings::fill(Label::SignedInAs, login),
            None => Label::SignedIn.text().to_owned(),
        },
    ));
    if oauth_link {
        body = body
            .child(info_row(
                theme,
                "sync:oauth:repository",
                Label::Repository.text(),
                strings::fill(Label::PrivateRepoName, ui.repository()),
            ))
            .child(info_row(
                theme,
                "sync:oauth:branch-info",
                Label::Branch.text(),
                ui.branch().to_owned(),
            ))
            .child(keyring_note(theme));
    }
    body = body.child(info_row(
        theme,
        "sync:last",
        Label::LastSync.text(),
        match ui.last_synced_at() {
            Some(then) => strings::relative_time(then, ui.now),
            None => Label::Never.text().to_owned(),
        },
    ));
    if !running && let Some(summary) = &ui.last_summary {
        body = body.child(info_row(
            theme,
            "sync:result",
            Label::Result.text(),
            strings::summary(summary),
        ));
    }
    body = body.child(info_row(
        theme,
        "sync:pending",
        Label::LocalChanges.text(),
        strings::pending(&ui.pending),
    ));
    if let Some(notice) = &ui.notice {
        body = body.child(info_row(
            theme,
            "sync:notice",
            Label::Result.text(),
            notice.clone(),
        ));
    }
    if !running && !reconnect && ui.is_linked() {
        if ui.last_synced_at().is_none() && ui.error.is_none() {
            body = body.child(muted(theme, "sync:first-sync", Label::FirstSync));
        } else if matches!(&ui.pending, Pending::Known(changes) if changes.total() > 0) {
            body = body.child(muted(theme, "sync:pending-next", Label::PendingNext));
        }
    }
    if let Some(repository) = &ui.public_repository {
        body = body.child(
            row().child(
                secondary(
                    theme,
                    &strings::fill(Label::ConfirmPublic, repository),
                    !running,
                    |state, _| {
                        for effect in state.sync_ui.confirm_public() {
                            state.run_sync_effect(effect);
                        }
                    },
                )
                .key("sync:confirm-public"),
            ),
        );
    }
    body = body.child(
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(primary(
                theme,
                if running {
                    Label::Syncing
                } else if ui.phase == Phase::Failed {
                    Label::RetrySync
                } else {
                    Label::SyncNow
                }
                .text(),
                !running && !reconnect && ui.is_linked() && ui.public_repository.is_none(),
                |state, tx| state.sync_now(tx),
            ))
            .child(
                secondary(theme, Label::SignOut.text(), !running, |state, _| {
                    state.sign_out_github()
                })
                .key("sync:sign-out"),
            ),
    );
    body = body.child(
        row()
            .key("sync:auto")
            .w_full()
            .gap(12.0)
            .items_center()
            .child(
                text(strings::label(Label::AutoSync))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .grow(1.0),
            )
            .child(controls::toggle(
                theme,
                "sync:auto-sync",
                strings::label(Label::AutoSync),
                ui.auto_sync,
                |state| state.set_auto_sync(!state.sync_ui.auto_sync),
            )),
    );
    if !running {
        body = body.child(sync_details(theme, state));
    }
    if oauth_link {
        body = body.child(oauth_link_actions(theme, state));
    } else {
        body = body.child(target_fields(theme, state));
        body = body.child(scope_row(theme, state));
        if let Some(action) = branch_action(theme, state) {
            body = body.child(action);
        }
    }
    if ui.is_linked() {
        let mut actions = row().key("sync:actions").w_full().gap(8.0).items_center();
        if state.active_path().is_some() {
            actions = actions.child(
                widgets::button(
                    theme,
                    "sync:history",
                    strings::label(Label::History),
                    widgets::Tier::Secondary,
                )
                .cursor(Cursor::Pointer)
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_note_history(tx)),
            );
        }
        if oauth_link {
            // A repo-scoped OAuth token never travels by QR code; the web app signs in itself.
            return body.child(actions).child(muted(
                theme,
                "sync:oauth:pair-note",
                Label::OAuthPairNote,
            ));
        }
        let mut pair = widgets::button(
            theme,
            "sync:pair-browser",
            strings::label(Label::PairBrowser),
            widgets::Tier::Secondary,
        )
        .cursor(Cursor::Pointer);
        if ui.can_pair_browser() {
            pair = pair.on_press_tx(|state: &mut State, tx: &mut Tx| {
                if state.sync_ui.open_pairing() {
                    tx.focus("sync:pair-back", true);
                }
            });
        } else {
            pair = pair.disabled(true);
        }
        body = body.child(actions.child(pair));
    }
    body
}

fn sync_details(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let mut details = col().w_full().gap(8.0);
    if !ui.copies.is_empty() {
        let mut copies = col()
            .key("sync:copies")
            .w_full()
            .gap(4.0)
            .child(heading(theme, Label::ConflictCopies))
            .child(muted(theme, "sync:conflict-next", Label::ConflictNext));
        for (index, copy) in ui.copies.iter().enumerate() {
            copies = copies.child(copy_row(theme, index, copy));
        }
        details = details.child(copies);
    }
    if let Some(summary) = &ui.last_summary
        && !summary.warnings.is_empty()
    {
        let mut warnings = col()
            .key("sync:warnings")
            .w_full()
            .gap(4.0)
            .child(heading(theme, Label::SyncNotes));
        for (index, warning) in summary.warnings.iter().enumerate() {
            warnings = warnings.child(banner(
                theme,
                &format!("sync:warning:{index}"),
                &ui.redact(strings::warning(warning)),
                theme.text_muted,
            ));
        }
        details = details.child(warnings);
    }
    details
}

fn target_fields(theme: &Theme, state: &State) -> El {
    let editable = state.sync_ui.phase != Phase::Running;
    col()
        .key("sync:target")
        .w_full()
        .gap(8.0)
        .child(field_row(
            theme,
            Label::Repository.text(),
            controls::text_field(
                theme,
                "sync:repository",
                Label::Repository.text(),
                &state.sync_ui.repository_field,
                Label::RepoFormat.text(),
                editable,
                |state| &mut state.sync_ui.repository_field,
                |state| state.save_sync_target(),
            ),
        ))
        .child(field_row(
            theme,
            Label::Branch.text(),
            controls::text_field(
                theme,
                "sync:branch",
                Label::Branch.text(),
                &state.sync_ui.branch_field,
                "main",
                editable,
                |state| &mut state.sync_ui.branch_field,
                |state| state.save_sync_target(),
            ),
        ))
}

/// The pairing-scope check: a dot, its label, and the reason when the token is not safe to pair.
fn scope_row(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let (ink, message) = match &ui.scope {
        Scope::Unknown => (
            theme.text_faint,
            match &ui.scope_error {
                Some(detail) => strings::scope_failure(detail),
                None => strings::label(Label::ScopeUnknown).to_owned(),
            },
        ),
        Scope::Checking => (
            theme.text_faint,
            strings::label(Label::ScopeChecking).to_owned(),
        ),
        Scope::Checked(report) => (
            if report.is_safe() {
                theme.accent
            } else {
                theme.warning
            },
            strings::scope(report),
        ),
    };
    row()
        .key("sync:scope")
        .w_full()
        .gap(theme::SYNC_LABEL_GAP)
        .items_start()
        .child(
            text(strings::label(Label::ScopeTitle))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .w(theme::SYNC_LABEL_WIDTH)
                .wrap(),
        )
        .child(
            row()
                .grow(1.0)
                .gap(8.0)
                .items_start()
                .child(el().size(8.0, 8.0).radius(4.0).fill(ink).mt(5.0))
                .child(
                    text(message)
                        .font(theme.palette_meta())
                        .color(ink)
                        .grow(1.0)
                        .wrap(),
                ),
        )
}

/// The branch-creation action, when the typed branch differs from the stored one.
fn branch_action(theme: &Theme, state: &State) -> Option<El> {
    let ui = &state.sync_ui;
    let branch = ui.branch_field.text.trim();
    if !ui.is_linked() || ui.phase == Phase::Running || branch.is_empty() || branch == ui.branch() {
        return None;
    }
    let label = if ui.creating_branch {
        strings::creating_branch(branch)
    } else {
        strings::create_branch(branch)
    };
    let mut button = widgets::button(
        theme,
        "sync:create-branch",
        &label,
        widgets::Tier::Secondary,
    )
    .cursor(Cursor::Pointer);
    if ui.can_create_branch() {
        button = button.on_press_tx(|state: &mut State, _: &mut Tx| state.create_sync_branch());
    } else {
        button = button.disabled(true);
    }
    Some(row().w_full().child(button))
}

/// One kept conflict copy; pressing it opens the copy beside the note it came from.
fn copy_row(theme: &Theme, index: usize, copy: &str) -> El {
    let path = copy.to_owned();
    row()
        .key(format!("sync:copy:{index}"))
        .role("button")
        .label(strings::fill(Label::ReviewConflict, copy))
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .w_full()
        .px(8.0)
        .py(5.0)
        .mx(-8.0)
        .gap(8.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.99)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.inspect_sync_conflict(path.clone());
            tx.focus("sync:conflict-back", true);
        })
        .child(
            text(copy.to_owned())
                .font(theme.mono_at(11.5))
                .color(theme.text_muted)
                .group_color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .child(
            icon(&icons::CHEVRON_RIGHT, 12.0)
                .color(theme.text_faint)
                .group_color(theme.text_muted),
        )
}

/// One conflict copy against the note it came from: the line diff and the two ways to settle it.
fn conflict_view(theme: &Theme, state: &State) -> El {
    let conflict = &state.sync_ui.conflict;
    let mut view = col().key("sync:conflict").w_full().gap(10.0);
    view = view.child(
        row()
            .key("sync:conflict-bar")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                widgets::button(
                    theme,
                    "sync:conflict-back",
                    strings::label(Label::Back),
                    widgets::Tier::Ghost,
                )
                .cursor(Cursor::Pointer)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    let index = state
                        .sync_ui
                        .copies
                        .iter()
                        .position(|copy| copy == &state.sync_ui.conflict.copy_path);
                    state.close_sync_conflict();
                    if let Some(index) = index {
                        tx.focus(format!("sync:copy:{index}"), true);
                    }
                }),
            )
            .child(
                text(conflict.copy_path.clone())
                    .key("sync:conflict-path")
                    .font(theme.mono_at(11.5))
                    .color(theme.text_muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap_anywhere(),
            ),
    );
    if let Some(error) = &conflict.error {
        view = view.child(banner(theme, "sync:conflict-error", error, theme.warning));
    }
    if let Some(notice) = &conflict.notice {
        view = view.child(
            text(notice.clone())
                .key("sync:conflict-notice")
                .font(theme.palette_meta())
                .color(theme.accent)
                .w_full()
                .wrap(),
        );
    }
    if conflict.loading {
        return view.child(muted(
            theme,
            "sync:conflict-loading",
            Label::ConflictLoading,
        ));
    }
    if !conflict.diff.is_empty() {
        let mut diff = col().key("sync:conflict-diff").w_full().gap(2.0).child(
            text(strings::label(Label::ConflictDiff))
                .font(theme.palette_footer())
                .color(theme.text_faint)
                .mb(2.0),
        );
        for (index, line) in conflict.diff.iter().enumerate() {
            diff = diff.child(diff_line(theme, line, 0, index));
        }
        view = view.child(diff);
    }
    let ready = !state.sync_ui.phase.is_running()
        && !conflict.resolving
        && conflict.error.is_none()
        && !conflict.original_path.is_empty();
    view = view.child(muted(theme, "sync:conflict-trash", Label::ConflictTrash));
    let choice = |key: &str, label: Label, choice: ConflictChoice| {
        let button = widgets::button(theme, key, strings::label(label), widgets::Tier::Secondary)
            .cursor(Cursor::Pointer);
        if ready {
            button.on_press_tx(move |state: &mut State, _: &mut Tx| {
                state.resolve_sync_conflict(choice)
            })
        } else {
            button.disabled(true)
        }
    };
    view.child(
        row()
            .key("sync:conflict-actions")
            .w_full()
            .gap(8.0)
            .mt(4.0)
            .items_center()
            .child(choice(
                "sync:conflict-keep",
                Label::KeepCurrent,
                ConflictChoice::KeepOriginal,
            ))
            .child(choice(
                "sync:conflict-use-copy",
                Label::UseCopy,
                ConflictChoice::KeepConflictCopy,
            )),
    )
}

/// The pairing view: the address Margen Web opens, the QR code, and the target it carries.
///
/// The code is built from the stored credential on every paint and never kept: the matrix holds
/// modules, not the link, and the caption names only the repository and branch.
fn pairing_view(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let mut view = col().key("sync:pairing").w_full().gap(12.0);

    view = view.child(
        row()
            .key("sync:pair-bar")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                widgets::button(
                    theme,
                    "sync:pair-back",
                    strings::label(Label::Back),
                    widgets::Tier::Ghost,
                )
                .cursor(Cursor::Pointer)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    state.sync_ui.close_pairing();
                    tx.focus("sync:pair-browser", true);
                }),
            ),
    );

    view = view.child(field_row(
        theme,
        strings::label(Label::PairWebUrl),
        controls::text_field(
            theme,
            "sync:pair-url",
            strings::label(Label::PairWebUrl),
            &ui.pairing.web_url,
            core_github::DEFAULT_MARGEN_WEB_URL,
            true,
            |state| &mut state.sync_ui.pairing.web_url,
            |_| {},
        ),
    ));

    let caption = format!("{} · {}", ui.repository(), ui.branch());
    match ui.pairing_qr() {
        Ok(matrix) => view = view.child(qr_card(&matrix, &caption)),
        Err(message) => {
            view = view.child(banner(theme, "sync:pair-error", &message, theme.warning));
        }
    }
    view.child(
        text(caption)
            .key("sync:pair-target")
            .font(theme.mono_at(11.5))
            .color(theme.text_muted)
            .w_full()
            .wrap(),
    )
    .child(
        text(strings::label(Label::PairWarning))
            .key("sync:pair-warning")
            .font(theme.palette_footer())
            .color(theme.text_faint)
            .w_full()
            .wrap(),
    )
}

/// The QR code on a white card: a four-module quiet zone and crisp dark modules.
fn qr_card(matrix: &core_github::QrMatrix, caption: &str) -> El {
    const CARD: f32 = 220.0;
    /// The white margin the QR standard asks for, in modules.
    const QUIET: usize = 4;

    let size = matrix.size();
    let span = size + QUIET * 2;
    // An integer module size keeps every edge on a whole point, so the code stays crisp.
    let module = (CARD / span as f32).floor().max(1.0);
    let extent = module * span as f32;
    let ink = ink();
    let mut shape = Shape::new();
    for y in 0..size {
        for x in 0..size {
            if matrix.get(x, y) {
                shape = shape.rect(
                    [
                        (x + QUIET) as f32 * module,
                        (y + QUIET) as f32 * module,
                        module,
                        module,
                    ],
                    ink,
                );
            }
        }
    }
    col().w_full().items_center().py(4.0).child(
        el().key("sync:pair-qr")
            .role("img")
            .label(format!("{}: {caption}", strings::label(Label::PairTitle)))
            .size(extent, extent)
            .radius(8.0)
            .fill(Color::WHITE)
            .shape(shape),
    )
}

/// The dark module color: nearly black, so a phone camera reads contrast without glare.
fn ink() -> Color {
    rune::color::hex("#111111").expect("the QR ink is valid sRGB hex")
}

/// The note-history view: the commit list, one version's diff and the restore action.
fn history_view(theme: &Theme, state: &State) -> El {
    let book = &state.sync_ui.history;
    let mut view = col().key("sync:history").w_full().gap(10.0);

    view = view.child(
        row()
            .key("sync:history-bar")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                widgets::button(
                    theme,
                    "sync:history-back",
                    strings::label(Label::Back),
                    widgets::Tier::Ghost,
                )
                .cursor(Cursor::Pointer)
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_note_history(tx)),
            )
            .child(
                text(book.path.clone())
                    .key("sync:history-path")
                    .font(theme.mono_at(11.5))
                    .color(theme.text_muted)
                    .grow(1.0)
                    .wrap_anywhere(),
            ),
    );

    if let Some(error) = &book.error {
        view = view.child(banner(theme, "sync:history-error", error, theme.warning));
    }
    if let Some(notice) = &book.notice {
        view = view.child(
            text(notice.clone())
                .key("sync:history-notice")
                .font(theme.palette_meta())
                .color(theme.accent)
                .w_full()
                .wrap(),
        );
    }

    if book.loading {
        view = view.child(muted(theme, "sync:history-loading", Label::HistoryLoading));
    } else if book.entries.is_empty() {
        if book.error.is_none() {
            view = view.child(muted(theme, "sync:history-empty", Label::HistoryEmpty));
        }
    } else {
        let mut list = col().key("sync:history-list").w_full().gap(2.0);
        for (index, entry) in book.entries.iter().enumerate() {
            let selected = book.selected.as_deref() == Some(entry.sha.as_str());
            list = list.child(commit_row(theme, entry, selected, index));
            if selected {
                // The diff sits under the commit it belongs to instead of a page further down.
                list = list.child(version_section(theme, state));
            }
        }
        view = view.child(list);
    }
    view
}

fn commit_row(
    theme: &Theme,
    entry: &super::history::HistoryEntry,
    selected: bool,
    index: usize,
) -> El {
    let sha = entry.sha.clone();
    row()
        .key(format!("sync:history-commit:{index}"))
        .role("button")
        .label(strings::show_version(entry.short_sha()))
        .focusable(true)
        .press_on_return()
        .w_full()
        .gap(10.0)
        .px(8.0)
        .py(6.0)
        .items_start()
        .radius(theme::CONTROL_RADIUS)
        .fill(if selected {
            theme.item_active
        } else {
            Color::TRANSPARENT
        })
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.99)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |state: &mut State, _: &mut Tx| state.select_history_commit(&sha))
        .child(
            text(entry.short_sha().to_owned())
                .font(theme.mono_at(11.0))
                .color(theme.text_faint)
                .w(52.0),
        )
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(
                    text(entry.subject().to_owned())
                        .font(theme.ui(400.0))
                        .color(theme.text_normal)
                        .w_full()
                        .wrap(),
                )
                .child(
                    text(commit_meta(entry))
                        .font(theme.palette_footer())
                        .color(theme.text_faint)
                        .w_full()
                        .wrap(),
                ),
        )
}

fn commit_meta(entry: &super::history::HistoryEntry) -> String {
    let mut parts = Vec::new();
    if let Some(author) = entry
        .author
        .as_deref()
        .filter(|author| !author.trim().is_empty())
    {
        parts.push(author.to_owned());
    }
    if let Some(date) = entry.date_label() {
        parts.push(date);
    }
    parts.join(" · ")
}

/// The selected version: its message, colored line diff and restore action.
fn version_section(theme: &Theme, state: &State) -> El {
    let book = &state.sync_ui.history;
    let mut section = col().key("sync:version").w_full().gap(8.0);

    if book.reading {
        return section.child(muted(theme, "sync:version-loading", Label::VersionLoading));
    }
    let Some(version) = &book.version else {
        if let Some(error) = &book.version_error {
            return section.child(banner(
                theme,
                "sync:version-error",
                &strings::version_error(error),
                theme.warning,
            ));
        }
        return section;
    };

    let entry = book.entries.iter().find(|entry| entry.sha == version.sha);
    if let Some(entry) = entry {
        section = section
            .child(
                text(entry.subject().to_owned())
                    .key("sync:version-subject")
                    .font(theme.ui(500.0))
                    .color(theme.text_normal)
                    .w_full()
                    .wrap(),
            )
            .child(
                text(commit_meta(entry))
                    .font(theme.palette_footer())
                    .color(theme.text_faint)
                    .w_full()
                    .wrap(),
            );
    }
    section = section.child(
        row()
            .key("sync:version-meta")
            .w_full()
            .gap(10.0)
            .items_center()
            .child(
                text(version.short_sha().to_owned())
                    .font(theme.mono_at(11.5))
                    .color(theme.text_faint),
            )
            .child(
                text(strings::diff_counts(
                    version.diff.added,
                    version.diff.removed,
                ))
                .font(theme.mono_at(11.5))
                .color(theme.text_muted),
            ),
    );

    if version.diff.is_empty() {
        section = section.child(
            text(strings::label(Label::VersionMatches))
                .key("sync:version-matches")
                .font(theme.palette_meta())
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        );
    } else {
        section = section.child(diff_view(theme, version));
    }

    section = section.child(restore_row(theme, state, version));
    section
}

fn diff_view(theme: &Theme, version: &super::history::Version) -> El {
    let mut view = col().key("sync:diff").w_full().gap(2.0);
    for (hunk_index, hunk) in version.diff.hunks.iter().enumerate() {
        view = view.child(
            text(format!(
                "@@ -{},{} +{},{} @@",
                hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
            ))
            .key(format!("sync:diff:hunk:{hunk_index}"))
            .font(theme.mono_at(11.0))
            .color(theme.text_faint)
            .w_full(),
        );
        for (line_index, line) in hunk.lines.iter().enumerate() {
            view = view.child(diff_line(theme, line, hunk_index, line_index));
        }
    }
    view
}

fn diff_line(theme: &Theme, line: &DiffLine, hunk: usize, index: usize) -> El {
    let (fill, ink, sign, number) = match line {
        DiffLine::Added { new_line, .. } => (
            theme.added().alpha(if theme.dark { 0.12 } else { 0.08 }),
            theme.added(),
            "+",
            *new_line,
        ),
        DiffLine::Removed { old_line, .. } => (
            theme.danger.alpha(if theme.dark { 0.12 } else { 0.08 }),
            theme.danger,
            "-",
            *old_line,
        ),
        DiffLine::Context { new_line, .. } => {
            (Color::TRANSPARENT, theme.text_muted, " ", *new_line)
        }
    };
    row()
        .key(format!("sync:diff:{hunk}:{index}"))
        .w_full()
        .gap(6.0)
        .px(6.0)
        .py(1.0)
        .radius(3.0)
        .fill(fill)
        .child(
            text(number.to_string())
                .font(theme.mono_at(10.5))
                .color(theme.text_faint)
                .w(30.0),
        )
        .child(text(sign).font(theme.mono_at(11.5)).color(ink).w(10.0))
        .child(
            text(line.text().to_owned())
                .font(theme.mono_at(11.5))
                .color(ink)
                .grow(1.0)
                .wrap_anywhere(),
        )
}

fn restore_row(theme: &Theme, state: &State, version: &super::history::Version) -> El {
    let book = &state.sync_ui.history;
    let active = state.active_tab().and_then(|tab| {
        tab.note.as_ref().map(|note| {
            let clean = !tab.editor.dirty && !tab.editor.conflict && tab.editor.in_flight == 0;
            (note.path.as_str(), clean)
        })
    });
    let blocker = restore_blocker(&book.path, active);
    let label = if book.restoring {
        strings::label(Label::Restoring)
    } else {
        strings::label(Label::RestoreThisVersion)
    };
    let mut button = widgets::button(theme, "sync:history-restore", label, widgets::Tier::Danger)
        .cursor(Cursor::Pointer);
    if blocker.is_none() && !book.restoring && !version.diff.is_empty() {
        button =
            button.on_press_tx(|state: &mut State, _: &mut Tx| state.restore_history_version());
    } else {
        button = button.disabled(true);
    }

    let hint = match blocker {
        Some(blocker) => (
            theme.warning,
            strings::label(match blocker {
                super::history::RestoreBlocker::NoNote => Label::RestoreNeedsNote,
                super::history::RestoreBlocker::DifferentNote => Label::RestoreOtherNote,
                super::history::RestoreBlocker::UnsavedChanges => Label::RestoreUnsaved,
            }),
        ),
        None => (theme.text_faint, strings::label(Label::RestoreKeepsTrash)),
    };
    row()
        .key("sync:restore")
        .w_full()
        .gap(10.0)
        .items_center()
        .child(button)
        .child(
            text(hint.1.to_owned())
                .font(theme.palette_footer())
                .color(hint.0)
                .grow(1.0)
                .wrap(),
        )
}

fn muted(theme: &Theme, key: &str, label: Label) -> El {
    text(strings::label(label))
        .key(key)
        .font(theme.palette_meta())
        .color(theme.text_faint)
        .w_full()
        .wrap()
}

fn field_row(theme: &Theme, label: &str, control: El) -> El {
    row()
        .w_full()
        .gap(theme::SYNC_LABEL_GAP)
        .items_center()
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w(theme::SYNC_LABEL_WIDTH)
                .wrap(),
        )
        .child(control.grow(1.0))
}

fn info_row(theme: &Theme, key: &str, label: &str, value: String) -> El {
    row()
        .key(key)
        .w_full()
        .gap(theme::SYNC_LABEL_GAP)
        .items_start()
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .w(theme::SYNC_LABEL_WIDTH)
                .wrap(),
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
                .font(theme.palette_meta())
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
        .justify_center()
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
        .justify_center()
        .radius(theme::CONTROL_RADIUS)
        .border(1.0, theme.border)
        .focus_border(theme.text_faint)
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
        .label(Label::Close.text())
        .focusable(true)
        .press_on_return()
        .pin(None, Some(10.0), Some(14.0), None)
        .size(26.0, 26.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(rune::Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.92)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .hover_group_pointer()
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_sync_panel(tx))
        .child(
            icon(&icons::CLOSE, 15.0)
                .color(theme.text_faint)
                .group_color(theme.text_normal),
        )
}

// ---------------------------------------------------------------------------------------------
// GitHub sign-in (OAuth) and vault linking.
//
// Account authorization and the vault link are separate steps: consent, the browser, a
// repository picked from the account's private repositories, then an explicit review. Nothing
// changes the vault's link before "Link & sync vault".
// ---------------------------------------------------------------------------------------------

/// The tallest the repository list grows before it scrolls.
const REPO_LIST_HEIGHT: f32 = 220.0;

/// The OAuth step on screen, or `None` while no sign-in or link change is in progress.
fn oauth_flow(theme: &Theme, state: &State) -> Option<El> {
    let oauth = &state.sync_ui.oauth;
    Some(match &oauth.phase {
        OAuthPhase::Idle | OAuthPhase::NeedsReconnect => return None,
        OAuthPhase::ConsentReview => consent_view(theme, state),
        OAuthPhase::Starting | OAuthPhase::WaitingForBrowser { .. } => waiting_view(theme, state),
        OAuthPhase::Failed(failure) => failed_view(theme, state, failure),
        OAuthPhase::LoadingRepos | OAuthPhase::SelectingRepo | OAuthPhase::CreatingRepo => {
            picker_view(theme, state)
        }
        OAuthPhase::ReviewingLink => review_view(theme, state),
        OAuthPhase::Linking => busy(theme, "sync:oauth:linking", Label::LinkingVault),
        OAuthPhase::SigningOut => busy(theme, "sync:oauth:signing-out", Label::SigningOut),
    })
}

/// A bordered surface for one step of the flow.
fn card(theme: &Theme, key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .gap(10.0)
        .padding(16.0)
        .radius(theme::SYNC_RADIUS)
        .fill(theme.code_bg)
        .border(1.0, theme.border)
}

fn busy(theme: &Theme, key: &str, label: Label) -> El {
    banner(theme, key, label.text(), theme.text_normal).role("status")
}

/// A one-line bullet: a small accent dot and a wrapped sentence.
fn point(theme: &Theme, key: &str, label: Label) -> El {
    row()
        .key(key)
        .w_full()
        .gap(10.0)
        .items_start()
        .child(
            el().size(5.0, 5.0)
                .radius(2.5)
                .fill(theme.accent)
                .mt(7.0)
                .a11y_hidden(),
        )
        .child(
            text(label.text())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
}

/// A text row that expands or collapses the section below it.
fn disclosure(
    theme: &Theme,
    key: &str,
    label: Label,
    open: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.text())
        .expanded(open)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .gap(6.0)
        .py(4.0)
        .px(6.0)
        .mx(-6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .focus_border(theme.text_faint)
        .on_press_tx(press)
        .child(
            icon(
                if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(theme.text_faint)
            .group_color(theme.text_muted),
        )
        .child(
            text(label.text())
                .font(theme.ui(500.0))
                .color(theme.text_muted)
                .group_color(theme.text_normal),
        )
}

fn oauth_error(theme: &Theme, state: &State) -> Option<El> {
    let failure = state.sync_ui.oauth.failure.as_ref()?;
    if *failure == OAuthFailure::TargetSwitchBlocked {
        return None;
    }
    Some(
        banner(
            theme,
            "sync:oauth:error",
            &state.sync_ui.redact(strings::oauth_failure(failure)),
            theme.warning,
        )
        .role("alert"),
    )
}

/// The disclosure before the browser opens: the scope GitHub asks for, the one repository
/// Margen syncs, and where the sign-in is kept.
fn consent_view(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let remote_first = ui.oauth.open_from_github_mode;
    let mut view = card(theme, "sync:oauth:consent")
        .role("group")
        .label(Label::ConsentTitle.text())
        .child(heading(theme, Label::ConsentTitle))
        .child(point(
            theme,
            "sync:oauth:consent-scope",
            Label::ConsentScope,
        ))
        .child(point(
            theme,
            "sync:oauth:consent-one-repo",
            Label::ConsentOneRepo,
        ))
        .child(point(
            theme,
            "sync:oauth:consent-keyring",
            Label::ConsentKeyring,
        ));
    if remote_first {
        view = view.child(point(
            theme,
            "sync:oauth:consent-remote-first",
            Label::ConsentRemoteFirst,
        ));
    }
    let mut actions = row()
        .w_full()
        .gap(8.0)
        .mt(4.0)
        .items_center()
        .flex_wrap()
        .child(
            primary(theme, Label::ContinueInBrowser.text(), true, |state, tx| {
                state.sync_oauth_start_login();
                tx.focus("sync:oauth:cancel", true);
            })
            .key("sync:oauth:continue"),
        )
        .child(cancel_button(theme, Label::Back));
    if !ui.is_linked() && ui.root().is_some() && !remote_first {
        actions = actions.child(
            widgets::button(
                theme,
                "sync:oauth:use-token",
                Label::UseTokenInstead.text(),
                widgets::Tier::Ghost,
            )
            .cursor(Cursor::Pointer)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.sync_oauth_cancel();
                state.sync_ui.oauth.show_pat_fallback = true;
                tx.focus("sync:repository", true);
            }),
        );
    }
    view.child(actions)
}

/// Leaves the flow. An interrupted reconnect returns to its banner; nothing else changes.
fn cancel_button(theme: &Theme, label: Label) -> El {
    secondary(theme, label.text(), true, |state, tx| {
        state.sync_oauth_cancel();
        state.sync_ui.sync_oauth_fields();
        tx.focus(
            if state.sync_ui.is_linked() {
                "sync:primary"
            } else if state.sync_ui.root().is_some() {
                "sync:oauth:start"
            } else {
                "sync:oauth:open-from-github"
            },
            true,
        );
    })
    .key("sync:oauth:cancel")
}

fn waiting_view(theme: &Theme, state: &State) -> El {
    let waiting = matches!(
        state.sync_ui.oauth.phase,
        OAuthPhase::WaitingForBrowser { .. }
    );
    let mut view = card(theme, "sync:oauth:waiting")
        .role("status")
        .label(if waiting {
            Label::OAuthWaiting.text()
        } else {
            Label::ContactingGitHub.text()
        })
        .child(heading(
            theme,
            if waiting {
                Label::OAuthWaiting
            } else {
                Label::ContactingGitHub
            },
        ));
    if waiting {
        view = view.child(muted(
            theme,
            "sync:oauth:waiting-help",
            Label::OAuthWaitingHelp,
        ));
    }
    let mut actions = row().w_full().gap(8.0).items_center().flex_wrap();
    if waiting {
        actions = actions.child(
            secondary(theme, Label::ReopenBrowser.text(), true, |state, tx| {
                state.sync_ui.oauth.browser_pending = true;
                state.open_oauth_browser(tx);
            })
            .key("sync:oauth:reopen"),
        );
    }
    view.child(actions.child(cancel_button(theme, Label::Cancel).autofocus()))
}

fn failed_view(theme: &Theme, state: &State, failure: &OAuthFailure) -> El {
    let message = state.sync_ui.redact(strings::oauth_failure(failure));
    card(theme, "sync:oauth:failed")
        .child(heading(theme, Label::OAuthFailedTitle))
        .child(banner(theme, "sync:oauth:error", &message, theme.warning).role("alert"))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    primary(theme, Label::TryAgain.text(), true, |state, tx| {
                        if state.sync_ui.oauth.open_from_github_mode {
                            state.sync_oauth_start_open_from_github();
                        } else {
                            state.sync_oauth_open_consent();
                        }
                        state.sync_ui.sync_oauth_fields();
                        tx.focus("sync:oauth:continue", true);
                    })
                    .key("sync:oauth:retry"),
                )
                .child(cancel_button(theme, Label::Back)),
        )
}

/// The signed-in account with its two account-level actions.
fn account_bar(theme: &Theme, state: &State) -> El {
    let oauth = &state.sync_ui.oauth;
    let login = oauth
        .account
        .as_ref()
        .map_or_else(String::new, |account| account.login.clone());
    let loading = matches!(
        oauth.phase,
        OAuthPhase::LoadingRepos | OAuthPhase::CreatingRepo
    );
    row()
        .key("sync:oauth:account-bar")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            el().size(8.0, 8.0)
                .radius(4.0)
                .fill(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text(strings::fill(Label::SignedInHandle, &login))
                .key("sync:oauth:account")
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .child(
            widgets::button(
                theme,
                "sync:oauth:refresh-repos",
                Label::Refresh.text(),
                widgets::Tier::Ghost,
            )
            .cursor(Cursor::Pointer)
            .disabled(loading)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.sync_oauth_refresh_repos();
                tx.focus("sync:oauth:cancel", true);
            }),
        )
        .child(
            widgets::button(
                theme,
                "sync:oauth:switch-account",
                Label::SwitchAccount.text(),
                widgets::Tier::Ghost,
            )
            .cursor(Cursor::Pointer)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.sync_oauth_switch_account();
                state.sync_ui.sync_oauth_fields();
                tx.focus("sync:oauth:continue", true);
            }),
        )
}

/// The account's private repositories: a live filter, one row per repository, the discovery
/// notes, and the explicit create form.
fn picker_view(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let oauth = &ui.oauth;
    let mut view = col()
        .key("sync:oauth:picker")
        .w_full()
        .gap(12.0)
        .child(account_bar(theme, state));
    if let Some(error) = oauth_error(theme, state) {
        view = view.child(error);
    }
    if oauth.phase == OAuthPhase::LoadingRepos {
        return view
            .child(busy(theme, "sync:oauth:loading", Label::LoadingRepos))
            .child(row().child(cancel_button(theme, Label::Cancel).autofocus()));
    }

    view = view
        .child(heading(theme, Label::PickRepo))
        .child(muted(theme, "sync:oauth:pick-help", Label::PickRepoHelp))
        .child(
            controls::live_text_field(
                theme,
                "sync:oauth:repo-search",
                Label::SearchRepos.text(),
                &ui.oauth_fields.query,
                Label::SearchRepos.text(),
                oauth.phase == OAuthPhase::SelectingRepo,
                |state| &mut state.sync_ui.oauth_fields.query,
                |state, _| {
                    let query = state.sync_ui.oauth_fields.query.text.clone();
                    state.sync_ui.oauth.repo_query = query;
                },
                |_| {},
            )
            .w_full()
            .autofocus(),
        );

    let repos = oauth.filtered_repos();
    let mut list = col()
        .key("sync:oauth:repos")
        .role("list")
        .label(Label::PickRepo.text())
        .w_full()
        .gap(2.0)
        .max_h(REPO_LIST_HEIGHT)
        .scroll(ScrollSpec::default());
    if repos.is_empty() {
        let message = if oauth.repos.is_empty() {
            Label::NoRepos.text().to_owned()
        } else {
            strings::fill(Label::NoReposMatch, oauth.repo_query.trim())
        };
        list = list.child(
            text(message)
                .key("sync:oauth:empty")
                .font(theme.palette_meta())
                .color(theme.text_faint)
                .w_full()
                .py(6.0)
                .wrap(),
        );
    }
    let enabled = oauth.phase == OAuthPhase::SelectingRepo;
    for (index, repo) in repos.iter().enumerate() {
        list = list.child(repo_row(theme, index, repo, enabled));
    }
    view = view.child(list);

    if let Some(note) = strings::skipped_repos(oauth.skipped_public, oauth.skipped_archived) {
        view = view.child(
            text(note)
                .key("sync:oauth:skipped")
                .font(theme.palette_footer())
                .color(theme.text_faint)
                .w_full()
                .wrap(),
        );
    }
    if oauth.org_restricted {
        view = view.child(
            banner(
                theme,
                "sync:oauth:org-note",
                Label::OrgRestrictedNote.text(),
                theme.text_muted,
            )
            .role("note"),
        );
    }
    view.child(create_section(theme, state)).child(
        row()
            .w_full()
            .justify_end()
            .child(cancel_button(theme, Label::Cancel)),
    )
}

/// One repository: its full name, its default branch, and a read-only badge when the account
/// cannot push. A read-only repository is listed but cannot be picked.
fn repo_row(theme: &Theme, index: usize, repo: &core_github::RepoInfo, enabled: bool) -> El {
    let writable = repo.can_push();
    let full_name = repo.full_name.clone();
    let mut item = row()
        .key(format!("sync:oauth:repo:{index}"))
        .role("button")
        .label(if writable {
            repo.full_name.clone()
        } else {
            strings::fill(Label::ReadOnlyRepo, &repo.full_name)
        })
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(8.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .fill(Color::TRANSPARENT)
        .child(
            text(repo.full_name.clone())
                .font(theme.ui(500.0))
                .color(if writable {
                    theme.text_normal
                } else {
                    theme.text_faint
                })
                .group_color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .wrap_anywhere(),
        );
    if !writable {
        item = item.child(pill(
            theme,
            &format!("sync:oauth:read-only:{index}"),
            Label::ReadOnly.text(),
            theme.warning,
        ));
    }
    item = item.child(pill(
        theme,
        &format!("sync:oauth:default-branch:{index}"),
        &repo.default_branch,
        theme.text_muted,
    ));
    if writable && enabled {
        item.focusable(true)
            .press_on_return()
            .hover_group_pointer()
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .focus_border(theme.accent)
            .press_scale(0.99)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.sync_oauth_select_repo(&full_name);
                state.sync_ui.sync_oauth_fields();
                tx.focus("sync:oauth:confirm-link", true);
            })
    } else {
        item.disabled(true)
    }
}

fn pill(theme: &Theme, key: &str, label: &str, ink: Color) -> El {
    row()
        .key(key)
        .px(7.0)
        .h(18.0)
        .items_center()
        .radius(9.0)
        .border(1.0, theme.border)
        .child(
            text(label.to_owned())
                .font(theme.mono_at(10.5))
                .color(ink)
                .nowrap(),
        )
}

/// Creating a repository is always a separate, explicit step; nothing is created on its own.
fn create_section(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let open = ui.oauth_fields.create_open;
    let creating = ui.oauth.phase == OAuthPhase::CreatingRepo;
    let mut section = col()
        .key("sync:oauth:create")
        .w_full()
        .gap(8.0)
        .child(disclosure(
            theme,
            "sync:oauth:create-toggle",
            Label::NewPrivateRepo,
            open || creating,
            |state, tx| {
                let fields = &mut state.sync_ui.oauth_fields;
                fields.create_open = !fields.create_open;
                if fields.create_open {
                    tx.focus("sync:oauth:create-name", true);
                }
            },
        ));
    if !(open || creating) {
        return section;
    }
    if creating {
        return section.child(busy(theme, "sync:oauth:creating", Label::CreatingRepo));
    }
    let name_ready = !ui.oauth.new_repo_name.trim().is_empty();
    let mut submit = widgets::button(
        theme,
        "sync:oauth:create-submit",
        Label::CreatePrivateRepo.text(),
        widgets::Tier::Secondary,
    )
    .cursor(Cursor::Pointer);
    if name_ready {
        submit = submit.on_press_tx(|state: &mut State, _: &mut Tx| {
            state.sync_oauth_create_private_repo();
        });
    } else {
        submit = submit.disabled(true);
    }
    section = section
        .child(muted(
            theme,
            "sync:oauth:create-help",
            Label::CreateRepoHelp,
        ))
        .child(field_row(
            theme,
            Label::RepoName.text(),
            controls::live_text_field(
                theme,
                "sync:oauth:create-name",
                Label::RepoName.text(),
                &ui.oauth_fields.repo_name,
                "notes",
                true,
                |state| &mut state.sync_ui.oauth_fields.repo_name,
                |state, _| {
                    let name = state.sync_ui.oauth_fields.repo_name.text.clone();
                    state.sync_ui.oauth.new_repo_name = name;
                },
                |_| {},
            ),
        ))
        .child(field_row(
            theme,
            Label::RepoDescription.text(),
            controls::live_text_field(
                theme,
                "sync:oauth:create-description",
                Label::RepoDescription.text(),
                &ui.oauth_fields.repo_description,
                Label::Optional.text(),
                true,
                |state| &mut state.sync_ui.oauth_fields.repo_description,
                |state, _| {
                    let description = state.sync_ui.oauth_fields.repo_description.text.clone();
                    state.sync_ui.oauth.new_repo_description = description;
                },
                |_| {},
            ),
        ));
    section.child(row().w_full().justify_end().child(submit))
}

/// The last stop before the link changes: account, repository, branch and local vault.
fn review_view(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let oauth = &ui.oauth;
    let remote_first = oauth.open_from_github_mode;
    let mut view = col()
        .key("sync:oauth:review-step")
        .w_full()
        .gap(12.0)
        .child(account_bar(theme, state));
    if let Some(error) = oauth_error(theme, state) {
        view = view.child(error);
    }
    let login = oauth
        .account
        .as_ref()
        .map_or_else(String::new, |account| format!("@{}", account.login));
    let repository = oauth
        .selected_repo
        .as_ref()
        .map_or_else(String::new, |repo| {
            strings::fill(Label::PrivateRepoName, &repo.full_name)
        });
    let default_branch = oauth
        .selected_repo
        .as_ref()
        .map_or("main", |repo| repo.default_branch.as_str());
    let mut summary = card(theme, "sync:oauth:review")
        .role("group")
        .label(Label::ReviewTitle.text())
        .child(heading(theme, Label::ReviewTitle))
        .child(info_row(
            theme,
            "sync:oauth:review-account",
            Label::GitHubAccount.text(),
            login,
        ))
        .child(info_row(
            theme,
            "sync:oauth:review-repo",
            Label::Repository.text(),
            repository,
        ))
        .child(info_row(
            theme,
            "sync:oauth:review-branch",
            Label::Branch.text(),
            oauth.selected_branch.clone(),
        ));
    if remote_first {
        summary = summary
            .child(field_row(
                theme,
                Label::DestinationFolder.text(),
                row()
                    .gap(8.0)
                    .items_center()
                    .child(
                        controls::text_field(
                            theme,
                            "sync:oauth:folder",
                            Label::DestinationFolder.text(),
                            &ui.oauth_fields.folder,
                            Label::FolderPlaceholder.text(),
                            true,
                            |state| &mut state.sync_ui.oauth_fields.folder,
                            |_| {},
                        )
                        .grow(1.0)
                        .min_w(0.0),
                    )
                    .child(
                        widgets::button(
                            theme,
                            "sync:oauth:browse-folder",
                            Label::BrowseFolder.text(),
                            widgets::Tier::Secondary,
                        )
                        .h(controls::field_height(theme))
                        .cursor(Cursor::Pointer)
                        .on_press_tx(|_: &mut State, tx: &mut Tx| browse_folder(tx)),
                    ),
            ))
            .child(muted(
                theme,
                "sync:oauth:destination-help",
                Label::DestinationHelp,
            ));
    } else {
        // A path has no spaces to break at, so it wraps anywhere instead of overflowing.
        summary = summary.child(
            row()
                .key("sync:oauth:review-vault")
                .w_full()
                .gap(theme::SYNC_LABEL_GAP)
                .items_start()
                .child(
                    text(Label::LocalVault.text())
                        .font(theme.ui(400.0))
                        .color(theme.text_faint)
                        .w(theme::SYNC_LABEL_WIDTH)
                        .wrap(),
                )
                .child(
                    text(
                        ui.root()
                            .map(|root| root.display().to_string())
                            .unwrap_or_default(),
                    )
                    .font(theme.mono_at(11.5))
                    .color(theme.text_normal)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap_anywhere(),
                ),
        );
    }

    // The default branch is right for nearly every vault; the override hides until asked for.
    summary = summary.child(disclosure(
        theme,
        "sync:oauth:advanced",
        Label::Advanced,
        oauth.advanced_open,
        |state, tx| {
            let oauth = &mut state.sync_ui.oauth;
            oauth.advanced_open = !oauth.advanced_open;
            if oauth.advanced_open {
                tx.focus("sync:oauth:branch", true);
            }
        },
    ));
    if oauth.advanced_open {
        summary = summary
            .child(
                text(strings::fill(Label::AdvancedHelp, default_branch))
                    .key("sync:oauth:advanced-help")
                    .font(theme.palette_meta())
                    .color(theme.text_faint)
                    .w_full()
                    .wrap(),
            )
            .child(field_row(
                theme,
                Label::Branch.text(),
                controls::live_text_field(
                    theme,
                    "sync:oauth:branch",
                    Label::Branch.text(),
                    &ui.oauth_fields.branch,
                    default_branch,
                    true,
                    |state| &mut state.sync_ui.oauth_fields.branch,
                    |state, _| {
                        let branch = state.sync_ui.oauth_fields.branch.text.clone();
                        state.sync_ui.oauth.selected_branch = branch;
                    },
                    |_| {},
                ),
            ));
    }
    view = view.child(summary);

    let ready = !oauth.selected_branch.trim().is_empty()
        && (!remote_first || !ui.oauth_fields.folder.text.trim().is_empty());
    let change_repo = widgets::button(
        theme,
        "sync:oauth:change-repo",
        Label::ChooseAnotherRepo.text(),
        widgets::Tier::Ghost,
    )
    .cursor(Cursor::Pointer)
    .on_press_tx(|state: &mut State, tx: &mut Tx| {
        let oauth = &mut state.sync_ui.oauth;
        oauth.selected_repo = None;
        oauth.pending_switch_warning = false;
        oauth.failure = None;
        oauth.phase = OAuthPhase::SelectingRepo;
        tx.focus("sync:oauth:repo-search", true);
    });

    if oauth.pending_switch_warning {
        return view.child(switch_warning(theme)).child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .flex_wrap()
                .child(cancel_button(theme, Label::Cancel).autofocus())
                .child(
                    widgets::button(
                        theme,
                        "sync:oauth:confirm-switch",
                        Label::ConfirmSwitch.text(),
                        widgets::Tier::Danger,
                    )
                    .cursor(Cursor::Pointer)
                    .disabled(!ready)
                    .on_press_tx(|state: &mut State, _: &mut Tx| {
                        state.sync_oauth_confirm_link(true);
                    }),
                )
                .child(change_repo),
        );
    }
    view.child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .flex_wrap()
            .child(
                primary(
                    theme,
                    if remote_first {
                        Label::OpenAndSync
                    } else {
                        Label::LinkAndSync
                    }
                    .text(),
                    ready,
                    |state, _| {
                        if state.sync_ui.oauth.open_from_github_mode {
                            let folder = state.sync_ui.oauth_fields.folder.text.trim().to_owned();
                            state.sync_oauth_finish_open_from_github(PathBuf::from(folder));
                        } else {
                            state.sync_oauth_confirm_link(false);
                        }
                    },
                )
                .key("sync:oauth:confirm-link"),
            )
            .child(change_repo)
            .child(el().grow(1.0))
            .child(cancel_button(theme, Label::Cancel)),
    )
}

fn browse_folder(tx: &mut Tx) {
    tx.open_folder(
        rune::FileDialogOptions {
            title: Label::DestinationFolder.text().into(),
            ..Default::default()
        },
        |state: &mut State, result, tx| {
            if let Ok(Some(path)) = result {
                state
                    .sync_ui
                    .oauth_fields
                    .folder
                    .replace_text(path.display().to_string());
            }
            tx.focus("sync:oauth:folder", true);
        },
    );
}

fn switch_warning(theme: &Theme) -> El {
    col()
        .key("sync:oauth:switch-warning")
        .role("alert")
        .label(Label::SwitchWarningTitle.text())
        .w_full()
        .gap(4.0)
        .padding(12.0)
        .radius(theme::SYNC_RADIUS)
        .fill(theme.warning.alpha(0.08))
        .border(1.0, theme.warning.alpha(0.55))
        .child(
            text(Label::SwitchWarningTitle.text())
                .font(theme.ui(600.0))
                .color(theme.warning)
                .w_full()
                .wrap(),
        )
        .child(
            text(Label::SwitchWarning.text())
                .font(theme.palette_meta())
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
}

/// Expired or revoked authorization. The link and every local edit stay; only syncing waits.
fn reconnect_banner(theme: &Theme) -> El {
    row()
        .key("sync:oauth:reconnect-banner")
        .role("alert")
        .label(Label::ReconnectBanner.text())
        .w_full()
        .gap(12.0)
        .padding(12.0)
        .items_center()
        .radius(theme::SYNC_RADIUS)
        .fill(theme.warning.alpha(0.08))
        .border(1.0, theme.warning.alpha(0.55))
        .child(
            text(Label::ReconnectBanner.text())
                .font(theme.palette_meta())
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            widgets::button(
                theme,
                "sync:oauth:reconnect",
                Label::Reconnect.text(),
                widgets::Tier::Primary,
            )
            .cursor(Cursor::Pointer)
            .autofocus()
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.sync_oauth_reconnect();
                tx.focus("sync:oauth:continue", true);
            }),
        )
}

fn keyring_note(theme: &Theme) -> El {
    row()
        .key("sync:oauth:keyring-note")
        .w_full()
        .gap(theme::SYNC_LABEL_GAP)
        .items_center()
        .child(el().w(theme::SYNC_LABEL_WIDTH).a11y_hidden())
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(icon(&icons::CHECK, 12.0).color(theme.accent).a11y_hidden())
                .child(
                    text(Label::KeyringNote.text())
                        .font(theme.palette_meta())
                        .color(theme.text_muted),
                ),
        )
}

/// The OAuth link's own controls: change the repository through review, switch accounts, and
/// the two ways to sign out.
fn oauth_link_actions(theme: &Theme, state: &State) -> El {
    let ui = &state.sync_ui;
    let idle = !ui.phase.is_running() && !ui.phase.is_waiting();
    let reconnect = ui.oauth.phase == OAuthPhase::NeedsReconnect || ui.oauth.reconnect_required;
    let ghost = |key: &str, label: Label| {
        widgets::button(theme, key, label.text(), widgets::Tier::Secondary).cursor(Cursor::Pointer)
    };
    col()
        .key("sync:oauth:link-actions")
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .flex_wrap()
                .child(
                    ghost("sync:oauth:change-target", Label::ChangeRepo)
                        .disabled(!idle || reconnect)
                        .on_press_tx(|state: &mut State, tx: &mut Tx| {
                            change_target(state);
                            tx.focus("sync:oauth:cancel", true);
                        }),
                )
                .child(
                    ghost("sync:oauth:switch-account", Label::SwitchAccount)
                        .disabled(!idle)
                        .on_press_tx(|state: &mut State, tx: &mut Tx| {
                            state.sync_oauth_switch_account();
                            tx.focus("sync:oauth:continue", true);
                        }),
                )
                .child(
                    widgets::button(
                        theme,
                        "sync:oauth:sign-out-revoke",
                        Label::SignOutRevoke.text(),
                        widgets::Tier::Danger,
                    )
                    .cursor(Cursor::Pointer)
                    .disabled(!idle)
                    .on_press_tx(|state: &mut State, _: &mut Tx| {
                        state.sync_oauth_sign_out(true);
                    }),
                ),
        )
        .child(muted(theme, "sync:oauth:sign-out-help", Label::SignOutHelp))
}

/// Re-opens the picker for the stored account, so a new repository or branch goes through review.
fn change_target(state: &mut State) {
    let ui = &mut state.sync_ui;
    let Some(id) = ui.credential.account_id else {
        return;
    };
    ui.oauth.account = Some(core_github::User {
        login: ui.credential.login.clone().unwrap_or_default(),
        id,
        name: None,
    });
    ui.oauth
        .credential_ref
        .clone_from(&ui.credential.credential_ref);
    ui.oauth.open_from_github_mode = false;
    state.sync_oauth_refresh_repos();
}

#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use crate::{State, on_key, poll, view};

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    #[test]
    fn sync_panel_exposes_pat_auto_sync_and_conflict_actions() {
        let state = State::open_with(vec![crate::fixture::root()], true, false);
        let mut rt = Runtime::new(state, view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.poll = Some(poll);
        rt.frame(0.0);

        rt.update(|state, tx| state.open_sync_panel(tx));
        rt.frame(0.0);
        assert!(rt.find("sync:oauth:start").is_some());
        assert!(
            rt.find("sync:pat-field").is_none(),
            "the token path starts collapsed"
        );
        click(&mut rt, "sync:pat-toggle");
        assert!(rt.find("sync:pat-field").is_some());
        assert!(rt.find("sync:pat-submit").is_some());

        rt.update(|state, _| state.sync_ui.preview_demo());
        rt.frame(0.0);
        let initial_auto = rt.state.sync_ui.auto_sync;
        click(&mut rt, "sync:auto-sync");
        assert_eq!(rt.state.sync_ui.auto_sync, !initial_auto);

        let copy_path =
            "Pitches/Local LLMs make note-taking private again (conflict 2026-12-02).md".to_owned();
        rt.update(|state, _| {
            state.sync_ui.conflict = crate::sync::ConflictView {
                open: true,
                original_path: crate::PITCH_NOTE.to_owned(),
                copy_path,
                loading: false,
                resolving: false,
                diff: core_sync::diff_lines("old line\n", "new line\n", 3)
                    .hunks
                    .into_iter()
                    .flat_map(|hunk| hunk.lines)
                    .collect(),
                original_bytes: None,
                copy_bytes: None,
                error: None,
                notice: None,
            };
        });
        rt.frame(0.0);
        assert!(rt.find("sync:conflict").is_some());
        assert!(rt.find("sync:conflict-diff").is_some());
        assert!(rt.find("sync:conflict-keep").is_some());
        assert!(rt.find("sync:conflict-use-copy").is_some());

        click(&mut rt, "sync:conflict-back");
        assert!(!rt.state.sync_ui.conflict.open);
    }
}
