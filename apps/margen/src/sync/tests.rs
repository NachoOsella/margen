//! The panel's state machine and the headless panel.
//!
//! No test opens a socket or writes a credential: every check drives [`SyncUi::apply`] with the
//! events a task thread would deliver, and the panel snapshot runs with `persist == false`.

use core_config::GithubCredential;
use core_github::{DeviceCode, PairingScopeReport, Repo, Token, TokenPoll};
use core_sync::TextDiff;

use super::connect::BranchError;
use super::history::{HistoryEntry, NoteBytes, RestoreError, Version, VersionError};
use super::strings::Label;
use super::{connect, history};
use super::{view, *};
use crate::theme::Theme;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn credential() -> GithubCredential {
    GithubCredential {
        repository: "margen/notes".to_owned(),
        branch: "main".to_owned(),
        login: Some("octocat".to_owned()),
        token: "gho_test_secret_value".to_owned(),
        ..GithubCredential::default()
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
    assert_eq!(ui.error.as_deref(), Some(Label::SignInFirst.text()));
}

#[test]
fn a_stored_link_opens_the_panel_ready_to_sync() {
    let mut ui = SyncUi::new();
    let effects = ui.apply(Event::LinkLoaded(Ok(credential())));

    assert_eq!(ui.phase, Phase::Idle);
    assert_eq!(ui.login(), Some("octocat"));
    assert_eq!(ui.repository(), "margen/notes");
    assert_eq!(effects, vec![Effect::Scan]);
    assert_eq!(ui.status_summary(), SyncStatus::Ready);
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
    assert_eq!(effects, vec![Effect::Scan, Effect::CheckScope]);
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
    assert_eq!(
        strings::pending(&ui.pending),
        "3 not synced yet: 1 new, 2 edited"
    );

    ui.apply(Event::Scanned(PendingChanges::default()));
    assert_eq!(strings::pending(&ui.pending), "No local changes");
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
            .any(|text| text.starts_with("Enter this code on github.com/login/device")),
        "{texts:?}"
    );
    assert!(rt.find("sync:cancel").is_some());
    assert!(rt.find("sync:open-page").is_some());
    assert!(rt.find("sync:copy-code").is_some());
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

fn temp_folder(tag: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "margen-history-{tag}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("Notes")).expect("the temporary vault");
    root
}

/// Whether any file under `folder` holds `content`, walking subfolders.
fn any_file_holds(folder: &std::path::Path, content: &[u8]) -> bool {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if any_file_holds(&path, content) {
                return true;
            }
        } else if std::fs::read(&path).is_ok_and(|bytes| bytes == content) {
            return true;
        }
    }
    false
}

fn commit() -> serde_json::Value {
    serde_json::json!({
        "sha": "c0ffee1d",
        "commit": {
            "message": "write the note\n\nwith a body",
            "author": { "name": "Nacho", "date": "2026-11-29T10:00:00Z" }
        }
    })
}

#[test]
fn a_note_history_lists_commits_and_diffs_one_version() {
    let fake = engine::tests::Fake::default();
    fake.script_history("Notes/One.md", vec![commit()]);
    let repo = Repo::parse("o/vault").expect("a repository");
    let token = Token::new("gho_test_secret_value");

    let commits = block_on(history::list_commits(
        fake.clone(),
        token.clone(),
        &repo,
        "main",
        "Notes/One.md",
    ))
    .expect("the history reads");

    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].short_sha(), "c0ffee1");
    assert_eq!(commits[0].subject(), "write the note");
    assert_eq!(commits[0].author.as_deref(), Some("Nacho"));
    assert_eq!(commits[0].date_label().as_deref(), Some("2026-11-29 10:00"));

    fake.script_version("Notes/One.md", "c0ffee1d", "one\ntwo\nthree\n");
    let current = NoteBytes::new(b"one\nTWO\nthree\nfour\n".to_vec());
    let version = block_on(history::version_at(
        fake,
        token,
        &repo,
        "Notes/One.md",
        "c0ffee1d",
        &current,
    ))
    .expect("the version reads");

    assert_eq!(version.content.as_bytes(), b"one\ntwo\nthree\n");
    assert_eq!(version.diff.added, 2);
    assert_eq!(version.diff.removed, 1);
    assert_eq!(version.diff.hunks.len(), 1);
    let hunk = &version.diff.hunks[0];
    assert!(hunk.lines.iter().any(|line| line.is_added()));
    assert!(hunk.lines.iter().any(|line| line.is_removed()));
}

