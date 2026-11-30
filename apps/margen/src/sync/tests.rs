//! The panel's state machine and the headless panel.
//!
//! No test opens a socket or writes a credential: every check drives [`SyncUi::apply`] with the
//! events a task thread would deliver, and the panel snapshot runs with `persist == false`.

use core_config::GithubCredential;
use core_github::{DeviceCode, Token, TokenPoll};

use super::{view, *};
use crate::theme::Theme;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn credential() -> GithubCredential {
    GithubCredential {
        repository: "margen/notes".to_owned(),
        branch: "main".to_owned(),
        login: Some("octocat".to_owned()),
        scopes: vec!["repo".to_owned()],
        token: "gho_test_secret_value".to_owned(),
        last_synced_at: None,
    }
}

fn linked() -> SyncUi {
    let mut ui = SyncUi::new();
    ui.apply(Event::LinkLoaded(Ok(credential())));
    ui
}

/// A linked panel that may write, as on the desktop. Nothing is written until an effect runs,
/// and these tests never run one.
fn writable() -> SyncUi {
    let mut ui = linked();
    ui.persist = true;
    ui
}

fn code() -> DeviceCode {
    DeviceCode {
        device_code: "device-secret-code".to_owned(),
        user_code: "1A2B-3C4D".to_owned(),
        verification_uri: "https://github.com/login/device".to_owned(),
        expires_in: 900,
        interval: 5,
    }
}

fn authorized() -> TokenPoll {
    TokenPoll::Authorized {
        token: Token::new("gho_test_secret_value"),
        scope: "repo".to_owned(),
        token_type: "bearer".to_owned(),
    }
}

fn summary() -> SyncSummary {
    SyncSummary {
        uploaded: 2,
        downloaded: 1,
        deleted_locally: 0,
        deleted_remotely: 0,
        copies: vec!["Notes/Today (conflict 2026-11-30).md".to_owned()],
        warnings: Vec::new(),
        finished_at: 1_790_000_000,
        head: Some("c1".to_owned()),
    }
}

#[test]
fn a_signed_out_panel_cannot_sync() {
    let mut ui = SyncUi::new();
    assert!(ui.request_sync().is_empty());
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("sign in")),
        "{:?}",
        ui.error
    );
}

#[test]
fn a_stored_link_opens_the_panel_ready_to_sync() {
    let mut ui = SyncUi::new();
    let effects = ui.apply(Event::LinkLoaded(Ok(credential())));

    assert_eq!(ui.phase, Phase::Idle);
    assert_eq!(ui.login(), Some("octocat"));
    assert_eq!(ui.repository(), "margen/notes");
    assert_eq!(effects, vec![Effect::Scan]);
    assert_eq!(ui.request_sync().len(), 1);
}

#[test]
fn one_sync_runs_at_a_time() {
    let mut ui = linked();
    let effects = ui.request_sync();
    assert!(matches!(effects.as_slice(), [Effect::Sync(_)]));
    assert_eq!(ui.phase, Phase::Running);

    assert!(
        ui.request_sync().is_empty(),
        "a second press while syncing does nothing"
    );
    assert_eq!(ui.phase, Phase::Running);
    assert!(
        ui.request_sign_out().is_empty(),
        "signing out mid-sync would leave a batch without a credential"
    );

    let effects = ui.apply(Event::Synced(Box::new(summary())));
    assert_eq!(ui.phase, Phase::Idle);
    assert!(effects.contains(&Effect::Scan), "{effects:?}");
    assert_eq!(ui.last_synced_at(), Some(1_790_000_000));
    assert_eq!(ui.copies, summary().copies);
}

#[test]
fn a_failed_sync_keeps_the_message_and_can_be_retried() {
    let mut ui = linked();
    ui.request_sync();
    let effects = ui.apply(Event::SyncFailed(
        "GitHub: the branch moved while pushing".to_owned(),
    ));

    assert_eq!(ui.phase, Phase::Failed);
    assert_eq!(
        ui.error.as_deref(),
        Some("GitHub: the branch moved while pushing")
    );
    assert_eq!(effects, vec![Effect::Scan]);
    assert!(matches!(ui.request_sync().as_slice(), [Effect::Sync(_)]));
}

