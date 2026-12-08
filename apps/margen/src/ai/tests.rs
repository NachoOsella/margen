use std::time::Duration;

use core_ai::{SuggestedCardKind, chat_request};
use core_config::{AiCredential, Language};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::*;
use crate::ai::{loopback::LoopbackServer, redact::redacted, storage::*};

#[test]
fn redacts_exact_values_and_token_shapes_without_touching_other_text() {
    let input = "hola: bEaReR abc+/=, eyJabc.payload.sig, sk-token; oa_example and exact-secret";
    assert_eq!(
        redacted(input, &["", "exact-secret", "exact"]),
        "hola: Bearer <redacted>, <redacted>, <redacted>; <redacted> and <redacted>"
    );
    assert_eq!(redacted("βbearer\t字", &[]), "βbearer\t字");
}

#[test]
fn credentials_are_replaced_privately_and_removed_without_rotating_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config/ai-auth.toml");
    assert_eq!(load_credential(&path).unwrap(), None);
    let host_id = super::storage::load_or_create_host_id(&path, None).unwrap();
    let mut credential = AiCredential {
        host_id: host_id.clone(),
        access_token: "sample".into(),
        refresh_token: Some("before".into()),
        ..AiCredential::default()
    };
    save_credential(&path, &credential).unwrap();
    credential.refresh_token = Some("rotated".into());
    save_credential(&path, &credential).unwrap();
    assert_eq!(load_credential(&path).unwrap(), Some(credential));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    delete_credential(&path).unwrap();
    delete_credential(&path).unwrap();
    assert_eq!(load_credential(&path).unwrap(), None);
    assert_eq!(
        super::storage::load_or_create_host_id(&path, None).unwrap(),
        host_id
    );
}

#[test]
fn audit_entries_append_one_record_per_line_under_local_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut entry = core_ai::AuditEntry {
        timestamp_unix: 123,
        provider: "chatgpt".into(),
        model: "example".into(),
        action: "chat".into(),
        note_path: Some("first\nnote.md".into()),
        char_count: 100,
        tool_name: None,
    };
    append_audit_entry(dir.path(), &entry).unwrap();
    entry.action = "summarize".into();
    append_audit_entry(dir.path(), &entry).unwrap();
    let log = std::fs::read_to_string(dir.path().join(".app/local/ai-log.jsonl")).unwrap();
    let records: Vec<serde_json::Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["note_path"], "first\nnote.md");
    assert_eq!(records[1]["action"], "summarize");
}

async fn browser(addr: &str, target: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn callback_ignores_favicon_and_wrong_state_without_echoing_code() {
    let server = LoopbackServer::bind_port(0).await.unwrap();
    let uri = server.redirect_uri();
    let addr = uri
        .trim_start_matches("http://")
        .trim_end_matches("/callback");
    let visit = async {
        assert!(
            browser(addr, "/favicon.ico")
                .await
                .starts_with("HTTP/1.1 404")
        );
        assert!(
            browser(addr, "/callback?code=wrong&state=old")
                .await
                .starts_with("HTTP/1.1 400")
        );
        let page = browser(
            addr,
            "/callback?code=secret%2Bcode&state=expected&client_id=app",
        )
        .await;
        assert!(page.starts_with("HTTP/1.1 200"));
        assert!(page.contains("Puedes cerrar esta pestaña"));
        assert!(!page.contains("secret"));
    };
    let (callback, ()) = tokio::join!(
        server.wait_for_state(Some("expected"), Duration::from_secs(5), true),
        visit
    );
    assert_eq!(callback.unwrap().code.as_deref(), Some("secret+code"));
}

#[tokio::test]
async fn callback_can_be_cancelled_or_time_out() {
    use super::loopback::LoopbackError;
    let server = LoopbackServer::bind_port(0).await.unwrap();
    let (cancel, receive) = oneshot::channel();
    cancel.send(()).unwrap();
    assert_eq!(
        server
            .wait_for_callback(receive, Duration::from_secs(1), false)
            .await
            .unwrap_err(),
        LoopbackError::Cancelled
    );
    let server = LoopbackServer::bind_port(0).await.unwrap();
    let (_cancel, receive) = oneshot::channel();
    assert_eq!(
        server
            .wait_for_callback(receive, Duration::from_millis(10), false)
            .await
            .unwrap_err(),
        LoopbackError::TimedOut
    );
}

#[tokio::test]
async fn reqwest_delivers_chunks_before_response_finishes() {
    use core_ai::http::{HttpClient, HttpRequest, Method};
    use core_ai::reqwest_http::ReqwestHttp;
    use std::ops::ControlFlow;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let (seen, received) = oneshot::channel();
    let server = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\none")
            .await
            .unwrap();
        received.await.unwrap();
        socket.write_all(b"two").await.unwrap();
    };
    let client = async {
        let client = ReqwestHttp::new().unwrap();
        let mut seen = Some(seen);
        let mut response = Vec::new();
        let head = client
            .request_stream(
                HttpRequest {
                    method: Method::Get,
                    url: format!("http://{address}/"),
                    headers: Vec::new(),
                    body: Vec::new(),
                },
                &mut |chunk| {
                    response.extend_from_slice(chunk);
                    if response == b"one"
                        && let Some(seen) = seen.take()
                    {
                        seen.send(()).unwrap();
                    }
                    ControlFlow::Continue(())
                },
            )
            .await
            .unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(response, b"onetwo");
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, client);
    })
    .await
    .unwrap();
}