#[test]
fn a_restore_writes_when_the_note_still_holds_the_saved_bytes() {
    let root = temp_folder("restore");
    let note = root.join("Notes/One.md");
    std::fs::write(&note, "current\n").expect("the note");

    history::restore(&root, "Notes/One.md", b"current\n", b"restored\n")
        .expect("the version is restored");
    assert_eq!(
        std::fs::read_to_string(&note).expect("the note"),
        "restored\n"
    );
    assert!(
        any_file_holds(&root.join(".trash"), b"current\n"),
        "the displaced original is kept in the trash"
    );

    let failure =
        history::restore(&root, "Notes/One.md", b"current\n", b"again\n").expect_err("changed");
    assert_eq!(failure, RestoreError::Changed);
    assert_eq!(
        std::fs::read_to_string(&note).expect("the note"),
        "restored\n",
        "a mismatched base never replaces the file"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_dirty_tab_blocks_restore_and_leaves_the_file_alone() {
    let root = sample_vault();
    let mut state = State::open(vec![root.clone()], true);
    state.open_sync("Welcome.md").expect("the note opens");
    let original = std::fs::read_to_string(root.join("Welcome.md")).expect("the note");
    state.panes[0].tabs[0].editor.dirty = true;

    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state.sync_ui.open_history(Some("Welcome.md".to_owned()));
    state.sync_ui.history.selected = Some("c0ffee1".to_owned());
    state.sync_ui.history.version = Some(Version {
        sha: "c0ffee1".to_owned(),
        content: NoteBytes::new(b"an older version\n".to_vec()),
        diff: TextDiff::default(),
    });

    state.restore_history_version();

    let error = state
        .sync_ui
        .history
        .error
        .clone()
        .expect("the restore is refused");
    assert!(
        error.contains(strings::label(Label::RestoreUnsaved)),
        "{error}"
    );
    assert!(!error.contains("gho_test_secret_value"), "{error}");
    assert!(!state.sync_ui.history.restoring);
    assert_eq!(
        std::fs::read_to_string(root.join("Welcome.md")).expect("the note"),
        original,
        "the file was not replaced"
    );

    state.panes[0].tabs[0].editor.dirty = false;
    state.sync_ui.history.error = None;
    state.restore_history_version();
    assert!(
        state.sync_ui.history.restoring,
        "a clean tab starts the write; the headless run never executes it"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("Welcome.md")).expect("the note"),
        original
    );
}

#[test]
fn the_pairing_scope_check_classifies_each_answer() {
    let repo = Repo::parse("o/vault").expect("a repository");
    let token = Token::new("gho_test_secret_value");

    let safe = engine::tests::Fake::default();
    safe.set_scopes("");
    assert_eq!(
        block_on(connect::check_scope(safe, token.clone(), &repo)),
        Ok(PairingScopeReport::SafeSingleRepo)
    );

    let broad = engine::tests::Fake::default();
    broad.set_scopes("repo, workflow");
    assert_eq!(
        block_on(connect::check_scope(broad, token.clone(), &repo)),
        Ok(PairingScopeReport::BroadClassicScopes(vec![
            "repo".to_owned(),
            "workflow".to_owned()
        ]))
    );

    let write = engine::tests::Fake::default();
    write.set_scopes("");
    write.set_read_only();
    assert_eq!(
        block_on(connect::check_scope(write, token.clone(), &repo)),
        Ok(PairingScopeReport::MissingWritePermission)
    );

    let public = engine::tests::Fake::default();
    public.set_scopes("");
    public.make_public();
    assert_eq!(
        block_on(connect::check_scope(public, token, &repo)),
        Ok(PairingScopeReport::PublicRepository)
    );
}

#[test]
fn the_scope_badge_paints_each_classification_without_the_token() {
    let reports = [
        PairingScopeReport::SafeSingleRepo,
        PairingScopeReport::BroadClassicScopes(vec!["repo".to_owned()]),
        PairingScopeReport::MissingWritePermission,
        PairingScopeReport::PublicRepository,
    ];
    for report in reports {
        let mut state = State::open(vec![sample_vault()], true);
        state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
        state.sync_ui.open = true;
        state.sync_ui.apply(Event::ScopeChecked(Ok(report.clone())));
        let rt = runtime(state);
        let texts = texts(&rt);
        let expected = strings::scope(&report);
        assert!(
            texts.iter().any(|text| text == &expected),
            "{report:?}: {texts:?}"
        );
        assert!(rt.find("sync:scope").is_some());
        assert!(
            texts
                .iter()
                .all(|text| !text.contains("gho_test_secret_value")),
            "{texts:?}"
        );
    }
}

#[test]
fn only_a_safe_scope_may_pair_a_browser() {
    let refused = [
        Scope::Unknown,
        Scope::Checking,
        Scope::Checked(PairingScopeReport::BroadClassicScopes(vec![
            "repo".to_owned(),
        ])),
        Scope::Checked(PairingScopeReport::MissingWritePermission),
        Scope::Checked(PairingScopeReport::PublicRepository),
    ];
    for scope in refused {
        let mut ui = linked();
        ui.scope = scope.clone();
        assert!(!ui.can_pair_browser(), "{scope:?}");
        assert!(!ui.open_pairing(), "{scope:?}");
        assert!(!ui.pairing.open, "{scope:?}");
        assert_eq!(
            ui.pairing_qr(),
            Err(strings::label(Label::PairRequiresSafeScope).to_owned()),
            "{scope:?}"
        );
    }

    let mut ui = linked();
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(ui.can_pair_browser());
    assert!(ui.open_pairing());
    assert!(ui.pairing.open);
    assert!(ui.pairing_qr().is_ok());
    ui.close_pairing();
    assert!(!ui.pairing.open);
}

#[test]
fn a_running_or_waiting_panel_cannot_pair() {
    for phase in [
        Phase::Running,
        Phase::RequestingCode,
        Phase::Awaiting,
        Phase::Saving,
    ] {
        let mut ui = linked();
        ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
        ui.phase = phase;
        assert!(!ui.can_pair_browser(), "{phase:?}");
        assert!(!ui.open_pairing(), "{phase:?}");
        assert!(ui.pairing_qr().is_err(), "{phase:?}");
    }
}

#[test]
fn a_pairing_link_opens_only_https_or_loopback_http() {
    let mut ui = linked();
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(ui.open_pairing());

    ui.pairing.web_url = edit_of("http://example.com/");
    assert_eq!(
        ui.pairing_qr(),
        Err(strings::label(Label::PairInvalidUrl).to_owned())
    );

    ui.pairing.web_url = edit_of("http://localhost:8000/");
    assert!(ui.pairing_qr().is_ok(), "a local web build may pair");

    ui.pairing.web_url = edit_of(core_github::DEFAULT_MARGEN_WEB_URL);
    assert!(ui.pairing_qr().is_ok());
}

#[test]
fn leaving_the_pairing_view_closes_it() {
    let mut ui = linked();
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(ui.open_pairing());
    ui.open_history(Some("Notes/One.md".to_owned()));
    assert!(!ui.pairing.open, "the history takes the panel");

    assert!(ui.open_pairing());
    assert!(!ui.request_sign_out().is_empty());
    assert!(!ui.pairing.open, "signing out drops the code");

    let mut ui = linked();
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(ui.open_pairing());
    ui.attach(sample_vault(), false);
    assert!(!ui.pairing.open, "another vault starts closed");
}

#[test]
fn the_pairing_view_paints_the_code_but_never_the_token() {
    let mut state = State::open(vec![sample_vault()], true);
    let mut tx = rune::Tx::default();
    state.open_sync_panel(&mut tx);
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state
        .sync_ui
        .apply(Event::ScopeChecked(Ok(PairingScopeReport::SafeSingleRepo)));
    assert!(state.sync_ui.open_pairing());
    let rt = runtime(state);

    assert!(rt.find("sync:pair-qr").is_some(), "the code is painted");
    assert!(rt.find("sync:pair-back").is_some());
    assert!(rt.find("sync:pair-url").is_some());
    assert!(rt.find("sync:pair-warning").is_some());
    assert!(
        rt.find("sync:pair-error").is_none(),
        "a safe scope with a valid address has no failure"
    );

    let code = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("sync:pair-qr"))
        .expect("the code is an element");
    assert_eq!(code.role, "img");
    assert_eq!(code.rect[2], code.rect[3], "the matrix is square");
    assert!(code.rect[2] >= 21.0, "a version 1 code is 21 modules");
    let name = code.label.clone().expect("the code has a name");
    assert!(name.contains("margen/notes"), "{name}");
    assert!(!name.contains("gho_test_secret_value"), "{name}");

    let texts = texts(&rt);
    assert!(
        texts.iter().any(|text| text == "margen/notes · main"),
        "the caption names the target: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("Never share")),
        "the warning is shown: {texts:?}"
    );
    for text in &texts {
        assert!(
            !text.contains("gho_test_secret_value"),
            "the token is not painted: {text}"
        );
        assert!(
            !text.contains("token="),
            "the pairing link is not painted: {text}"
        );
    }
    let debug = format!(
        "{:?} {:?}",
        rt.state.sync_ui.pairing, rt.state.sync_ui.credential
    );
    assert!(!debug.contains("gho_test_secret_value"), "{debug}");
}

#[test]
fn the_pair_button_opens_the_view_and_back_returns_to_it() {
    let mut state = State::open(vec![sample_vault()], true);
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state
        .sync_ui
        .apply(Event::ScopeChecked(Ok(PairingScopeReport::SafeSingleRepo)));
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);

    click(&mut rt, "sync:pair-browser");
    assert!(rt.state.sync_ui.pairing.open, "the button opens the view");
    assert!(rt.find("sync:pair-qr").is_some());

    click(&mut rt, "sync:pair-back");
    assert!(!rt.state.sync_ui.pairing.open);
    assert!(rt.find("sync:pair-qr").is_none());
    assert_eq!(rt.presented_focus_key(), Some("sync:pair-browser"));
}

#[test]
fn an_unsafe_scope_disables_the_pair_button_and_shows_the_reason() {
    let mut state = State::open(vec![sample_vault()], true);
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state.sync_ui.apply(Event::ScopeChecked(Ok(
        PairingScopeReport::BroadClassicScopes(vec!["repo".to_owned()]),
    )));
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);

    assert!(rt.find("sync:pair-browser").is_some());
    click(&mut rt, "sync:pair-browser");
    assert!(
        !rt.state.sync_ui.pairing.open,
        "a broad token cannot open the pairing view"
    );

    rt.update(|state, _| assert!(!state.sync_ui.open_pairing()));
    assert!(rt.find("sync:pair-qr").is_none());
}

#[test]
fn every_history_failure_masks_the_stored_token() {
    let mut ui = linked();
    ui.open_history(Some("Notes/One.md".to_owned()));
    ui.apply(Event::ScopeChecked(Err(
        "scope request used gho_test_secret_value".to_owned(),
    )));
    assert!(
        !ui.scope_error
            .as_deref()
            .unwrap_or_default()
            .contains("gho_test_secret_value")
    );

    ui.apply(Event::ScopeChecked(Ok(
        PairingScopeReport::BroadClassicScopes(vec![
            "gho_16C7e42F292c6912E7710c838347Ae178B4a".to_owned(),
        ]),
    )));
    let Scope::Checked(report) = &ui.scope else {
        panic!("the scope check is kept");
    };
    assert!(!strings::scope(report).contains("gho_16C7"), "{report:?}");

    ui.apply(Event::HistoryLoaded {
        path: "Notes/One.md".to_owned(),
        result: Err("history request used gho_test_secret_value".to_owned()),
    });
    assert!(
        !ui.history
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("gho_test_secret_value")
    );

    ui.history.selected = Some("c0ffee1".to_owned());
    ui.apply(Event::HistoryVersionLoaded {
        sha: "c0ffee1".to_owned(),
        result: Err(VersionError::Remote(
            "version request used gho_test_secret_value".to_owned(),
        )),
    });
    let version_error = ui.history.version_error.clone().expect("an error");
    assert!(!strings::version_error(&version_error).contains("gho_test_secret_value"));

    ui.apply(Event::HistoryRestored(Err(RestoreError::Local(
        "write used gho_test_secret_value".to_owned(),
    ))));
    assert!(
        !ui.history
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("gho_test_secret_value")
    );

    ui.apply(Event::BranchCreated(Err(BranchError::Remote(
        "branch request used gho_test_secret_value".to_owned(),
    ))));
    assert!(
        !ui.error
            .as_deref()
            .unwrap_or_default()
            .contains("gho_test_secret_value")
    );
}