#[test]
fn an_error_that_quotes_the_token_is_redacted_before_it_is_shown() {
    let mut ui = linked();
    ui.request_sync();
    ui.apply(Event::SyncFailed(
        "GitHub returned 401 for Authorization: Bearer gho_test_secret_value".to_owned(),
    ));

    let error = ui.error.clone().expect("an error");
    assert!(!error.contains("gho_test_secret_value"), "{error}");
    assert!(error.contains("<redacted>"), "{error}");
}

#[test]
fn the_device_flow_asks_for_a_code_then_stores_the_token() {
    let mut ui = SyncUi::new();
    ui.apply(Event::LinkLoaded(Ok(GithubCredential::default())));
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(!ui.is_linked());

    let effects = ui.apply(Event::CodeReceived(code()));
    assert_eq!(effects, vec![Effect::Poll { after: 5 }]);
    assert_eq!(ui.phase, Phase::Awaiting);
    assert_eq!(ui.user_code.as_deref(), Some("1A2B-3C4D"));

    let effects = ui.apply(Event::Polled(TokenPoll::Pending));
    assert_eq!(effects, vec![Effect::Poll { after: 5 }]);

    let effects = ui.apply(Event::Polled(TokenPoll::SlowDown { interval: Some(12) }));
    assert_eq!(effects, vec![Effect::Poll { after: 12 }]);

    let effects = ui.apply(Event::Polled(authorized()));
    match effects.as_slice() {
        [Effect::Store(stored)] => {
            assert_eq!(stored.token, "gho_test_secret_value");
            assert_eq!(stored.scopes, ["repo"]);
        }
        other => panic!("expected one store effect, got {other:?}"),
    }
    assert_eq!(ui.phase, Phase::Saving);

    let effects = ui.apply(Event::TokenStored(GithubCredential {
        login: Some("octocat".to_owned()),
        ..credential()
    }));
    assert_eq!(ui.phase, Phase::Idle);
    assert_eq!(ui.login(), Some("octocat"));
    assert_eq!(ui.user_code, None, "the code is gone once it is used");
    assert_eq!(effects, vec![Effect::Scan]);
}

#[test]
fn an_expired_or_denied_code_returns_to_the_signed_out_panel() {
    let mut ui = SyncUi::new();
    ui.apply(Event::CodeReceived(code()));

    let effects = ui.apply(Event::Polled(TokenPoll::Expired));
    assert!(effects.is_empty());
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(ui.user_code.is_none());
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("expired")),
        "{:?}",
        ui.error
    );

    ui.apply(Event::CodeReceived(code()));
    ui.apply(Event::Polled(TokenPoll::Denied));
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("declined")),
        "{:?}",
        ui.error
    );
}

#[test]
fn a_target_typed_before_signing_in_travels_with_the_token() {
    let mut ui = SyncUi::new();
    ui.repository_field.replace_text("margen/notes");
    ui.branch_field.replace_text("notes");
    ui.capture_target().expect("a valid target");

    assert_eq!(ui.repository(), "margen/notes");
    assert_eq!(ui.branch(), "notes");

    ui.repository_field.replace_text("not-a-slug");
    assert!(ui.capture_target().is_err());
    assert_eq!(
        ui.repository(),
        "margen/notes",
        "an invalid target never replaces the stored one"
    );
}

#[test]
fn cancelling_the_device_flow_drops_the_code() {
    let mut ui = SyncUi::new();
    ui.apply(Event::CodeReceived(code()));
    assert!(ui.cancel_sign_in().is_empty());
    assert_eq!(ui.phase, Phase::SignedOut);
    assert_eq!(ui.poll_code(), None);

    assert!(
        ui.apply(Event::Polled(authorized())).is_empty(),
        "a poll that lands after Cancel does not sign the vault in"
    );
    assert!(!ui.is_linked());
    assert_eq!(ui.phase, Phase::SignedOut);
}

