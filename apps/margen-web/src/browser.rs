use std::{cell::RefCell, collections::VecDeque};

use core_github::{
    FetchHttp, HttpClient, HttpRequest, HttpResponse, PairingPayload, TransportError,
};
use core_web::{IndexedDbCache, SameOriginFetchHttp, WebVaultStore, clock::now_utc};
use rune::{App, AppHandle, Tx};
use wasm_bindgen_futures::spawn_local;

use crate::{
    WebAppState,
    engine::{Action, Command, execute},
    spec,
};

#[derive(Default)]
struct WebEngine {
    store: Option<WebVaultStore<IndexedDbCache>>,
    commands: VecDeque<Command>,
    running: bool,
    sync_requested: bool,
    snapshot: Option<(time::Date, u64)>,
}

/// Sends GitHub API calls (the token route) straight to GitHub, and everything else, which is
/// the session service and the vault requests it forwards, to this origin with its cookie.
struct WebHttp;

impl HttpClient for WebHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url.starts_with("https://") {
            FetchHttp.request(request).await
        } else {
            SameOriginFetchHttp.request(request).await
        }
    }
}

/// Leaves for GitHub's authorization page. The engine only passes `github.com` URLs.
pub(crate) fn redirect(url: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().assign(url);
    }
}

/// The current path and query, without the fragment, for GitHub to return to.
pub(crate) fn return_path() -> String {
    web_sys::window()
        .map(|window| {
            let location = window.location();
            let mut path = location.pathname().unwrap_or_else(|_| "/".to_owned());
            path.push_str(&location.search().unwrap_or_default());
            path
        })
        .unwrap_or_else(|| "/".to_owned())
}

thread_local! {
    static WEB_ENGINE: RefCell<WebEngine> = RefCell::new(WebEngine::default());
}

pub(crate) fn dispatch(command: Command, handle: AppHandle<WebAppState>) {
    let start = WEB_ENGINE.with_borrow_mut(|engine| {
        if matches!(command, Command::Sync) {
            engine.sync_requested = true;
        } else {
            engine.commands.push_back(command);
        }
        !std::mem::replace(&mut engine.running, true)
    });
    if start {
        spawn_local(drain(handle));
    }
}

// The store is owned by one future. No RefCell borrow crosses an await, and local
// writes waiting between syncs are persisted before sending the next batch.
async fn drain(handle: AppHandle<WebAppState>) {
    let mut store = WEB_ENGINE.with_borrow_mut(|e| {
        e.store
            .take()
            .unwrap_or_else(|| WebVaultStore::new(IndexedDbCache::new()))
    });
    loop {
        let command = WEB_ENGINE.with_borrow_mut(|e| {
            e.commands.pop_front().or_else(|| {
                (std::mem::take(&mut e.sync_requested) && store.session.is_some())
                    .then_some(Command::Sync)
            })
        });
        let Some(command) = command else {
            break;
        };
        let restored = matches!(command, Command::Boot(Ok(None)));
        let booting = matches!(command, Command::Boot(_));
        if matches!(command, Command::Sync) {
            handle.update(|state, _| state.syncing = true);
        }
        let snapshot = WEB_ENGINE.with_borrow(|e| e.snapshot);
        let event = execute(&mut store, command, &WebHttp, now_utc(), snapshot).await;
        let oauth = event.status.oauth;
        if restored && event.connected && event.result.is_ok() {
            // The list is published with the cached files; the index and the cards follow in
            // chunks that yield between frames.
            WEB_ENGINE.with_borrow_mut(|e| e.commands.push_front(Command::FinishWarmStart));
            if oauth {
                // Back from GitHub, or a warm start: resume the same vault with its baseline
                // and queue. A missing cookie shows Reconnect, never a sign-out.
                WEB_ENGINE.with_borrow_mut(|e| e.commands.push_back(Command::Reconnect));
            }
        }
        if booting && (!event.connected || !oauth) {
            // Learn whether this address offers GitHub sign-in and who is signed in.
            WEB_ENGINE.with_borrow_mut(|e| e.commands.push_back(Command::AuthStatus));
        }
        if let Some(vault) = &event.vault {
            WEB_ENGINE
                .with_borrow_mut(|e| e.snapshot = vault.today.map(|date| (date, vault.revision)));
        }
        if event.action == Action::SignOut && event.result.is_ok() {
            WEB_ENGINE.with_borrow_mut(|e| {
                e.commands.clear();
                e.sync_requested = false;
                e.snapshot = None;
            });
        }
        if event.should_sync() || (restored && event.connected && !oauth) {
            WEB_ENGINE.with_borrow_mut(|e| e.sync_requested = true);
        }
        handle.update(move |state, tx| state.apply_web_event(event, tx));
    }
    WEB_ENGINE.with_borrow_mut(|e| {
        e.store = Some(store);
        e.running = false;
    });
}

fn poll(state: &mut WebAppState, clock: f64, tx: &mut Tx) -> bool {
    const POLL_SECONDS: f64 = 60.0;
    if state.next_poll == 0.0 {
        state.next_poll = clock + POLL_SECONDS;
    }
    let due = clock >= state.next_poll;
    if due {
        state.next_poll = clock + POLL_SECONDS;
    }
    tx.wake_at(state.next_poll);
    if due
        && state.handle.as_ref().is_some_and(AppHandle::is_visible)
        && state.connected
        && !state.expired
        && !state.auth.choosing
        && !state.syncing
        && !matches!(state.local_action, Some(Action::SignOut))
    {
        state.sync(tx);
        return true;
    }
    false
}

pub(crate) fn run(pairing: Result<Option<PairingPayload>, ()>) {
    let app = App::new(rune::AppSpec {
        poll: Some(poll),
        ..spec()
    });
    let handle = app.handle();
    let initial_handle = handle.clone();
    let fallback_handle = handle.clone();
    let mut pairing = Some(pairing);
    app.init(move || {
        let spanish = core_web::load_ui_pref("margen-language").as_deref() == Some("es");
        rune::text::set_language(Some(if spanish { "es" } else { "en" }));
        WebAppState {
            handle: Some(initial_handle),
            connecting: true,
            spanish,
            light: core_web::load_ui_pref("margen-theme").as_deref() == Some("light"),
            ..WebAppState::default()
        }
    })
    .on_ready(move |_| {
        if let Some(pairing) = pairing.take() {
            dispatch(Command::Boot(pairing), handle.clone());
        }
    })
    .on_gpu_fallback(move |_| fallback_handle.update(|state, _| state.gpu_fallback = true))
    .run();
}