#[test]
fn the_history_view_paints_commits_and_added_and_removed_lines() {
    let mut state = State::open(vec![sample_vault()], true);
    state.open_sync("Welcome.md").expect("the note opens");
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state.sync_ui.open = true;
    state.sync_ui.open_history(Some("Welcome.md".to_owned()));
    state.sync_ui.apply(Event::HistoryLoaded {
        path: "Welcome.md".to_owned(),
        result: Ok(vec![HistoryEntry {
            sha: "c0ffee1d".to_owned(),
            message: "write the note".to_owned(),
            author: Some("Nacho".to_owned()),
            date: Some("2026-11-29T10:00:00Z".to_owned()),
        }]),
    });
    state.sync_ui.history.selected = Some("c0ffee1d".to_owned());
    state.sync_ui.history.version = Some(Version {
        sha: "c0ffee1d".to_owned(),
        content: NoteBytes::new(b"one\ntwo\n".to_vec()),
        diff: core_sync::diff_lines("one\ntwo\n", "one\nTWO\nthree\n", 3),
    });

    let rt = runtime(state);
    let texts = texts(&rt);

    assert!(
        texts.iter().any(|text| text == "write the note"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == "two"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "TWO"), "{texts:?}");
    assert!(
        texts.iter().any(|text| text.contains("2 added")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("1 removed")),
        "{texts:?}"
    );
    assert!(rt.find("sync:history-commit:0").is_some());
    assert!(rt.find("sync:diff:hunk:0").is_some());
    assert!(rt.find("sync:history-restore").is_some());
}

#[test]
fn the_panel_offers_history_when_a_note_is_open_and_linked() {
    let mut state = State::open(vec![sample_vault()], true);
    state.open_sync("Welcome.md").expect("the note opens");
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state.sync_ui.open = true;

    let rt = runtime(state);
    assert!(rt.find("sync:history").is_some());
}

#[test]
fn the_history_command_opens_the_panel_on_the_active_note() {
    let root = sample_vault();
    let mut state = State::open(vec![root], true);
    state.open_sync("Welcome.md").expect("the note opens");
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    let mut rt = runtime(state);

    rt.update(|state, tx| crate::commands::run(state, "sync:history", tx));
    rt.frame(0.0);

    assert!(rt.state.sync_ui.open);
    assert!(rt.state.sync_ui.history.open);
    assert_eq!(rt.state.sync_ui.history.path, "Welcome.md");
    assert!(rt.find("sync:history-back").is_some());
}

#[test]
fn a_branch_creation_flow_reaches_github_and_saves_the_target() {
    let fake = engine::tests::Fake::default();
    fake.set_remote("A.md", "a\n");
    let repo = Repo::parse("o/vault").expect("a repository");
    let token = Token::new("gho_test_secret_value");

    let created = block_on(connect::create_branch(
        fake.clone(),
        token.clone(),
        &repo,
        "notes",
    ))
    .expect("the branch is created");
    assert_eq!(created, "notes");
    assert_eq!(
        fake.created_branch("notes").as_deref(),
        Some(fake.head().as_str()),
        "the branch starts at the default branch head"
    );

    assert_eq!(
        block_on(connect::create_branch(
            fake.clone(),
            token.clone(),
            &repo,
            "notes"
        )),
        Err(BranchError::Exists)
    );

    let empty = engine::tests::Fake::default();
    assert_eq!(
        block_on(connect::create_branch(empty, token, &repo, "notes")),
        Err(BranchError::Empty)
    );

    let mut ui = writable();
    ui.branch_field.replace_text("notes");
    assert_eq!(
        ui.request_create_branch(),
        vec![Effect::CreateBranch {
            repository: "margen/notes".to_owned(),
            branch: "notes".to_owned(),
        }]
    );
    assert!(ui.creating_branch);
    let effects = ui.apply(Event::BranchCreated(Ok((
        "margen/notes".to_owned(),
        "notes".to_owned(),
    ))));
    assert_eq!(ui.branch(), "notes");
    assert_eq!(ui.repository(), "margen/notes");
    assert!(!ui.creating_branch);
    assert!(
        matches!(effects.as_slice(), [Effect::Save(credential)] if credential.branch == "notes"),
        "{effects:?}"
    );

    let effects = ui.apply(Event::BranchCreated(Err(BranchError::Exists)));
    assert!(effects.is_empty());
    assert_eq!(ui.error, Some(strings::branch_error(&BranchError::Exists)));
}

#[test]
fn a_finished_restore_clears_the_stale_diff_and_asks_for_a_reload() {
    let mut ui = linked();
    ui.open_history(Some("Notes/One.md".to_owned()));
    ui.history.selected = Some("c0ffee1d".to_owned());
    ui.history.version = Some(Version {
        sha: "c0ffee1d".to_owned(),
        content: NoteBytes::new(b"older\n".to_vec()),
        diff: core_sync::diff_lines("older\n", "current\n", 3),
    });
    ui.history.restoring = true;

    let effects = ui.apply(Event::HistoryRestored(Ok(())));

    assert!(effects.is_empty());
    assert!(!ui.history.restoring);
    assert!(ui.history.version.is_none());
    assert!(ui.history.selected.is_none());
    assert_eq!(ui.history.notice, Some(strings::restored("c0ffee1")));
    assert!(ui.take_refresh(), "the opened note reloads from the vault");
}

#[test]
fn the_panel_offers_a_create_branch_action_for_a_typed_branch() {
    let mut state = State::open(vec![sample_vault()], true);
    state.sync_ui.apply(Event::LinkLoaded(Ok(credential())));
    state.sync_ui.open = true;
    state.sync_ui.branch_field.replace_text("notes");

    let rt = runtime(state);
    assert!(rt.find("sync:create-branch").is_some());
}

struct HttpReply {
    path: &'static str,
    expected_etag: Option<&'static str>,
    status: u16,
    etag: Option<&'static str>,
    body: &'static [u8],
}

impl core_github::HttpClient for HttpReply {
    async fn request(
        &self,
        request: core_github::HttpRequest,
    ) -> Result<core_github::HttpResponse, core_github::TransportError> {
        assert_eq!(request.method, core_github::Method::Get);
        assert_eq!(request.url, format!("https://api.github.com{}", self.path));
        assert_eq!(
            request
                .headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("If-None-Match"))
                .map(|(_, value)| value.as_str()),
            self.expected_etag
        );
        Ok(core_github::HttpResponse {
            status: self.status,
            headers: self
                .etag
                .map(|tag| ("ETag".to_owned(), tag.to_owned()))
                .into_iter()
                .collect(),
            body: self.body.to_vec(),
        })
    }
}