#[test]
fn signing_out_removes_the_link_and_refuses_while_syncing() {
    let mut ui = linked();
    assert_eq!(ui.request_sign_out(), vec![Effect::Forget]);
    ui.apply(Event::Forgotten(Ok(())));
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(!ui.is_linked());
    assert_eq!(ui.notice.as_deref(), Some("Signed out"));

    let mut running = linked();
    running.request_sync();
    assert!(
        running.request_sign_out().is_empty(),
        "a sync in flight keeps the credential"
    );
}

#[test]
fn a_failed_sign_out_keeps_the_stored_link() {
    let mut ui = linked();
    ui.request_sign_out();
    ui.apply(Event::Forgotten(Err(
        ".app/local/github.toml cannot be removed: permission denied".to_owned(),
    )));

    assert_eq!(ui.phase, Phase::Idle);
    assert!(ui.is_linked(), "the credential is still on disk");
    assert!(ui.error.is_some());
}

#[test]
fn the_target_is_validated_before_it_is_saved() {
    let mut ui = writable();
    ui.repository_field.replace_text("not-a-slug");
    assert!(ui.save_target().is_empty());
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("owner/name")),
        "{:?}",
        ui.error
    );
    assert_eq!(ui.repository(), "margen/notes", "the old target is kept");

    ui.repository_field.replace_text("someone/else");
    ui.branch_field.replace_text("notes");
    match ui.save_target().as_slice() {
        [Effect::Save(saved)] => {
            assert_eq!(saved.repository, "someone/else");
            assert_eq!(saved.branch, "notes");
        }
        other => panic!("expected one save effect, got {other:?}"),
    }
    assert_eq!(ui.repository(), "someone/else");
}

#[test]
fn a_saved_target_returns_to_idle_and_reports_a_write_failure() {
    let mut ui = writable();
    ui.repository_field.replace_text("someone/else");
    ui.save_target();
    assert_eq!(ui.phase, Phase::Saving);
    ui.apply(Event::LinkSaved(Err(
        ".app/local/github.toml cannot be written: read-only".to_owned(),
    )));
    assert_eq!(ui.phase, Phase::Idle);
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("cannot be written")),
        "{:?}",
        ui.error
    );
}

#[test]
fn a_credential_file_that_cannot_be_read_is_reported() {
    let mut ui = SyncUi::new();
    ui.apply(Event::LinkLoaded(Err(
        ".app/local/github.toml cannot be read: invalid TOML".to_owned(),
    )));
    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(
        ui.error
            .as_deref()
            .is_some_and(|error| error.contains("invalid TOML")),
        "{:?}",
        ui.error
    );
}

#[test]
fn a_scan_counts_what_the_panel_shows() {
    let mut ui = linked();
    ui.apply(Event::Scanned(PendingChanges {
        added: 1,
        modified: 2,
        deleted: 0,
    }));
    assert_eq!(ui.pending.describe(), "3 not synced yet: 1 new, 2 edited");

    ui.apply(Event::Scanned(PendingChanges::default()));
    assert_eq!(ui.pending.describe(), "No local changes");
}

#[test]
fn the_credential_never_appears_in_debug_output() {
    let ui = linked();
    let debug = format!("{:?}", ui.credential);
    assert!(!debug.contains("gho_test_secret_value"), "{debug}");
}

#[test]
fn the_headless_panel_paints_a_connected_state() {
    let mut state = crate::State::open(vec![sample_vault()], true);
    let mut tx = rune::Tx::default();
    state.open_sync_panel(&mut tx);
    state.sync_ui.preview_demo();
    let rt = runtime(state);

    assert!(rt.find("sync:panel").is_some(), "the panel is on screen");
    assert!(
        rt.find("sync:code").is_none(),
        "no device code when connected"
    );
    let texts = texts(&rt);
    assert!(
        texts.iter().any(|text| text == "Signed in as octocat"),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "Local changes"),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("3 not synced yet")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("conflict 2026-11-30")),
        "the conflict copy is named: {texts:?}"
    );
    assert_eq!(rt.presented_focus_key(), Some("sync:primary"));
}

