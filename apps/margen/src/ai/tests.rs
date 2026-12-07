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