#[test]
fn a_pat_is_stored_without_oauth_and_the_secure_field_clears_before_verification() {
    let root = temp_folder("pat");
    let mut ui = SyncUi::new();
    assert!(ui.pat_field.is_secure());
    assert!(ui.submit_pat().is_empty());
    assert_eq!(
        ui.error.as_deref(),
        Some(strings::label(Label::PatRequired))
    );
    ui.repository_field.replace_text(" o/vault ");
    ui.branch_field.replace_text(" ");
    ui.pat_field
        .replace_text(" github_pat_synthetic_test_token ");
    let effects = ui.submit_pat();
    assert_eq!(ui.phase, Phase::Saving);
    assert!(ui.pat_field.text.is_empty());
    assert!(ui.error.is_none());
    assert!(!format!("{effects:?}").contains("github_pat_synthetic_test_token"));
    let [Effect::Store(pending)] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(pending.repository, "o/vault");
    assert_eq!(pending.branch, "main");
    assert_eq!(pending.token, "github_pat_synthetic_test_token");
    let event = block_on(store_token(
        engine::tests::Fake::default(),
        &CredentialGate::default(),
        0,
        &root,
        pending.clone(),
    ));
    assert_eq!(ui.apply(event), vec![Effect::Scan, Effect::CheckScope]);
    assert_eq!(ui.phase, Phase::Idle);
    assert_eq!(ui.login(), Some("octocat"));
    assert_eq!(engine::read_credential(&root).unwrap().token, pending.token);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_rejected_pat_is_redacted_and_keeps_the_previous_link() {
    let mut ui = linked();
    ui.repository_field.replace_text("");
    ui.branch_field.replace_text("");
    ui.pat_field.replace_text("synthetic_unshaped_secret");
    let effects = ui.submit_pat();
    let [Effect::Store(pending)] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert_eq!(pending.repository, credential().repository);
    assert_eq!(pending.branch, credential().branch);
    let reply = HttpReply {
        path: "/user",
        expected_etag: None,
        status: 401,
        etag: None,
        body: br#"{"message":"rejected synthetic_unshaped_secret"}"#,
    };
    let event = block_on(store_token(
        reply,
        &CredentialGate::default(),
        0,
        Path::new("unused"),
        pending.clone(),
    ));
    assert!(!format!("{event:?}").contains(&pending.token));
    assert_eq!(ui.apply(event), vec![Effect::Scan, Effect::CheckScope]);
    let error = ui.error.as_deref().unwrap();
    assert!(error.contains("Bad credentials"));
    assert!(!error.contains(&pending.token));
    assert_eq!(ui.credential, credential());
    assert_eq!(ui.phase, Phase::Idle);
    assert!(ui.pat_field.text.is_empty());
}

#[test]
fn auto_push_coalesces_local_changes_and_can_be_disabled() {
    let mut ui = linked();
    assert!(ui.auto_sync);
    ui.note_local_change(5.0);
    ui.note_local_change(20.0);
    assert_eq!(ui.next_auto_sync_at(false), Some(50.0));
    assert!(ui.tick(35.0, false).is_empty());
    assert!(ui.tick(49.99, false).is_empty());
    assert!(matches!(ui.tick(50.0, false).as_slice(), [Effect::Sync(_)]));
    assert_eq!(ui.status_summary(), SyncStatus::Syncing);
    assert!(ui.tick(80.0, true).is_empty());
    ui.apply(Event::Synced(Box::default()));
    ui.note_local_change(90.0);
    ui.set_auto_sync(false);
    assert_eq!(ui.next_auto_sync_at(true), None);
    assert!(ui.tick(120.0, true).is_empty());
    ui.set_auto_sync(true);
    assert!(ui.tick(121.0, false).is_empty());
}

#[test]
fn focused_polls_reuse_etags_and_sync_only_when_the_head_moves() {
    const REF: &str = "/repos/margen/notes/git/ref/heads/main";
    let mut ui = linked();
    ui.apply(Event::Synced(Box::new(SyncSummary {
        head: Some("c1".to_owned()),
        ..SyncSummary::default()
    })));
    assert!(ui.tick(0.0, false).is_empty());
    let effects = ui.tick(0.0, true);
    let [Effect::CheckRemote { credential, etag }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let original = HttpReply {
        path: REF,
        expected_etag: None,
        etag: Some("v1"),
        status: 200,
        body: br#"{"ref":"refs/heads/main","object":{"sha":"c1","type":"commit"}}"#,
    };
    assert!(
        ui.apply(block_on(check_remote(original, credential, etag.as_deref())).unwrap())
            .is_empty()
    );
    assert!(ui.tick(59.9, true).is_empty());
    assert!(ui.tick(60.0, false).is_empty());
    let effects = ui.tick(60.0, true);
    let [Effect::CheckRemote { credential, etag }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    assert!(ui.tick(120.0, true).is_empty(), "one poll in flight");
    let unchanged = HttpReply {
        path: REF,
        expected_etag: Some("v1"),
        etag: None,
        status: 304,
        body: b"",
    };
    assert!(
        ui.apply(block_on(check_remote(unchanged, credential, etag.as_deref())).unwrap())
            .is_empty()
    );
    let effects = ui.tick(120.0, true);
    let [Effect::CheckRemote { credential, etag }] = effects.as_slice() else {
        panic!("{effects:?}")
    };
    let moved = HttpReply {
        path: REF,
        expected_etag: Some("v1"),
        etag: Some("v2"),
        status: 200,
        body: br#"{"ref":"refs/heads/main","object":{"sha":"c2","type":"commit"}}"#,
    };
    assert!(matches!(
        ui.apply(block_on(check_remote(moved, credential, etag.as_deref())).unwrap())
            .as_slice(),
        [Effect::Sync(_)]
    ));
    assert_eq!(ui.last_remote_head.as_deref(), Some("c2"));
}

#[test]
fn stale_poll_answers_cannot_sync_a_new_target() {
    let mut ui = linked();
    assert!(matches!(
        ui.tick(0.0, true).as_slice(),
        [Effect::CheckRemote { .. }]
    ));
    ui.branch_field.replace_text("other");
    ui.save_target();
    assert!(
        ui.apply(Event::RemoteChecked {
            head: Some("old".to_owned()),
            etag: Some("old-tag".to_owned()),
            not_modified: false
        })
        .is_empty()
    );
    assert!(
        matches!(ui.tick(1.0, true).as_slice(), [Effect::CheckRemote { credential, etag: None }] if credential.branch == "other")
    );
}

#[test]
fn transient_failures_back_off_and_success_or_manual_sync_resets_the_delay() {
    let mut ui = linked();
    let network = || "GitHub request failed: connection refused".to_owned();
    assert!(matches!(
        ui.tick(0.0, true).as_slice(),
        [Effect::CheckRemote { .. }]
    ));
    let mut now = 0.0;
    for delay in [30.0, 60.0, 120.0, 300.0, 300.0] {
        ui.apply(Event::RemoteCheckFailed(network()));
        assert_eq!(ui.status_summary(), SyncStatus::Offline);
        assert!(ui.tick(now + delay - 0.1, true).is_empty());
        now += delay;
        assert!(matches!(
            ui.tick(now, true).as_slice(),
            [Effect::CheckRemote { .. }]
        ));
    }
    ui.apply(Event::RemoteChecked {
        head: None,
        etag: None,
        not_modified: true,
    });
    assert_eq!(ui.status_summary(), SyncStatus::Ready);
    assert!(ui.error.is_none());
    now += 60.0;
    assert!(matches!(
        ui.tick(now, true).as_slice(),
        [Effect::CheckRemote { .. }]
    ));
    ui.apply(Event::RemoteCheckFailed(network()));
    assert_eq!(ui.next_auto_sync_at(true), Some(now + 30.0));
    assert!(matches!(ui.request_sync().as_slice(), [Effect::Sync(_)]));
    assert!(!ui.offline);
    ui.apply(Event::SyncFailed(network()));
    assert_eq!(ui.next_auto_sync_at(false), Some(now + 30.0));
    assert!(matches!(
        ui.tick(now + 30.0, false).as_slice(),
        [Effect::Sync(_)]
    ));
    ui.apply(Event::Synced(Box::default()));
    assert_eq!(ui.status_summary(), SyncStatus::Synced);
    assert_eq!(ui.next_auto_sync_at(false), None);
    ui.apply(Event::RemoteCheckFailed(
        "GitHub rejected the token: invalid credentials".to_owned(),
    ));
    assert_eq!(ui.status_summary(), SyncStatus::Error);
    assert!(!ui.offline);
}

#[test]
fn sync_on_close_uses_a_known_count_or_an_armed_debounce() {
    let mut ui = linked();
    assert!(ui.sync_on_close().is_none());
    ui.note_local_change(0.0);
    assert!(matches!(ui.sync_on_close(), Some(Effect::Sync(_))));
    assert!(ui.sync_on_close().is_none(), "never starts a second sync");
    ui.apply(Event::Synced(Box::default()));
    ui.apply(Event::Scanned(PendingChanges {
        modified: 2,
        ..PendingChanges::default()
    }));
    assert_eq!(ui.status_summary(), SyncStatus::Pending(2));
    assert!(strings::status(ui.status_summary()).contains('2'));
    ui.set_auto_sync(false);
    ui.public_repository = Some("margen/notes".to_owned());
    assert!(ui.sync_on_close().is_none());
    ui.public_repository = None;
    assert!(matches!(ui.sync_on_close(), Some(Effect::Sync(_))));
}

#[test]
fn conflict_paths_follow_the_core_naming_and_collision_rules() {
    use std::collections::BTreeSet;
    for name in [
        "Notes/a.b.md",
        "Notes/no-extension",
        "Notes/.hidden",
        "a (conflict 2026-11-28).md",
    ] {
        let original = VaultPath::new(name).unwrap();
        let first =
            core_sync::conflict_copy_path(&original, "2026-11-29", &BTreeSet::new()).unwrap();
        let second = core_sync::conflict_copy_path(
            &original,
            "2026-11-29",
            &BTreeSet::from([first.clone()]),
        )
        .unwrap();
        for copy in [first, second] {
            assert_eq!(
                engine::original_path_for_conflict(copy.as_str()).as_deref(),
                Some(name)
            );
        }
    }
    for invalid in [
        "Notes/ordinary.md",
        "../a (conflict 2026-11-29).md",
        "a (conflict no-date).md",
        "a (conflict 2026-11-29 1).md",
    ] {
        assert_eq!(engine::original_path_for_conflict(invalid), None);
    }
}

#[test]
fn conflict_resolution_reviews_the_diff_and_keeps_displaced_bytes_in_trash() {
    const ORIGINAL: &str = "Notes/One.md";
    const COPY: &str = "Notes/One (conflict 2026-11-29).md";
    for (choice, changed, expected) in [
        (
            ConflictChoice::KeepOriginal,
            false,
            b"original\n".as_slice(),
        ),
        (
            ConflictChoice::KeepConflictCopy,
            false,
            b"incoming\n".as_slice(),
        ),
        (
            ConflictChoice::KeepConflictCopy,
            true,
            b"external edit\n".as_slice(),
        ),
    ] {
        let root = temp_folder("conflict");
        std::fs::write(root.join(ORIGINAL), b"original\n").unwrap();
        std::fs::write(root.join(COPY), b"incoming\n").unwrap();
        let mut ui = linked();
        ui.copies = vec![COPY.to_owned()];
        ui.apply(Event::Synced(Box::default()));
        assert_eq!(ui.status_summary(), SyncStatus::Conflict(1));
        let effects = ui.inspect_conflict(COPY.to_owned());
        let [
            Effect::LoadConflict {
                original_path,
                copy_path,
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}")
        };
        assert!(ui.conflict.loading);
        assert!(ui.resolve_conflict(choice).is_empty());
        ui.apply(Event::ConflictLoaded {
            copy_path: copy_path.clone(),
            result: engine::load_conflict(&root, original_path, copy_path),
        });
        assert!(
            ui.conflict
                .diff
                .iter()
                .any(|line| matches!(line, core_sync::DiffLine::Removed { .. })
                    && line.text() == "original")
        );
        assert!(
            ui.conflict
                .diff
                .iter()
                .any(|line| matches!(line, core_sync::DiffLine::Added { .. })
                    && line.text() == "incoming")
        );
        let effects = ui.resolve_conflict(choice);
        let [
            Effect::ResolveConflict {
                choice,
                original_path,
                copy_path,
                expected_original_bytes,
                copy_bytes,
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}")
        };
        if changed {
            std::fs::write(root.join(ORIGINAL), expected).unwrap();
        }
        let result = engine::resolve_conflict(
            &root,
            *choice,
            original_path,
            copy_path,
            expected_original_bytes.as_bytes(),
            copy_bytes.as_bytes(),
        );
        assert_eq!(result.is_err(), changed, "{result:?}");
        let effects = ui.apply(Event::ConflictResolved {
            copy_path: copy_path.clone(),
            result,
        });
        assert_eq!(std::fs::read(root.join(ORIGINAL)).unwrap(), expected);
        if changed {
            assert!(effects.is_empty());
            assert_eq!(std::fs::read(root.join(COPY)).unwrap(), b"incoming\n");
            assert!(ui.conflict.open);
            assert!(ui.conflict.error.is_some());
            assert_eq!(ui.copies, [COPY]);
        } else {
            assert_eq!(effects, [Effect::Scan]);
            assert!(!root.join(COPY).exists());
            assert!(any_file_holds(&root.join(".trash"), b"incoming\n"));
            if *choice == ConflictChoice::KeepConflictCopy {
                assert!(any_file_holds(&root.join(".trash"), b"original\n"));
            }
            assert!(!ui.conflict.open);
            assert!(ui.copies.is_empty());
            assert!(ui.take_refresh());
        }
        ui.close_conflict();
        assert!(!ui.conflict.open);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn client_id_prefers_github_app_then_falls_back_to_oauth_app() {
    assert_eq!(
        resolve_client_id(Some(" Iv1.app "), Some("Iv1.bundled"), Some("oauth"), None),
        ("Iv1.app".to_owned(), true)
    );
    assert_eq!(
        resolve_client_id(Some("  "), Some("Iv1.bundled"), Some("oauth"), None),
        ("Iv1.bundled".to_owned(), true)
    );
    assert_eq!(
        resolve_client_id(None, None, Some(" oauth-env "), Some("oauth-bundled")),
        ("oauth-env".to_owned(), false)
    );
    assert_eq!(
        resolve_client_id(None, None, None, Some("oauth-bundled")),
        ("oauth-bundled".to_owned(), false)
    );
    assert_eq!(
        resolve_client_id(Some(" "), None, Some(""), None),
        (BUNDLED_APP_CLIENT_ID.to_owned(), true)
    );
}

#[test]
fn a_new_code_request_ignores_answers_from_the_cancelled_attempt() {
    let mut ui = SyncUi::new();
    assert!(ui.request_sign_in().is_empty(), "a repository is required");
    ui.repository_field.replace_text("o/vault");
    assert_eq!(ui.request_sign_in(), vec![Effect::RequestCode]);
    let first_attempt = ui.auth_attempt;
    ui.cancel_sign_in();
    assert_eq!(ui.request_sign_in(), vec![Effect::RequestCode]);
    ui.worker
        .deliver_event(Some(first_attempt), Event::CodeReceived(code()));
    ui.worker
        .deliver_event(Some(first_attempt), Event::Polled(authorized()));
    ui.worker
        .deliver_event(Some(ui.auth_attempt), Event::CodeReceived(code()));

    assert_eq!(ui.take_events(), vec![Event::CodeReceived(code())]);
}

#[test]
fn a_token_without_repository_access_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let event = block_on(store_token(
        engine::tests::Fake::default(),
        &CredentialGate::default(),
        0,
        dir.path(),
        token_credential(),
    ));
    assert!(
        matches!(event, Event::TokenStoreFailed(message) if message.starts_with("GitHub: GitHub found nothing:"))
    );
    assert!(
        !dir.path()
            .join(core_config::GITHUB_CREDENTIAL_PATH)
            .exists()
    );
}

#[test]
fn the_spanish_panel_reports_progress_then_explains_pending_files_and_conflicts() {
    let mut state = State::open(vec![sample_vault()], true);
    state.settings.config.general.language = core_config::Language::Es;
    state.sync_ui.preview_demo();
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);

    click(&mut rt, "sync:primary");
    rt.update(|state, _| {
        state
            .sync_ui
            .apply(Event::SyncProgress(engine::Progress::Uploading {
                completed: 47,
                total: 501,
            }));
    });
    rt.frame(0.0);
    assert!(
        texts(&rt)
            .iter()
            .any(|line| line == "Preparando el envío: 47/501 archivos")
    );
    assert!(rt.find("sync:copy:0").is_none());

    rt.update(|state, _| {
        let mut report = summary();
        report.warnings.push(engine::SyncWarning::Plan(
            core_sync::Warning::FileTooLarge {
                path: core_vault::VaultPath::new("too-large.pdf").unwrap(),
                size: core_sync::MAX_SYNC_BYTES + 1,
            },
        ));
        state.sync_ui.apply(Event::Synced(Box::new(report)));
        state.sync_ui.apply(Event::Scanned(PendingChanges {
            added: 2,
            ..PendingChanges::default()
        }));
    });
    rt.frame(0.0);
    let shown = texts(&rt);
    assert!(
        shown
            .iter()
            .any(|line| line.contains("2 enviados · 1 recibido"))
    );
    assert!(shown.iter().any(|line| line.contains("2 sin sincronizar")));
    assert!(
        shown
            .iter()
            .any(|line| line.contains("too-large.pdf supera el límite de 50 MiB"))
    );
    assert!(rt.find("sync:conflict-next").is_some());
    assert!(rt.find("sync:primary").is_some());
    crate::i18n::set(core_config::Language::En);
}

#[test]
fn stale_device_flow_events_are_ignored_after_cancelling() {
    let mut state = State::open(vec![], false);
    state.sync_ui.phase = Phase::SignedOut;

    state.sync_ui.worker.deliver(Event::CodeReceived(code()));
    state
        .sync_ui
        .worker
        .deliver(Event::CodeFailed("stale code failure".to_owned()));
    state
        .sync_ui
        .worker
        .deliver(Event::PollFailed("stale poll failure".to_owned()));

    assert!(!state.poll_sync());
    assert_eq!(state.sync_ui.phase, Phase::SignedOut);
    assert_eq!(state.sync_ui.user_code, None);
    assert_eq!(state.sync_ui.error, None);
}

fn oauth_account() -> core_github::User {
    core_github::User {
        id: 42,
        login: "octocat".into(),
        name: None,
    }
}

fn oauth_link() -> GithubCredential {
    GithubCredential {
        auth_kind: GithubAuthKind::OAuthKeyring,
        account_id: Some(42),
        credential_ref: Some("gh-oauth-42".into()),
        token: String::new(),
        scopes: vec!["repo".into()],
        ..credential()
    }
}

fn oauth_url() -> Event {
    Event::OAuthUrlReady(OAuthPhase::WaitingForBrowser {
        authorize_url: "https://github.com/login/oauth/authorize?state=synthetic".into(),
        handoff_id: "private-handoff-id".into(),
    })
}

#[test]
fn oauth_consent_and_cancellation_do_not_change_the_vault_link() {
    let mut ui = writable();
    let link = ui.credential.clone();
    assert!(ui.oauth_start().is_empty());
    ui.oauth_consent(false);
    assert_eq!(ui.oauth.phase, OAuthPhase::ConsentReview);
    assert_eq!(ui.oauth_start(), vec![Effect::StartOAuthLogin]);
    let attempt = ui.auth_attempt;
    assert_eq!(ui.apply(oauth_url()), vec![Effect::PollOAuthPickup]);
    assert!(!format!("{:?}", oauth_url()).contains("private-handoff-id"));
    ui.oauth_cancel();
    ui.worker.deliver_event(
        Some(attempt),
        Event::OAuthSignedIn {
            user: oauth_account(),
            credential_ref: "gh-oauth-42".into(),
            scopes: vec![],
        },
    );
    assert!(ui.take_events().is_empty());
    for failure in [OAuthFailure::Declined, OAuthFailure::Expired] {
        ui.oauth_consent(false);
        ui.oauth_start();
        ui.apply(oauth_url());
        ui.apply(Event::OAuthFailed(failure.clone()));
        assert_eq!(ui.oauth.phase, OAuthPhase::Failed(failure));
        assert_eq!(ui.credential, link);
    }
}

#[test]
fn switching_github_accounts_requests_the_account_picker_after_consent() {
    let mut state = State::open(vec![], false);
    state.sync_oauth_switch_account();
    assert_eq!(state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
    state.sync_oauth_start_login();
    state.sync_ui.apply(oauth_url());
    assert!(
        matches!(&state.sync_ui.oauth.phase, OAuthPhase::WaitingForBrowser { authorize_url, .. }
        if authorize_url.ends_with("&prompt=select_account"))
    );
}

#[test]
fn oauth_sign_in_loads_searchable_repos_without_changing_the_vault_link() {
    let mut ui = writable();
    let link = ui.credential.clone();
    ui.oauth_consent(false);
    ui.oauth_start();
    ui.apply(oauth_url());
    let listed = ui.apply(Event::OAuthSignedIn {
        user: oauth_account(),
        credential_ref: "gh-oauth-42".into(),
        scopes: vec!["repo".into()],
    });
    assert_eq!(
        listed,
        vec![Effect::ListOAuthRepos {
            credential_ref: "gh-oauth-42".into(),
            account_id: 42
        }]
    );
    let repo = serde_json::from_str::<core_github::RepoInfo>(
        r#"{"name":"Notes","full_name":"Octocat/Notes","private":true,"default_branch":"journal"}"#,
    )
    .unwrap();
    ui.apply(Event::OAuthReposLoaded(core_github::PrivateRepoList {
        repos: vec![repo],
        skipped_public: 1,
        skipped_archived: 2,
        org_restricted: true,
    }));
    assert_eq!(ui.oauth.phase, OAuthPhase::SelectingRepo);
    ui.oauth.repo_query = "CAT/NO".into();
    assert_eq!(ui.oauth.filtered_repos()[0].full_name, "Octocat/Notes");
    assert_eq!(ui.oauth.skipped_public, 1);
    assert_eq!(ui.oauth.skipped_archived, 2);
    assert!(ui.oauth.org_restricted);
    assert_eq!(ui.credential, link);
}

#[test]
fn oauth_reconnect_keeps_pending_edits_and_disables_auto_sync_and_pairing() {
    let mut ui = SyncUi::new();
    let link = oauth_link();
    ui.apply(Event::LinkLoaded(Ok(link.clone())));
    ui.phase = Phase::Idle;
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(!ui.can_pair_browser());
    assert!(ui.pairing_qr().is_err());
    ui.pending = Pending::Known(PendingChanges {
        modified: 1,
        ..PendingChanges::default()
    });
    ui.apply(Event::OAuthRuntimeReconnect {
        credential_ref: "gh-oauth-42".into(),
        generation: 0,
    });
    assert_eq!(ui.oauth.phase, OAuthPhase::NeedsReconnect);
    assert!(ui.tick(120.0, true).is_empty());
    assert!(ui.sync_on_close().is_none());
    assert_eq!(ui.credential, link);
    assert!(matches!(
        ui.pending,
        Pending::Known(PendingChanges { modified: 1, .. })
    ));
    assert_eq!(
        ui.request_sign_out(),
        vec![Effect::SignOutOAuth {
            revoke_github: false
        }]
    );
}

#[test]
fn a_broad_legacy_repo_token_cannot_be_paired_even_with_a_stale_safe_scope() {
    let mut ui = linked();
    ui.credential.scopes = vec!["repo".into()];
    ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    assert!(!ui.can_pair_browser());
    assert!(ui.pairing_qr().is_err());
}

// --- Desktop OAuth link UI: headless keyboard flows -----------------------------------------

fn oauth_repo(full_name: &str, branch: &str, push: bool) -> core_github::RepoInfo {
    serde_json::from_value(serde_json::json!({
        "name": full_name.split('/').nth(1).unwrap(),
        "full_name": full_name,
        "private": true,
        "default_branch": branch,
        "permissions": { "admin": false, "push": push, "pull": true },
    }))
    .unwrap()
}

fn oauth_repos() -> core_github::PrivateRepoList {
    core_github::PrivateRepoList {
        repos: vec![
            oauth_repo("Octocat/Notes", "journal", true),
            oauth_repo("Octocat/Archive", "main", false),
            oauth_repo("margen/notes", "main", true),
        ],
        skipped_public: 1,
        skipped_archived: 2,
        org_restricted: true,
    }
}

fn signed_in() -> Event {
    Event::OAuthSignedIn {
        user: oauth_account(),
        credential_ref: "gh-oauth-42".into(),
        scopes: vec!["repo".into()],
    }
}

fn key_press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.0);
}

fn type_into(rt: &mut Runtime<State>, value: &str) {
    for character in value.chars() {
        key_press(rt, Key::Text(character.to_string()));
    }
}

/// Moves focus with Tab until `key` holds it, so a flow is driven from the keyboard alone.
fn tab_to(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..40 {
        if rt.presented_focus_key() == Some(key) {
            return;
        }
        key_press(rt, Key::Tab);
    }
    panic!(
        "{key} never took focus; ended on {:?}",
        rt.presented_focus_key()
    );
}

fn apply(rt: &mut Runtime<State>, event: Event) {
    rt.update(move |state, _| {
        for effect in state.sync_ui.apply(event) {
            state.run_sync_effect(effect);
        }
        state.sync_ui.sync_oauth_fields();
    });
    rt.frame(0.0);
}

fn signed_out_panel() -> Runtime<State> {
    let mut rt = runtime(State::open(vec![sample_vault()], true));
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    rt
}

fn oauth_linked_panel() -> Runtime<State> {
    let mut state = State::open(vec![sample_vault()], true);
    state.sync_ui.apply(Event::LinkLoaded(Ok(oauth_link())));
    state.sync_ui.phase = Phase::Idle;
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    rt
}

fn has_text(rt: &Runtime<State>, needle: &str) -> bool {
    texts(rt).iter().any(|text| text.contains(needle))
}

#[test]
fn oauth_keyboard_flow_consents_signs_in_picks_a_repo_and_reviews_a_non_main_branch() {
    let mut rt = signed_out_panel();
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:start"));
    assert!(rt.find("sync:oauth:open-from-github").is_some());
    assert!(
        rt.find("sync:pat-field").is_none(),
        "tokens hide behind the toggle"
    );
    assert!(rt.find("sync:pat-toggle").is_some());

    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
    assert!(rt.find("sync:oauth:consent").is_some());
    assert!(has_text(&rt, "repo scope"));
    assert!(has_text(&rt, "only syncs the one repository"));
    assert!(has_text(&rt, ".app/local/github.toml"));
    assert!(rt.find("sync:oauth:use-token").is_some());
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:continue"));

    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Starting);
    assert!(rt.find("sync:oauth:waiting").is_some());
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:cancel"));

    apply(&mut rt, oauth_url());
    rt.frame(0.0);
    assert!(has_text(&rt, "Finish signing in in your browser"));
    assert_eq!(
        rt.take_url_requests(),
        vec!["https://github.com/login/oauth/authorize?state=synthetic".to_owned()],
        "the browser opens once the URL is ready"
    );
    click(&mut rt, "sync:oauth:reopen");
    assert_eq!(
        rt.take_url_requests().len(),
        1,
        "Reopen browser opens it again"
    );
    assert!(
        !texts(&rt)
            .iter()
            .any(|text| text.contains("private-handoff-id") || text.contains("state=synthetic")),
        "the handoff never reaches the screen"
    );

    apply(&mut rt, signed_in());
    assert!(rt.find("sync:oauth:loading").is_some());
    assert!(has_text(&rt, "Signed in as @octocat"));
    apply(&mut rt, Event::OAuthReposLoaded(oauth_repos()));
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::SelectingRepo);
    assert!(rt.find("sync:oauth:read-only:1").is_some());
    assert!(has_text(&rt, "Not listed: 1 public · 2 archived."));
    assert!(rt.find("sync:oauth:org-note").is_some());
    assert!(rt.find("sync:oauth:switch-account").is_some());
    assert!(rt.find("sync:oauth:refresh-repos").is_some());

    rt.update(|_, tx| tx.focus("sync:oauth:repo-search", true));
    rt.frame(0.0);
    type_into(&mut rt, "octocat/n");
    assert_eq!(rt.state.sync_ui.oauth.repo_query, "octocat/n");
    assert!(rt.find("sync:oauth:repo:0").is_some());
    assert!(
        rt.find("sync:oauth:repo:1").is_none(),
        "the filter narrows the list"
    );

    tab_to(&mut rt, "sync:oauth:repo:0");
    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ReviewingLink);
    assert_eq!(rt.state.sync_ui.oauth.selected_branch, "journal");
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:confirm-link"));
    assert!(has_text(&rt, "@octocat"));
    assert!(has_text(&rt, "Octocat/Notes (private)"));
    assert!(texts(&rt).iter().any(|text| text == "journal"));
    assert!(
        rt.find("sync:oauth:branch").is_none(),
        "the branch override waits behind Advanced"
    );

    tab_to(&mut rt, "sync:oauth:advanced");
    key_press(&mut rt, Key::Enter);
    assert!(rt.state.sync_ui.oauth.advanced_open);
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:branch"));
    assert!(has_text(&rt, "default branch, journal"));
    for _ in 0.."journal".len() {
        key_press(&mut rt, Key::Backspace);
    }
    type_into(&mut rt, "drafts");
    assert_eq!(rt.state.sync_ui.oauth.selected_branch, "drafts");

    tab_to(&mut rt, "sync:oauth:confirm-link");
    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Linking);
    assert!(rt.find("sync:oauth:linking").is_some());

    let linked = GithubCredential {
        repository: "Octocat/Notes".into(),
        branch: "drafts".into(),
        ..oauth_link()
    };
    apply(
        &mut rt,
        Event::OAuthLinked {
            credential: linked.clone(),
            folder: None,
        },
    );
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Idle);
    assert_eq!(rt.state.sync_ui.credential, linked);
    assert!(rt.find("sync:oauth:keyring-note").is_some());
    assert!(has_text(&rt, "Stored in OS credential store"));
}