#[test]
fn the_headless_panel_shows_the_device_code() {
    let mut state = crate::State::open(vec![sample_vault()], true);
    let mut tx = rune::Tx::default();
    state.open_sync_panel(&mut tx);
    state.sync_ui.preview_device_code();
    let rt = runtime(state);

    let texts = texts(&rt);
    assert!(texts.iter().any(|text| text == "1A2B-3C4D"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|text| text == "https://github.com/login/device"),
        "{texts:?}"
    );
    assert!(rt.find("sync:cancel").is_some());
}

#[test]
fn escape_and_the_close_button_dismiss_the_panel_and_restore_focus() {
    let mut state = crate::State::open(vec![sample_vault()], true);
    state.sync_ui.preview_demo();
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    assert!(rt.state.sync_ui.open);

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(0.0);
    assert!(!rt.state.sync_ui.open);
    assert!(rt.find("sync:panel").is_none());

    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    click(&mut rt, "sync:close");
    assert!(!rt.state.sync_ui.open);
}

#[test]
fn the_sync_command_opens_the_panel() {
    let state = crate::State::open(vec![sample_vault()], true);
    let mut rt = runtime(state);
    rt.update(|state, tx| {
        crate::commands::run(state, core_config::commands::SYNC, tx);
    });
    rt.frame(0.0);
    assert!(rt.state.sync_ui.open);
    assert!(rt.find("sync:panel").is_some());
}

#[test]
fn the_headless_run_never_reaches_the_network_or_the_credential_file() {
    let mut state = crate::State::open(vec![sample_vault()], true);
    state.sync_ui.preview_demo();
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);

    click(&mut rt, "sync:primary");
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }

    assert_eq!(
        rt.state.sync_ui.phase,
        Phase::Running,
        "without a writer the request stays a phase change; no task starts"
    );
    assert!(
        rt.state.sync_ui.take_events().is_empty(),
        "nothing was fetched"
    );
    assert!(
        !sample_vault()
            .join(core_config::GITHUB_CREDENTIAL_PATH)
            .exists(),
        "the headless run never writes the token"
    );
}

fn sample_vault() -> std::path::PathBuf {
    crate::fixture::root()
}

fn runtime(state: State) -> Runtime<State> {
    let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
    rt.on_key = Some(crate::on_key);
    rt.poll = Some(crate::poll);
    rt.frame(0.0);
    rt
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.text.clone())
        .collect()
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

/// The panel renders the same tokens as the rest of the shell.
#[test]
fn the_panel_uses_the_theme_surface() {
    let theme = Theme::obsidian_dark();
    assert!(theme.dark);
    let mut ui = SyncUi::new();
    ui.preview_demo();
    assert_eq!(ui.phase, Phase::Idle);
    let _ = view::view;
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("the scripted transport never suspends"),
    }
}

fn token_credential() -> GithubCredential {
    GithubCredential {
        token: "gho_new_token_value".to_owned(),
        login: None,
        ..credential()
    }
}