#[test]
fn ui_reduces_auth_cancellation_streaming_cards_and_sign_out() {
    let mut ui = AiUi::default();
    assert!(ui.begin(&AiEffect::StartOAuth { lang_es: false }));
    assert_eq!(ui.auth_phase, AuthPhase::Starting);
    assert_eq!(
        ui.apply(AiEvent::AuthUrlReady("http://example.test".into()))
            .as_deref(),
        Some("http://example.test")
    );
    assert_eq!(ui.auth_phase, AuthPhase::WaitingForBrowser);
    let (cancel, mut receive) = oneshot::channel();
    ui.attach(EffectHandle(cancel));
    assert!(ui.cancel());
    assert_eq!(receive.try_recv(), Ok(()));
    assert!(ui.apply(AiEvent::AuthUrlReady("ignored".into())).is_none());
    assert!(!ui.begin(&AiEffect::SignOut));
    ui.apply(AiEvent::Finished(Err(AiError::Cancelled)));
    assert_eq!(ui.auth_phase, AuthPhase::SignedOut);

    assert!(ui.begin(&AiEffect::StartOAuth { lang_es: false }));
    ui.apply(AiEvent::ExchangingCode);
    ui.apply(AiEvent::AccountConnected(AccountInfo {
        email: Some("student@example.test".into()),
        name: None,
    }));
    ui.apply(AiEvent::Finished(Ok(())));
    assert_eq!(ui.auth_phase, AuthPhase::Ready);

    let input = || RequestInput {
        vault_root: PathBuf::from("vault"),
        context: None,
        request: chat_request("example", "", &[], "question", Language::En),
    };
    assert!(ui.begin(&AiEffect::SendChat(input())));
    ui.apply(AiEvent::Delta("one".into()));
    ui.apply(AiEvent::Delta(" two".into()));
    assert_eq!(ui.turns[0].response, "one two");
    ui.apply(AiEvent::Completed {
        full_text: "one two".into(),
    });
    ui.apply(AiEvent::Finished(Ok(())));
    assert_eq!(ui.chat_history()[1].content, "one two");
    assert_eq!(ui.request_phase, RequestPhase::Completed);

    assert!(ui.begin(&AiEffect::SendChat(input())));
    ui.apply(AiEvent::Finished(Err(AiError::Network("sk-secret".into()))));
    assert!(!format!("{:?}", ui.request_phase).contains("sk-secret"));
    assert_eq!(ui.chat_history().len(), 2);

    assert!(ui.begin(&AiEffect::SuggestFlashcards(input())));
    ui.apply(AiEvent::FlashcardsReady(vec![(
        VaultPath::new("Note.md").unwrap(),
        SuggestedFlashcard {
            kind: SuggestedCardKind::SingleLine,
            question: "Q".into(),
            answer: "A".into(),
            markdown: "Q :: A".into(),
        },
    )]));
    ui.apply(AiEvent::Finished(Ok(())));
    assert!(ui.proposals[0].selected);
    assert!(ui.toggle_flashcard(0));
    assert!(!ui.proposals[0].selected);
    assert!(!ui.toggle_flashcard(1));

    assert!(ui.begin(&AiEffect::SignOut));
    ui.apply(AiEvent::SignedOut);
    ui.apply(AiEvent::Finished(Ok(())));
    assert_eq!(ui.auth_phase, AuthPhase::SignedOut);
    assert_eq!(ui.request_phase, RequestPhase::Idle);
    assert!(ui.account.is_none() && ui.turns.is_empty() && ui.proposals.is_empty());
}

#[test]
fn worker_loads_device_state_and_signs_out_without_network() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ai-auth.toml");
    save_credential(
        &path,
        &AiCredential {
            access_token: "sample".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let (send, events) = std::sync::mpsc::channel();
    let _handle = spawn_effect(path.clone(), AiEffect::LoadCredential, move |event| {
        send.send(event).unwrap();
    })
    .unwrap();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(AiEvent::CredentialLoaded(Some(_)))
    ));
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(AiEvent::Finished(Ok(())))
    ));
    let (send, events) = std::sync::mpsc::channel();
    let _handle = spawn_effect(path.clone(), AiEffect::SignOut, move |event| {
        send.send(event).unwrap();
    })
    .unwrap();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(AiEvent::SignedOut)
    ));
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(AiEvent::Finished(Ok(())))
    ));
    assert!(!path.exists());
}