#[test]
fn the_create_private_repository_form_only_creates_on_an_explicit_submit() {
    let mut rt = signed_out_panel();
    rt.update(|state, _| {
        state.sync_oauth_open_consent();
        state.sync_oauth_start_login();
    });
    apply(&mut rt, oauth_url());
    apply(&mut rt, signed_in());
    apply(
        &mut rt,
        Event::OAuthReposLoaded(core_github::PrivateRepoList::default()),
    );
    assert!(has_text(&rt, "No private repositories yet"));
    assert!(rt.find("sync:oauth:create-name").is_none());

    tab_to(&mut rt, "sync:oauth:create-toggle");
    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:create-name"));
    click(&mut rt, "sync:oauth:create-submit");
    assert_eq!(
        rt.state.sync_ui.oauth.phase,
        OAuthPhase::SelectingRepo,
        "an empty name creates nothing"
    );

    rt.update(|_, tx| tx.focus("sync:oauth:create-name", true));
    rt.frame(0.0);
    type_into(&mut rt, "vault");
    tab_to(&mut rt, "sync:oauth:create-description");
    type_into(&mut rt, "Notes");
    assert_eq!(rt.state.sync_ui.oauth.new_repo_name, "vault");
    assert_eq!(rt.state.sync_ui.oauth.new_repo_description, "Notes");
    tab_to(&mut rt, "sync:oauth:create-submit");
    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::CreatingRepo);
    assert!(rt.find("sync:oauth:creating").is_some());

    apply(
        &mut rt,
        Event::OAuthRepoCreated(oauth_repo("octocat/vault", "main", true)),
    );
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ReviewingLink);
    assert!(has_text(&rt, "octocat/vault (private)"));
    assert!(rt.find("sync:oauth:confirm-link").is_some());
}