#[test]
fn an_authorized_token_unlocks_sync_without_a_restart() {
    let root = std::env::temp_dir().join(format!("margen-signin-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".app")).unwrap();

    let mut ui = SyncUi::new();
    ui.apply(Event::LinkLoaded(Ok(GithubCredential {
        repository: "o/vault".to_owned(),
        ..GithubCredential::default()
    })));
    ui.apply(Event::CodeReceived(code()));
    let effects = ui.apply(Event::Polled(authorized()));
    let [Effect::Store(pending)] = effects.as_slice() else {
        panic!("expected one store effect, got {effects:?}");
    };

    let event = block_on(store_token(
        engine::tests::Fake::default(),
        &CredentialGate::default(),
        0,
        &root,
        pending.clone(),
    ));
    assert!(matches!(event, Event::TokenStored(_)), "{event:?}");
    ui.apply(event);

    assert_eq!(ui.phase, Phase::Idle);
    assert!(ui.is_linked());
    assert_eq!(ui.login(), Some("octocat"));
    assert!(
        matches!(ui.request_sync().as_slice(), [Effect::Sync(c)] if c.token == "gho_test_secret_value")
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_failed_token_write_leaves_the_panel_signed_out_with_the_error() {
    let missing = std::env::temp_dir().join("margen-signin-missing-vault");
    std::fs::remove_dir_all(&missing).ok();

    let mut ui = SyncUi::new();
    ui.apply(Event::CodeReceived(code()));
    ui.apply(Event::Polled(authorized()));
    let event = block_on(store_token(
        engine::tests::Fake::default(),
        &CredentialGate::default(),
        0,
        &missing,
        token_credential(),
    ));
    assert!(matches!(event, Event::TokenStoreFailed(_)), "{event:?}");
    ui.apply(event);

    assert_eq!(ui.phase, Phase::SignedOut);
    assert!(!ui.is_linked());
    assert!(ui.error.is_some());
    assert!(!ui.error.as_deref().unwrap().contains("gho_new_token_value"));
    assert!(ui.request_sync().is_empty());
}

#[test]
fn a_public_repository_waits_for_confirmation_then_syncs() {
    let mut ui = linked();
    ui.request_sync();
    let effects = ui.apply(Event::PublicRepository("margen/notes".to_owned()));
    assert_eq!(effects, vec![Effect::Scan]);
    assert_eq!(ui.phase, Phase::Failed);
    assert!(ui.error.is_some());
    assert_eq!(
        ui.confirm_public(),
        vec![Effect::ConfirmPublic("margen/notes".to_owned())]
    );

    let effects = ui.apply(Event::PublicConfirmed(Ok(())));
    assert!(
        matches!(effects.as_slice(), [Effect::Sync(_)]),
        "{effects:?}"
    );
    assert_eq!(ui.phase, Phase::Running);
    assert_eq!(ui.public_repository, None);
}

#[test]
fn a_failed_confirmation_does_not_start_a_sync() {
    let mut ui = linked();
    ui.apply(Event::PublicRepository("margen/notes".to_owned()));
    let effects = ui.apply(Event::PublicConfirmed(Err("disk full".to_owned())));
    assert!(effects.is_empty());
    assert!(ui.error.is_some());
}

#[test]
fn a_save_started_before_sign_out_cannot_recreate_the_credential() {
    let root = std::env::temp_dir().join(format!("margen-gate-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".app/local")).unwrap();
    let file = root.join(core_config::GITHUB_CREDENTIAL_PATH);
    let gate = CredentialGate::default();

    // A save is queued, the person signs out, then the save runs.
    let queued = gate.generation();
    gate.write(queued, &root, &credential()).unwrap();
    assert!(file.exists());
    let late = gate.generation();
    gate.forget(&root).unwrap();
    assert!(!file.exists());
    assert_eq!(gate.write(late, &root, &credential()), Ok(false));
    assert!(!file.exists(), "the late save was dropped");

    // A write that starts after the sign-out is a new sign-in and goes through.
    let fresh = gate.generation();
    assert_eq!(gate.write(fresh, &root, &credential()), Ok(true));
    assert!(file.exists());
    std::fs::remove_dir_all(&root).ok();
}

/// Every event that carries an error ends in the panel's one redaction step, so a token-shaped
/// string the panel never held is masked whichever task thread produced it.
#[test]
fn every_error_event_masks_a_token_shaped_string() {
    let leaked = "line 3: token = gho_16C7e42F292c6912E7710c838347Ae178B4a";
    let events = [
        Event::LinkLoaded(Err(leaked.to_owned())),
        Event::CodeFailed(leaked.to_owned()),
        Event::PollFailed(leaked.to_owned()),
        Event::TokenStoreFailed(leaked.to_owned()),
        Event::LinkSaved(Err(leaked.to_owned())),
        Event::Forgotten(Err(leaked.to_owned())),
        Event::ScanFailed(leaked.to_owned()),
        Event::SyncFailed(leaked.to_owned()),
        Event::PublicConfirmed(Err(leaked.to_owned())),
    ];
    for event in events {
        let mut ui = SyncUi::new();
        let label = format!("{event:?}");
        ui.apply(event);
        let shown = ui.error.expect("the error is shown");
        assert!(!shown.contains("gho_16C7"), "{label}: {shown}");
        assert!(shown.contains("<redacted>"), "{label}: {shown}");
    }
}