// ---------------------------------------------------------------------------------------------
// The persistent worker over a scripted transport
// ---------------------------------------------------------------------------------------------

mod persistent_worker {
    use std::collections::{BTreeMap, VecDeque};
    use std::ops::ControlFlow;
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use core_ai::http::{HttpClient, HttpRequest, HttpResponse, StreamHead};
    use core_ai::oauth::{OAuthConfig, PLAN_SCOPE};
    use core_ai::{
        AiError, ChatMessage, ChatRequest, NoteContextSummary, TransportError, all_tool_definitions,
    };
    use core_config::{AiCredential, Language};
    use core_index::Index;
    use core_vault::VaultPath;
    use serde_json::{Value, json};

    use crate::ai::folder::{FolderRequest, FolderScope};
    use crate::ai::storage::{load_credential, save_credential};
    use crate::ai::tools::{ToolProposal, VaultSnapshot};
    use crate::ai::worker::{
        AgentRequestInput, AiWorker, ProviderSettings, WorkerCommand, WorkerEvent,
    };

    const TOKEN_URL: &str = "https://auth.example.test/oauth/token";
    const API_KEY: &str = "sk-worker-test-secret";

    enum Scripted {
        Respond(HttpResponse),
        /// Never answers, like a stalled connection; only cancellation ends it.
        Hang,
    }

    /// A `Send` transport that answers in order and records each URL and body.
    #[derive(Clone, Default)]
    struct ScriptedHttp {
        script: Arc<Mutex<VecDeque<Scripted>>>,
        seen: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl ScriptedHttp {
        fn respond(&self, status: u16, headers: &[(&str, &str)], body: &str) -> &Self {
            self.script
                .lock()
                .unwrap()
                .push_back(Scripted::Respond(HttpResponse {
                    status,
                    headers: headers
                        .iter()
                        .map(|&(key, value)| (key.into(), value.into()))
                        .collect(),
                    body: body.as_bytes().to_vec(),
                }));
            self
        }

        fn hang(&self) -> &Self {
            self.script.lock().unwrap().push_back(Scripted::Hang);
            self
        }

        fn urls(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .map(|(url, _)| url.clone())
                .collect()
        }

        fn bodies(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .map(|(_, body)| body.clone())
                .collect()
        }

        async fn next(&self, request: HttpRequest) -> HttpResponse {
            self.seen.lock().unwrap().push((
                request.url.clone(),
                String::from_utf8_lossy(&request.body).into_owned(),
            ));
            let next = self.script.lock().unwrap().pop_front();
            match next {
                Some(Scripted::Respond(response)) => response,
                Some(Scripted::Hang) => std::future::pending().await,
                None => panic!("unscripted request to {}", request.url),
            }
        }
    }

    impl HttpClient for ScriptedHttp {
        async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            Ok(self.next(request).await)
        }

        async fn request_stream(
            &self,
            request: HttpRequest,
            on_chunk: &mut dyn FnMut(&[u8]) -> ControlFlow<()>,
        ) -> Result<StreamHead, TransportError> {
            let HttpResponse {
                status,
                headers,
                body,
            } = self.next(request).await;
            let error_body = if (200..300).contains(&status) {
                for chunk in body.chunks(7) {
                    if on_chunk(chunk).is_break() {
                        break;
                    }
                }
                Vec::new()
            } else {
                body
            };
            Ok(StreamHead {
                status,
                headers,
                error_body,
            })
        }
    }

    fn sse(events: &[(&str, Value)]) -> String {
        events
            .iter()
            .map(|(name, data)| format!("event: {name}\ndata: {data}\n\n"))
            .collect()
    }

    fn text_stream(text: &str) -> String {
        sse(&[
            ("response.output_text.delta", json!({ "delta": text })),
            (
                "response.completed",
                json!({"response":{"usage":{"input_tokens":5,"output_tokens":2}}}),
            ),
        ])
    }

    fn cards_stream(cards: Value) -> String {
        text_stream(&json!({ "cards": cards }).to_string())
    }

    fn card(question: &str, answer: &str) -> Value {
        json!({"kind":"single_line","question":question,"answer":answer,"markdown":""})
    }

    struct Harness {
        worker: AiWorker,
        events: Receiver<WorkerEvent>,
        http: ScriptedHttp,
        dir: tempfile::TempDir,
    }