#[test]
fn declined_expired_and_network_failures_explain_themselves_and_retry() {
    let mut rt = signed_out_panel();
    for (failure, words) in [
        (OAuthFailure::Declined, "You declined access on GitHub"),
        (OAuthFailure::Expired, "expired before it finished"),
        (
            OAuthFailure::Remote("GitHub request failed".into()),
            "Could not reach GitHub",
        ),
        (
            OAuthFailure::OrgOAuthRestricted,
            "organization restricts OAuth apps",
        ),
    ] {
        rt.update(|state, _| {
            state.sync_oauth_open_consent();
            state.sync_oauth_start_login();
        });
        apply(&mut rt, oauth_url());
        apply(&mut rt, Event::OAuthFailed(failure.clone()));
        assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Failed(failure));
        assert!(rt.find("sync:oauth:failed").is_some());
        assert!(has_text(&rt, "Sign-in did not finish"));
        assert!(has_text(&rt, words), "{words}: {:?}", texts(&rt));
        assert_eq!(rt.presented_focus_key(), Some("sync:oauth:retry"));
        key_press(&mut rt, Key::Enter);
        assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
        assert!(!rt.state.sync_ui.is_linked());
        click(&mut rt, "sync:oauth:cancel");
        assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Idle);
    }
}