    impl Harness {
        fn new(credential: AiCredential) -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("vault")).unwrap();
            let path = dir.path().join("config/ai-auth.toml");
            save_credential(&path, &credential).unwrap();
            let http = ScriptedHttp::default();
            let (send, events) = channel();
            let worker = AiWorker::spawn_with(
                http.clone(),
                OAuthConfig {
                    authorize_endpoint: "https://auth.example.test/authorize".into(),
                    token_endpoint: TOKEN_URL.into(),
                },
                path,
                move |event| {
                    let _ = send.send(event);
                },
            )
            .unwrap();
            Self {
                worker,
                events,
                http,
                dir,
            }
        }

        fn api_key() -> Self {
            Self::new(AiCredential {
                api_key: Some(API_KEY.into()),
                ..AiCredential::default()
            })
        }

        fn credential_path(&self) -> std::path::PathBuf {
            self.dir.path().join("config/ai-auth.toml")
        }

        fn vault(&self) -> std::path::PathBuf {
            self.dir.path().join("vault")
        }

        /// Every event until `Finished` of `request_id`, which is returned last.
        fn until_finished(&self, request_id: u64) -> (Vec<WorkerEvent>, Result<(), AiError>) {
            let mut seen = Vec::new();
            loop {
                let event = self
                    .events
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the worker answers");
                if let WorkerEvent::Finished {
                    request_id: id,
                    result,
                } = &event
                    && *id == request_id
                {
                    return (seen, result.clone());
                }
                seen.push(event);
            }
        }

        fn wait_for(&self, mut matches: impl FnMut(&WorkerEvent) -> bool) -> Vec<WorkerEvent> {
            let mut seen = Vec::new();
            loop {
                let event = self
                    .events
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the expected event arrives");
                let done = matches(&event);
                seen.push(event);
                if done {
                    return seen;
                }
            }
        }
    }

    fn openai() -> ProviderSettings {
        ProviderSettings {
            provider: "openai".into(),
            base_url: String::new(),
        }
    }

    fn chatgpt() -> ProviderSettings {
        ProviderSettings {
            provider: "chatgpt".into(),
            base_url: String::new(),
        }
    }

    fn context(path: &str, chars: usize) -> NoteContextSummary {
        NoteContextSummary {
            path: path.into(),
            used_selection: false,
            char_count: chars,
            truncated: false,
            extra_notes: 0,
            source_chars: chars,
        }
    }

    fn chat(vault: &std::path::Path, prompt: &str) -> AgentRequestInput {
        AgentRequestInput {
            vault_root: vault.to_path_buf(),
            context: None,
            request: ChatRequest::new("gpt-test", "", vec![ChatMessage::user(prompt)]),
            max_steps: 1,
            snapshot: None,
            action: "chat".into(),
        }
    }

    fn deltas(events: &[WorkerEvent]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                WorkerEvent::Delta { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn one_worker_runs_requests_in_order_and_tracks_pending_ids() {
        let harness = Harness::api_key();
        harness
            .http
            .respond(200, &[], &text_stream("first"))
            .respond(200, &[], &text_stream("second"));
        let first = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "one"),
            })
            .unwrap();
        let second = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "two"),
            })
            .unwrap();
        assert!(second > first, "IDs grow");
        let (events, result) = harness.until_finished(first);
        assert_eq!(result, Ok(()));
        assert_eq!(deltas(&events), "first");
        assert!(events.iter().any(|event| matches!(
            event,
            WorkerEvent::Completed { request_id, full_text } if *request_id == first && full_text == "first"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            WorkerEvent::Usage { usage, .. } if usage.input_tokens == 5
        )));
        let (events, result) = harness.until_finished(second);
        assert_eq!(result, Ok(()));
        assert_eq!(deltas(&events), "second");
        assert!(!harness.worker.is_pending(first));
        assert!(!harness.worker.is_pending(second));
        assert_eq!(harness.http.urls().len(), 2, "one request each, no retries");
    }

    #[test]
    fn a_cancel_command_stops_a_stalled_request() {
        let harness = Harness::api_key();
        harness.http.hang();
        let stalled = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "slow"),
            })
            .unwrap();
        assert!(harness.worker.is_pending(stalled));
        harness.wait_for(|event| matches!(event, WorkerEvent::StepStarted { .. }));
        harness
            .worker
            .send(WorkerCommand::Cancel {
                request_id: stalled,
            })
            .unwrap();
        let (_, result) = harness.until_finished(stalled);
        assert_eq!(result, Err(AiError::Cancelled));
        assert!(!harness.worker.is_pending(stalled));
    }

    #[test]
    fn sign_out_during_a_request_cancels_it_and_still_signs_out() {
        let harness = Harness::new(AiCredential {
            access_token: "access-before".into(),
            refresh_token: Some("refresh-before".into()),
            issued_client_id: Some("client".into()),
            scopes: vec![PLAN_SCOPE.into()],
            api_key: Some(API_KEY.into()),
            ..AiCredential::default()
        });
        harness.http.hang();
        let running = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: chatgpt(),
                input: chat(&harness.vault(), "slow"),
            })
            .unwrap();
        harness.wait_for(|event| matches!(event, WorkerEvent::StepStarted { .. }));
        let sign_out = harness
            .worker
            .send(WorkerCommand::SignOut {
                clear_api_key: false,
            })
            .unwrap();
        let (_, result) = harness.until_finished(running);
        assert_eq!(result, Err(AiError::Cancelled));
        let (events, result) = harness.until_finished(sign_out);
        assert_eq!(result, Ok(()), "the sign-out is never dropped");
        assert!(
            events
                .iter()
                .any(|event| matches!(event, WorkerEvent::SignedOut))
        );
        let left = load_credential(&harness.credential_path())
            .unwrap()
            .unwrap_or_default();
        assert!(!left.is_connected(), "the ChatGPT tokens are gone");
        assert_eq!(left.api_key.as_deref(), Some(API_KEY), "the API key stays");
    }

    fn chatgpt_harness() -> Harness {
        Harness::new(AiCredential {
            host_id: "urn:uuid:00000000-0000-4000-8000-000000000000".into(),
            issued_client_id: Some("client".into()),
            access_token: "access-before".into(),
            refresh_token: Some("refresh-before".into()),
            expires_at: Some(u64::MAX / 2),
            scopes: vec![PLAN_SCOPE.into()],
            ..AiCredential::default()
        })
    }

    #[test]
    fn a_401_refreshes_once_persists_the_rotated_token_and_retries() {
        let harness = chatgpt_harness();
        harness
            .http
            .respond(401, &[], r#"{"error":{"code":"invalid_token"}}"#)
            .respond(
                200,
                &[],
                &json!({
                    "access_token": "access-after",
                    "refresh_token": "refresh-after",
                    "expires_in": 3600,
                    "scope": format!("openid {PLAN_SCOPE}"),
                })
                .to_string(),
            )
            .respond(200, &[], &text_stream("after refresh"));
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: chatgpt(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()));
        assert_eq!(deltas(&events), "after refresh");
        let urls = harness.http.urls();
        assert_eq!(urls.len(), 3);
        assert_eq!(urls[1], TOKEN_URL, "the refresh sits between the attempts");
        assert!(harness.http.bodies()[1].contains("refresh_token=refresh-before"));
        let saved = load_credential(&harness.credential_path())
            .unwrap()
            .unwrap();
        assert_eq!(saved.access_token, "access-after");
        assert_eq!(saved.refresh_token.as_deref(), Some("refresh-after"));
    }

    #[test]
    fn a_second_401_fails_without_another_refresh() {
        let harness = chatgpt_harness();
        harness
            .http
            .respond(401, &[], "{}")
            .respond(
                200,
                &[],
                r#"{"access_token":"access-after","refresh_token":"refresh-after","expires_in":3600}"#,
            )
            .respond(401, &[], "{}");
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: chatgpt(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        let (_, result) = harness.until_finished(id);
        assert_eq!(result, Err(AiError::Unauthorized));
        assert_eq!(
            harness.http.urls().len(),
            3,
            "exactly one refresh and retry"
        );
    }

    #[test]
    fn a_failure_after_partial_text_is_not_retried() {
        let harness = chatgpt_harness();
        let body = sse(&[
            ("response.output_text.delta", json!({"delta":"partial "})),
            (
                "response.failed",
                json!({"response":{"error":{"code":"invalid_token"}}}),
            ),
        ]);
        harness.http.respond(200, &[], &body);
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: chatgpt(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Err(AiError::Unauthorized));
        assert_eq!(deltas(&events), "partial ");
        assert_eq!(
            harness.http.urls().len(),
            1,
            "no refresh or retry once text was shown"
        );
        let saved = load_credential(&harness.credential_path())
            .unwrap()
            .unwrap();
        assert_eq!(saved.access_token, "access-before");
    }

    #[test]
    fn a_429_waits_for_retry_after_then_succeeds() {
        let harness = Harness::api_key();
        harness
            .http
            .respond(429, &[("Retry-After", "1")], "{}")
            .respond(200, &[], &text_stream("ok"));
        let started = Instant::now();
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()));
        assert_eq!(deltas(&events), "ok");
        assert!(started.elapsed() >= Duration::from_millis(900), "it waited");
        assert_eq!(harness.http.urls().len(), 2);
    }

    #[test]
    fn rate_limit_retries_are_bounded() {
        let harness = Harness::api_key();
        for _ in 0..3 {
            harness.http.respond(429, &[("Retry-After", "1")], "{}");
        }
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        let (_, result) = harness.until_finished(id);
        assert!(matches!(result, Err(AiError::RateLimited { .. })));
        assert_eq!(harness.http.urls().len(), 3, "two retries at most");
    }

    #[test]
    fn cancelling_during_the_rate_limit_wait_returns_at_once() {
        let harness = Harness::api_key();
        harness.http.respond(429, &[("Retry-After", "15")], "{}");
        let id = harness
            .worker
            .send(WorkerCommand::RunChat {
                provider: openai(),
                input: chat(&harness.vault(), "hi"),
            })
            .unwrap();
        harness.wait_for(|event| matches!(event, WorkerEvent::StepStarted { .. }));
        // Give the worker a moment to read the 429 and start sleeping.
        std::thread::sleep(Duration::from_millis(100));
        let cancelled_at = Instant::now();
        harness.worker.cancel(id);
        let (_, result) = harness.until_finished(id);
        assert_eq!(result, Err(AiError::Cancelled));
        assert!(cancelled_at.elapsed() < Duration::from_secs(3));
    }

    fn folder_request(harness: &Harness, notes: &[(&str, &str)]) -> FolderRequest {
        let mut index = Index::new();
        for (path, source) in notes {
            index.upsert(VaultPath::new(path).unwrap(), source);
        }
        FolderRequest {
            vault_root: harness.vault(),
            scope: FolderScope::Root,
            model: "gpt-test".into(),
            language: Language::En,
            instructions: String::new(),
            index: Arc::new(index),
            dirty: Default::default(),
        }
    }

    #[test]
    fn a_folder_streams_each_note_and_keeps_cards_when_one_note_fails() {
        let harness = Harness::api_key();
        harness
            .http
            .respond(200, &[], &cards_stream(json!([card("First?", "One")])))
            .respond(503, &[], r#"{"error":{"code":"server_is_overloaded"}}"#)
            .respond(
                200,
                &[],
                &cards_stream(json!([card("Third?", "Three"), card("Old?", "Known")])),
            );
        let request = folder_request(
            &harness,
            &[
                ("A.md", "Alpha text"),
                ("B.md", "Beta text"),
                ("C.md", "Gamma text"),
            ],
        );
        let existing = BTreeMap::from([("C.md".to_owned(), vec!["old? ::  known".to_owned()])]);
        let id = harness
            .worker
            .send(WorkerCommand::SuggestFolderFlashcards {
                provider: openai(),
                request,
                existing_by_note: existing,
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()), "one success is enough to finish");
        let progress: Vec<(usize, usize, String)> = events
            .iter()
            .filter_map(|event| match event {
                WorkerEvent::FolderProgress {
                    current,
                    total,
                    note_path,
                    ..
                } => Some((*current, *total, note_path.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            progress,
            [
                (1, 3, "A.md".to_owned()),
                (2, 3, "B.md".to_owned()),
                (3, 3, "C.md".to_owned())
            ]
        );
        let chunks: Vec<Vec<(String, String)>> = events
            .iter()
            .filter_map(|event| match event {
                WorkerEvent::FlashcardsChunk { cards, .. } => Some(
                    cards
                        .iter()
                        .map(|(path, card)| (path.as_str().to_owned(), card.question.clone()))
                        .collect(),
                ),
                _ => None,
            })
            .collect();
        assert_eq!(
            chunks,
            [
                vec![("A.md".to_owned(), "First?".to_owned())],
                vec![("C.md".to_owned(), "Third?".to_owned())],
            ],
            "the first note's cards are kept and the known card is dropped"
        );
        let failures: Vec<(&str, &AiError)> = events
            .iter()
            .filter_map(|event| match event {
                WorkerEvent::FolderPartialFailure {
                    note_path, error, ..
                } => Some((note_path.as_str(), error)),
                _ => None,
            })
            .collect();
        assert_eq!(failures, [("B.md", &AiError::ServerUnavailable)]);
        // The failure arrives between the first and third notes, in order.
        let order: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                WorkerEvent::FolderProgress { .. } => Some("progress"),
                WorkerEvent::FlashcardsChunk { .. } => Some("chunk"),
                WorkerEvent::FolderPartialFailure { .. } => Some("failure"),
                _ => None,
            })
            .collect();
        assert_eq!(
            order,
            [
                "progress", "chunk", "progress", "failure", "progress", "chunk"
            ]
        );
    }

    #[test]
    fn a_folder_where_every_note_fails_reports_the_error() {
        let harness = Harness::api_key();
        harness.http.respond(503, &[], "{}").respond(503, &[], "{}");
        let request = folder_request(&harness, &[("A.md", "Alpha"), ("B.md", "Beta")]);
        let id = harness
            .worker
            .send(WorkerCommand::SuggestFolderFlashcards {
                provider: openai(),
                request,
                existing_by_note: BTreeMap::new(),
            })
            .unwrap();
        let (_, result) = harness.until_finished(id);
        assert_eq!(result, Err(AiError::ServerUnavailable));
    }

    #[test]
    fn note_cards_drop_known_ones_and_count_invalid_ones() {
        let harness = Harness::api_key();
        harness.http.respond(
            200,
            &[],
            &cards_stream(json!([
                card("What is ATP?", "Energy"),
                card("Known?", "Yes"),
                {"kind":"single_line","question":"Broken :: card","answer":"x","markdown":""},
                {"kind":"mystery"},
                card("What is DNA?", "Genes"),
            ])),
        );
        let mut input = chat(&harness.vault(), "cards");
        input.context = Some(context("Bio.md", 40));
        input.action = "suggest-flashcards".into();
        let id = harness
            .worker
            .send(WorkerCommand::SuggestFlashcards {
                provider: openai(),
                input,
                existing_cards: vec!["known?  ::  YES".into()],
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()));
        let Some(WorkerEvent::FlashcardsChunk { cards, skipped, .. }) = events
            .iter()
            .find(|event| matches!(event, WorkerEvent::FlashcardsChunk { .. }))
        else {
            panic!("a chunk of cards");
        };
        let questions: Vec<&str> = cards
            .iter()
            .map(|(path, card)| {
                assert_eq!(path.as_str(), "Bio.md");
                card.question.as_str()
            })
            .collect();
        assert_eq!(questions, ["What is ATP?", "What is DNA?"]);
        assert_eq!(*skipped, 2, "invalid cards are counted, not fatal");
        let sent = &harness.http.bodies()[0];
        assert!(
            sent.contains("known?  ::  YES"),
            "the model is told what exists"
        );
    }

    #[test]
    fn the_audit_log_records_metadata_only() {
        const BODY: &str = "Private lecture notes about mitochondria.";
        const PROMPT: &str = "Secret question about my exam";
        let harness = Harness::api_key();
        let call = json!({"type":"function_call","id":"fc_1","call_id":"call_1","name":"read_note","arguments":"{\"path\":\"Bio.md\"}"});
        harness
            .http
            .respond(
                200,
                &[],
                &sse(&[
                    (
                        "response.output_item.added",
                        json!({"output_index":0,"item": call}),
                    ),
                    ("response.output_item.done", json!({ "item": call })),
                    ("response.completed", json!({"response":{}})),
                ]),
            )
            .respond(200, &[], &text_stream("It makes energy."));
        let mut index = Index::new();
        index.upsert(VaultPath::new("Bio.md").unwrap(), BODY);
        let mut input = chat(&harness.vault(), PROMPT);
        input.request = input.request.with_tools(all_tool_definitions(true));
        input.max_steps = 4;
        input.snapshot = Some(VaultSnapshot::new(Arc::new(index)));
        input.context = Some(context("Bio.md", 123));
        let id = harness
            .worker
            .send(WorkerCommand::RunAgentTurn {
                provider: openai(),
                input,
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()));
        assert!(events.iter().any(|event| matches!(
            event,
            WorkerEvent::ToolCallFinished { name, is_error: false, .. } if name == "read_note"
        )));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, WorkerEvent::StepStarted { step: 2, .. }))
        );
        assert_eq!(deltas(&events), "It makes energy.");
        assert!(
            harness.http.bodies()[1].contains("mitochondria"),
            "the tool output reached the model"
        );

        let log = std::fs::read_to_string(harness.vault().join(".app/local/ai-log.jsonl")).unwrap();
        for secret in [BODY, "mitochondria", PROMPT, "Secret question", API_KEY] {
            assert!(!log.contains(secret), "the log never holds {secret:?}");
        }
        let records: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(records.len(), 3, "two model requests and one tool call");
        for record in &records {
            assert_eq!(record["provider"], "openai");
            assert_eq!(record["model"], "gpt-test");
            assert!(record["timestamp_unix"].as_u64().unwrap() > 0);
        }
        assert_eq!(records[0]["action"], "chat");
        assert_eq!(records[0]["char_count"], 123);
        assert_eq!(records[0]["note_path"], "Bio.md");
        assert!(records[0]["tool_name"].is_null());
        let tool = records
            .iter()
            .find(|record| record["action"] == "tool-call")
            .expect("the tool call is audited");
        assert_eq!(tool["tool_name"], "read_note");
        assert_eq!(tool["note_path"], "Bio.md");
        assert!(tool["char_count"].as_u64().unwrap() > 0);
    }

    #[test]
    fn agent_proposals_reach_the_ui_as_events() {
        let harness = Harness::api_key();
        let call = json!({"type":"function_call","id":"fc_1","call_id":"call_1","name":"propose_quiz_question","arguments": json!({"question":"Why do cells need ATP?","source_paths":["Bio.md"],"hints":["Think energy"],"rubric_points":["energy currency"]}).to_string()});
        harness
            .http
            .respond(
                200,
                &[],
                &sse(&[
                    (
                        "response.output_item.added",
                        json!({"output_index":0,"item": call}),
                    ),
                    ("response.output_item.done", json!({ "item": call })),
                    ("response.completed", json!({"response":{}})),
                ]),
            )
            .respond(200, &[], &text_stream("Try answering."));
        let mut index = Index::new();
        index.upsert(VaultPath::new("Bio.md").unwrap(), "ATP is energy.");
        let mut input = chat(&harness.vault(), "quiz me");
        input.request = input.request.with_tools(all_tool_definitions(true));
        input.max_steps = 4;
        input.snapshot = Some(VaultSnapshot::new(Arc::new(index)));
        let id = harness
            .worker
            .send(WorkerCommand::RunAgentTurn {
                provider: openai(),
                input,
            })
            .unwrap();
        let (events, result) = harness.until_finished(id);
        assert_eq!(result, Ok(()));
        let quiz = events.iter().find_map(|event| match event {
            WorkerEvent::Proposal {
                proposal: ToolProposal::QuizQuestion(quiz),
                ..
            } => Some(quiz),
            _ => None,
        });
        assert_eq!(
            quiz.expect("a quiz proposal").question,
            "Why do cells need ATP?"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Reducer: history window and queued sign-out
// ---------------------------------------------------------------------------------------------

fn chat_input(prompt: &str) -> RequestInput {
    RequestInput {
        vault_root: PathBuf::new(),
        context: None,
        request: chat_request("m", "", &[], prompt, Language::En),
    }
}

fn answered(ui: &mut AiUi, prompt: &str, answer: &str) {
    assert!(ui.begin(&AiEffect::SendChat(chat_input(prompt))));
    ui.apply(AiEvent::Completed {
        full_text: answer.into(),
    });
    ui.apply(AiEvent::Finished(Ok(())));
}

#[test]
fn the_history_window_counts_characters_and_keeps_only_whole_answered_pairs() {
    let mut ui = AiUi::default();
    answered(&mut ui, "ab", "cd"); // 4 chars
    // A failed turn and a stopped one never reach the history.
    assert!(ui.begin(&AiEffect::SendChat(chat_input("failed"))));
    ui.apply(AiEvent::Delta("half".into()));
    ui.apply(AiEvent::Finished(Err(AiError::ServerUnavailable)));
    assert!(ui.begin(&AiEffect::SendChat(chat_input("stopped"))));
    ui.apply(AiEvent::Delta("half".into()));
    assert!(ui.mark_cancelling());
    ui.apply(AiEvent::Finished(Err(AiError::Cancelled)));
    answered(&mut ui, "éé", "ñ"); // 3 chars, not 5 bytes

    let everything = ui.chat_history();
    let contents: Vec<&str> = everything.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(contents.len(), 4);
    assert_eq!(contents[0], "ab");
    assert!(contents[2].ends_with("éé"));
    assert!(everything[0].role == ChatRole::User && everything[1].role == ChatRole::Assistant);

    let user = |prompt: &str| {
        chat_input(prompt)
            .request
            .messages
            .last()
            .unwrap()
            .content
            .chars()
            .count()
    };
    let newest = user("éé") + 1;
    let oldest = user("ab") + 2;
    assert_eq!(
        ui.chat_history_windowed(newest).len(),
        2,
        "exactly the newest pair fits"
    );
    assert_eq!(
        ui.chat_history_windowed(newest - 1).len(),
        0,
        "never half a pair"
    );
    assert_eq!(ui.chat_history_windowed(newest + oldest).len(), 4);
    assert_eq!(ui.chat_history_windowed(newest + oldest - 1).len(), 2);
}

#[test]
fn sign_out_is_never_accepted_over_a_running_operation() {
    let mut ui = AiUi::default();
    for effect in [
        AiEffect::SendChat(chat_input("q")),
        AiEffect::SuggestFlashcards(chat_input("cards")),
        AiEffect::InlineEdit(chat_input("rewrite")),
        AiEffect::RefreshAndFetchModels,
    ] {
        assert!(ui.begin(&effect));
        assert!(!ui.begin(&AiEffect::SignOut), "it waits for the operation");
        ui.pending_sign_out = true;
        assert!(ui.mark_cancelling());
        ui.apply(AiEvent::Finished(Err(AiError::Cancelled)));
        assert!(!ui.is_busy());
        // The shell starts the queued sign-out as soon as the operation ends.
        assert!(ui.pending_sign_out);
        assert!(ui.begin(&AiEffect::SignOut));
        assert_eq!(ui.auth_phase, AuthPhase::SigningOut);
        ui.apply(AiEvent::SignedOut);
        ui.apply(AiEvent::Finished(Ok(())));
        assert_eq!(ui.auth_phase, AuthPhase::SignedOut);
        ui.pending_sign_out = false;
    }
}