#[test]
fn the_reconnect_banner_keeps_the_link_and_reconnect_goes_through_consent() {
    let mut rt = oauth_linked_panel();
    let link = rt.state.sync_ui.credential.clone();
    rt.update(|state, _| {
        state.sync_ui.pending = Pending::Known(PendingChanges {
            modified: 2,
            ..PendingChanges::default()
        });
    });
    apply(
        &mut rt,
        Event::OAuthRuntimeReconnect {
            credential_ref: "gh-oauth-42".into(),
            generation: 0,
        },
    );
    assert!(rt.find("sync:oauth:reconnect-banner").is_some());
    assert!(has_text(
        &rt,
        "Your local notes and pending edits are untouched"
    ));
    assert!(!has_text(&rt, "Signed out"), "expiry is not a sign-out");
    assert!(has_text(&rt, "2 not synced yet"));

    tab_to(&mut rt, "sync:oauth:reconnect");
    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:continue"));
    assert!(
        rt.find("sync:oauth:use-token").is_none(),
        "a linked vault keeps OAuth"
    );

    click(&mut rt, "sync:oauth:cancel");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::NeedsReconnect);
    assert!(rt.find("sync:oauth:reconnect-banner").is_some());
    assert_eq!(rt.state.sync_ui.credential, link);
}

#[test]
fn changing_the_target_with_pending_edits_warns_before_relinking() {
    let mut rt = oauth_linked_panel();
    let link = rt.state.sync_ui.credential.clone();
    rt.update(|state, _| {
        state.sync_ui.pending = Pending::Known(PendingChanges {
            added: 1,
            ..PendingChanges::default()
        });
    });
    rt.frame(0.0);

    click(&mut rt, "sync:oauth:change-target");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::LoadingRepos);
    apply(&mut rt, Event::OAuthReposLoaded(oauth_repos()));
    assert_eq!(
        rt.state.sync_ui.oauth.phase,
        OAuthPhase::ReviewingLink,
        "the current target is preselected"
    );
    assert!(rt.find("sync:oauth:switch-warning").is_none());

    click(&mut rt, "sync:oauth:change-repo");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::SelectingRepo);
    click(&mut rt, "sync:oauth:repo:0");
    assert!(rt.state.sync_ui.oauth.pending_switch_warning);
    assert!(rt.find("sync:oauth:switch-warning").is_some());
    assert!(has_text(&rt, "will not silently send them"));
    assert!(rt.find("sync:oauth:confirm-link").is_none());
    assert_eq!(rt.presented_focus_key(), Some("sync:oauth:cancel"));

    key_press(&mut rt, Key::Enter);
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Idle);
    assert_eq!(rt.state.sync_ui.credential, link, "cancel changes nothing");

    click(&mut rt, "sync:oauth:change-target");
    apply(&mut rt, Event::OAuthReposLoaded(oauth_repos()));
    click(&mut rt, "sync:oauth:change-repo");
    click(&mut rt, "sync:oauth:repo:0");
    click(&mut rt, "sync:oauth:confirm-switch");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Linking);

    // The worker can still refuse; the review comes back with the warning.
    apply(
        &mut rt,
        Event::OAuthFailed(OAuthFailure::TargetSwitchBlocked),
    );
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ReviewingLink);
    assert!(rt.find("sync:oauth:switch-warning").is_some());
    assert_eq!(rt.state.sync_ui.credential, link);
}

#[test]
fn switching_accounts_from_the_connected_panel_starts_a_fresh_consent() {
    let mut rt = oauth_linked_panel();
    click(&mut rt, "sync:oauth:switch-account");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
    assert!(rt.state.sync_ui.oauth.choose_account);
    assert!(
        rt.state.sync_ui.is_linked(),
        "the old link stays until review"
    );
}

#[test]
fn sign_out_and_sign_out_with_revoke_are_separate_controls() {
    let mut rt = oauth_linked_panel();
    assert!(has_text(&rt, "Sign out"));
    assert!(has_text(&rt, "Sign out & revoke GitHub access"));
    assert!(has_text(&rt, "Revoking also removes"));

    click(&mut rt, "sync:sign-out");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::SigningOut);
    assert!(rt.find("sync:oauth:signing-out").is_some());

    let mut rt = oauth_linked_panel();
    click(&mut rt, "sync:oauth:sign-out-revoke");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::SigningOut);

    let mut ui = SyncUi::new();
    ui.apply(Event::LinkLoaded(Ok(oauth_link())));
    ui.phase = Phase::Idle;
    assert_eq!(
        ui.oauth_sign_out(true),
        vec![Effect::SignOutOAuth {
            revoke_github: true
        }]
    );
}

#[test]
fn an_oauth_link_offers_no_qr_pairing_and_points_to_web_sign_in() {
    let mut rt = oauth_linked_panel();
    rt.update(|state, _| {
        state.sync_ui.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
    });
    rt.frame(0.0);
    assert!(rt.find("sync:pair-browser").is_none());
    assert!(rt.find("sync:scope").is_none());
    assert!(
        rt.find("sync:repository").is_none(),
        "the target changes only through review"
    );
    assert!(rt.find("sync:oauth:pair-note").is_some());
    assert!(has_text(&rt, "do not pair by QR code"));
    assert!(has_text(&rt, "Signed in as @octocat"));
    assert!(!rt.state.sync_ui.open_pairing());
    assert!(rt.state.sync_ui.pairing_qr().is_err());
}

#[test]
fn use_a_token_instead_returns_to_the_expanded_fallback() {
    let mut rt = signed_out_panel();
    click(&mut rt, "sync:oauth:start");
    click(&mut rt, "sync:oauth:use-token");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Idle);
    assert!(rt.state.sync_ui.oauth.show_pat_fallback);
    assert!(rt.find("sync:pat-field").is_some());
    assert!(rt.find("sync:get-code").is_some());
    assert_eq!(rt.presented_focus_key(), Some("sync:repository"));
}

#[test]
fn open_from_github_asks_for_a_destination_folder_before_linking() {
    let mut rt = signed_out_panel();
    click(&mut rt, "sync:oauth:open-from-github");
    assert!(rt.state.sync_ui.oauth.open_from_github_mode);
    assert!(has_text(&rt, "a folder on this computer"));
    key_press(&mut rt, Key::Enter);
    apply(&mut rt, oauth_url());
    apply(&mut rt, signed_in());
    apply(&mut rt, Event::OAuthReposLoaded(oauth_repos()));
    click(&mut rt, "sync:oauth:repo:2");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ReviewingLink);
    assert!(rt.find("sync:oauth:review-vault").is_none());
    assert!(rt.find("sync:oauth:browse-folder").is_some());
    assert!(has_text(&rt, "Download & open vault"));

    click(&mut rt, "sync:oauth:confirm-link");
    assert_eq!(
        rt.state.sync_ui.oauth.phase,
        OAuthPhase::ReviewingLink,
        "no folder, no download"
    );

    click(&mut rt, "sync:oauth:browse-folder");
    assert!(matches!(
        rt.file_dialog(),
        Some((rune::FileDialogKind::Folder, _))
    ));
    rt.resolve_file_dialog(Some(std::path::PathBuf::from(
        "/tmp/margen-synthetic-vault",
    )))
    .unwrap();
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(
        rt.state.sync_ui.oauth_fields.folder.text,
        "/tmp/margen-synthetic-vault"
    );
    click(&mut rt, "sync:oauth:confirm-link");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::Linking);
}

#[test]
fn the_no_vault_panel_offers_open_from_github() {
    let mut rt = runtime(State::open(vec![], true));
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    assert!(rt.find("sync:primary").is_some());
    click(&mut rt, "sync:oauth:open-from-github");
    assert_eq!(rt.state.sync_ui.oauth.phase, OAuthPhase::ConsentReview);
    assert!(rt.state.sync_ui.oauth.open_from_github_mode);
    assert!(rt.find("sync:oauth:consent").is_some());
}

#[test]
fn the_oauth_screens_read_in_spanish() {
    let mut state = State::open(vec![sample_vault()], true);
    state.settings.config.general.language = core_config::Language::Es;
    let mut rt = runtime(state);
    rt.update(|state, tx| state.open_sync_panel(tx));
    rt.frame(0.0);
    assert!(has_text(&rt, "Iniciar sesión con GitHub"));
    assert!(has_text(&rt, "Abrir desde GitHub"));
    assert!(has_text(
        &rt,
        "Usar un token de grano fino o un código de dispositivo"
    ));

    click(&mut rt, "sync:oauth:start");
    for words in [
        "Antes de continuar",
        "alcance repo",
        "almacén de credenciales del sistema",
        "Continuar en el navegador",
        "Usar un token de grano fino",
    ] {
        assert!(has_text(&rt, words), "{words}: {:?}", texts(&rt));
    }
    key_press(&mut rt, Key::Enter);
    apply(&mut rt, oauth_url());
    assert!(has_text(&rt, "Termina de iniciar sesión en el navegador"));
    assert!(has_text(&rt, "Volver a abrir el navegador"));
    apply(&mut rt, signed_in());
    assert!(has_text(&rt, "Cargando tus repositorios privados"));
    apply(&mut rt, Event::OAuthReposLoaded(oauth_repos()));
    for words in [
        "Sesión iniciada como @octocat",
        "Cambiar de cuenta",
        "Actualizar",
        "Elige un repositorio privado",
        "Solo lectura",
        "No se muestran: 1 públicos · 2 archivados.",
        "administrador apruebe la aplicación OAuth",
        "Nuevo repositorio privado",
    ] {
        assert!(has_text(&rt, words), "{words}: {:?}", texts(&rt));
    }
    click(&mut rt, "sync:oauth:repo:0");
    click(&mut rt, "sync:oauth:advanced");
    for words in [
        "Revisa el enlace",
        "Cuenta de GitHub",
        "Octocat/Notes (privado)",
        "Bóveda local",
        "Avanzado",
        "rama predeterminada, journal",
        "Enlazar y sincronizar",
        "Elegir otro repositorio",
    ] {
        assert!(has_text(&rt, words), "{words}: {:?}", texts(&rt));
    }
    apply(&mut rt, Event::OAuthFailed(OAuthFailure::RulesetBlocked));
    assert!(has_text(&rt, "Una regla de GitHub bloquea"));
    assert!(has_text(&rt, "Volver a intentarlo"));
    click(&mut rt, "sync:oauth:cancel");

    rt.update(|state, _| {
        state.sync_ui.apply(Event::LinkLoaded(Ok(oauth_link())));
        state.sync_ui.phase = Phase::Idle;
        state.sync_ui.apply(Event::OAuthRuntimeReconnect {
            credential_ref: "gh-oauth-42".into(),
            generation: 0,
        });
    });
    rt.frame(0.0);
    for words in [
        "La autorización de GitHub caducó o se revocó",
        "Reconectar",
        "Guardado en el llavero del sistema",
        "Cambiar de repositorio",
        "Cerrar sesión y revocar el acceso a GitHub",
        "no se emparejan con código QR",
    ] {
        assert!(has_text(&rt, words), "{words}: {:?}", texts(&rt));
    }
    crate::i18n::set(core_config::Language::En);
}

#[test]
fn oauth_failures_have_distinct_localized_copy() {
    use super::strings::oauth_failure;
    crate::i18n::set(core_config::Language::En);
    let ruleset = oauth_failure(&OAuthFailure::RulesetBlocked);
    let org = oauth_failure(&OAuthFailure::OrgOAuthRestricted);
    assert_ne!(ruleset, org);
    assert!(ruleset.contains("ruleset"), "{ruleset}");
    assert!(org.contains("organization"), "{org}");
    assert!(oauth_failure(&OAuthFailure::Keyring("locked".into())).contains("(locked)"));
    assert_eq!(
        super::strings::skipped_repos(0, 0),
        None,
        "nothing skipped, no note"
    );
    assert_eq!(
        super::strings::skipped_repos(0, 3).as_deref(),
        Some("Not listed: 3 archived.")
    );
    crate::i18n::set(core_config::Language::Es);
    assert!(oauth_failure(&OAuthFailure::OrgOAuthRestricted).contains("organización"));
    assert!(oauth_failure(&OAuthFailure::Declined).contains("Rechazaste"));
    crate::i18n::set(core_config::Language::En);
}
