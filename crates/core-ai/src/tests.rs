use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::ops::ControlFlow;
use std::task::{Context, Poll, Waker};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use core_config::{AiCredential, Language};
use serde_json::{Value, json};
use url::{Url, form_urlencoded};

use super::*;
use crate::http::{HttpClient, HttpRequest, HttpResponse, StreamHead};
use crate::oauth::*;
use crate::sse::{SseDecoder, SseEvent};

#[derive(Default)]
struct ScriptedHttp {
    requests: RefCell<Vec<HttpRequest>>,
    responses: RefCell<VecDeque<HttpResponse>>,
    delivered_bytes: RefCell<usize>,
}

impl ScriptedHttp {
    fn queue(&self, status: u16, headers: &[(&str, &str)], body: &str) {
        self.responses.borrow_mut().push_back(HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|&(key, value)| (key.into(), value.into()))
                .collect(),
            body: body.as_bytes().to_vec(),
        });
    }

    fn take(&self, request: HttpRequest) -> HttpResponse {
        self.requests.borrow_mut().push(request);
        self.responses
            .borrow_mut()
            .pop_front()
            .expect("scripted HTTP response")
    }
}

impl HttpClient for ScriptedHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        Ok(self.take(request))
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
        } = self.take(request);
        let error_body = if (200..300).contains(&status) {
            for chunk in body.chunks(1) {
                *self.delivered_bytes.borrow_mut() += chunk.len();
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

impl HttpClient for &ScriptedHttp {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        (*self).request(request).await
    }

    async fn request_stream(
        &self,
        request: HttpRequest,
        on_chunk: &mut dyn FnMut(&[u8]) -> ControlFlow<()>,
    ) -> Result<StreamHead, TransportError> {
        (*self).request_stream(request, on_chunk).await
    }
}

fn ready<T>(future: impl Future<Output = T>) -> T {
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("scripted requests do not perform I/O"),
    }
}

fn start(config: &OAuthConfig, issued_id: Option<&str>) -> PendingOAuth {
    start_auth(
        config,
        &host_id([0; 16]),
        issued_id,
        "http://127.0.0.1:31415/callback",
        OAuthEntropy {
            verifier: [1; 32],
            state: [2; 32],
            nonce: [3; 32],
        },
    )
    .unwrap()
}

#[test]
fn pkce_matches_rfc_7636_and_host_id_is_a_v4_uuid() {
    assert_eq!(
        pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_eq!(
        host_id([0; 16]),
        "urn:uuid:00000000-0000-4000-8000-000000000000"
    );
    let digest = crate::sha256::digest(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hex,
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn oauth_registers_and_reuses_issued_id_then_exchanges_and_rotates() {
    let config = OAuthConfig {
        authorize_endpoint: "https://auth.example.test/authorize?existing=1".into(),
        token_endpoint: "https://auth.example.test/token".into(),
    };
    let pending = start(&config, None);
    let params = |pending: &PendingOAuth| {
        Url::parse(&pending.authorization_url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect::<std::collections::HashMap<_, _>>()
    };
    let first = params(&pending);
    assert_eq!(first["existing"], "1");
    assert_eq!(first["client_id"], DYNAMIC_CLIENT_ID);
    assert_eq!(first["agent_name_hint"], AGENT_NAME_HINT);
    assert_eq!(first["ext_agent_host_id"], host_id([0; 16]));
    assert_eq!(first["code_challenge_method"], "S256");
    assert_eq!(first["scope"], DEFAULT_SCOPES.join(" "));
    let again = params(&start(&config, Some("oaiapp_issued")));
    assert_eq!(again["client_id"], "oaiapp_issued");
    assert_eq!(again["ext_agent_host_id"], first["ext_agent_host_id"]);
    assert!(!again.contains_key("agent_name_hint"));

    let http = ScriptedHttp::default();
    let payload = URL_SAFE_NO_PAD.encode(
        json!({ "email": "user@example.test", "name": "Example", "nonce": first["nonce"] })
            .to_string(),
    );
    http.queue(
        200,
        &[],
        &json!({"access_token":"first-access", "refresh_token":"first-refresh", "scope":PLAN_SCOPE,
        "expires_in":120, "id_token":format!("header.{payload}.signature")})
        .to_string(),
    );
    let callback = parse_callback_query(&format!(
        "?state={}&code=secret%2Bcode+space&issued_client_id=oaiapp_issued",
        pending.state
    ))
    .unwrap();
    assert!(!format!("{callback:?} {pending:?}").contains("secret"));
    let mut credential = ready(exchange_code(&http, &config, pending, callback, 100)).unwrap();
    assert_eq!(
        credential.issued_client_id.as_deref(),
        Some("oaiapp_issued")
    );
    assert_eq!(credential.expires_at, Some(220));
    assert_eq!(
        credential.account_email.as_deref(),
        Some("user@example.test")
    );
    assert_eq!(credential.account_name.as_deref(), Some("Example"));
    assert_eq!(credential.scopes, [PLAN_SCOPE]);
    {
        let requests = http.requests.borrow();
        assert_eq!(requests[0].url, config.token_endpoint);
        assert!(!format!("{:?}", requests[0]).contains("secret"));
        let fields: std::collections::HashMap<_, _> =
            form_urlencoded::parse(&requests[0].body).collect();
        assert_eq!(fields["code"], "secret+code space");
        assert_eq!(fields["client_id"], "oaiapp_issued");
        assert_eq!(fields["redirect_uri"], first["redirect_uri"]);
        assert_eq!(fields["resource"], API_RESOURCE);
        assert_eq!(
            pkce_challenge(&fields["code_verifier"]),
            first["code_challenge"]
        );
    }

    http.queue(
        200,
        &[],
        r#"{"access_token":"second-access","refresh_token":"second-refresh","expires_in":400}"#,
    );
    ready(refresh_token(&http, &config, &mut credential, 200)).unwrap();
    assert_eq!(credential.access_token, "second-access");
    assert_eq!(credential.refresh_token.as_deref(), Some("second-refresh"));
    assert_eq!(credential.expires_at, Some(600));
    assert_eq!(credential.scopes, [PLAN_SCOPE]);
    http.queue(
        400,
        &[],
        r#"{"error":"invalid_grant","error_description":"second-refresh"}"#,
    );
    assert_eq!(
        ready(refresh_token(&http, &config, &mut credential, 200)),
        Err(AiError::InvalidGrant)
    );
    let requests = http.requests.borrow();
    let fields: std::collections::HashMap<_, _> =
        form_urlencoded::parse(&requests[2].body).collect();
    assert_eq!(fields["refresh_token"], "second-refresh");
    assert_eq!(fields["client_id"], "oaiapp_issued");
}

#[test]
fn oauth_rejects_wrong_state_before_network_and_wrong_nonce_after_exchange() {
    let http = ScriptedHttp::default();
    let config = OAuthConfig::default();
    let callback = parse_callback_query("code=secret&state=old").unwrap();
    let error = ready(exchange_code(
        &http,
        &config,
        start(&config, None),
        callback,
        100,
    ))
    .unwrap_err();
    assert!(matches!(error, AiError::InvalidState(_)));
    assert!(http.requests.borrow().is_empty());
    assert!(parse_callback_query("code=first&code=second").is_err());
    let pending = start(&config, Some("oaiapp_issued"));
    let callback = parse_callback_query(&format!("code=secret&state={}", pending.state)).unwrap();
    let payload = URL_SAFE_NO_PAD.encode(br#"{"nonce":"unrelated"}"#);
    http.queue(
        200,
        &[],
        &json!({"access_token":"secret", "id_token":format!("header.{payload}.sig")}).to_string(),
    );
    let error = ready(exchange_code(&http, &config, pending, callback, 100)).unwrap_err();
    assert!(matches!(error, AiError::InvalidState(_)));
    assert!(!format!("{error:?} {error}").contains("secret"));
}

#[test]
fn sse_decodes_split_crlf_utf8_multiline_data_and_done() {
    let bytes = "\u{feff}:ignored\r\nevent: sample\r\ndata: café\r\ndata: second\r\n\r\ndata: more\n\ndata: [DONE]\n\ndata: ignored\n\n".as_bytes();
    for split in 0..bytes.len() {
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();
        for chunk in [&bytes[..split], &bytes[split..]] {
            let _ = decoder
                .push(chunk, |event| {
                    events.push(event);
                    ControlFlow::Continue(())
                })
                .unwrap();
        }
        assert!(
            matches!(&events[..], [SseEvent::Message { event: Some(name), data }, SseEvent::Message { event: None, data: second }, SseEvent::Done]
            if name == "sample" && data == "café\nsecond" && second == "more")
        );
    }
}

fn credential() -> AiCredential {
    AiCredential {
        access_token: "test-secret-access".into(),
        scopes: vec![PLAN_SCOPE.into()],
        ..AiCredential::default()
    }
}

#[test]
fn catalog_filters_hidden_items_and_uses_siwc_slugs_and_labels() {
    let http = ScriptedHttp::default();
    http.queue(200, &[], r#"{"models":[{"slug":"z","display_name":"Z","visibility":"list"},{"slug":"hidden","visibility":"hidden"},{"id":"a"}]}"#);
    let provider = OpenAiSiwcClient::with_base_url(&http, "https://api.example.test/v1/");
    let models = ready(provider.list_models(&credential())).unwrap();
    assert_eq!(
        models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "z"]
    );
    assert_eq!(models[1].label, "Z");
    let requests = http.requests.borrow();
    assert_eq!(requests[0].url, "https://api.example.test/v1/models");
    assert_eq!(requests[0].headers[0].1, "Bearer test-secret-access");
    assert!(!format!("{:?}", requests[0]).contains("test-secret-access"));
}

#[test]
fn provider_sends_private_strict_requests_and_completes_from_deltas() {
    let http = ScriptedHttp::default();
    let body = concat!(
        "event: response.output_text.delta\r\ndata: {\"delta\":\"{\\\"cards\\\":\"}\r\n\r\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"[]}\"}\n\n",
        "event: response.completed\r\ndata: {}\r\n\r\n",
        "unread trailing bytes",
    );
    http.queue(200, &[], body);
    let provider = OpenAiSiwcClient::new(&http);
    let request = flashcards_request("model", "synthetic notes", Language::Es);
    let response: Value = ready(provider.complete_structured(&credential(), &request)).unwrap();
    assert_eq!(response, json!({"cards":[]}));
    assert!(*http.delivered_bytes.borrow() < body.len());
    let requests = http.requests.borrow();
    assert_eq!(requests[0].url, "https://api.openai.com/v1/responses");
    assert!(
        requests[0]
            .headers
            .iter()
            .any(|(key, value)| key == "Accept" && value == "text/event-stream")
    );
    let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["store"], false);
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["text"]["format"]["strict"], true);
    assert_eq!(sent["input"][0]["role"], "user");
}

#[test]
fn provider_requires_consent_and_reports_failures_even_after_deltas() {
    let http = ScriptedHttp::default();
    let provider = OpenAiSiwcClient::new(&http);
    let request = chat_request("model", "", &[], "question", Language::En);
    let mut delta_count = 0;
    let mut on_event = |event| {
        assert!(matches!(event, StreamEvent::Delta(_)));
        delta_count += 1;
        ControlFlow::Continue(())
    };
    let mut auth = credential();
    auth.scopes.clear();
    assert_eq!(
        ready(provider.stream_chat(&auth, &request, &mut on_event)),
        Err(AiError::Unauthorized)
    );
    assert!(http.requests.borrow().is_empty());
    http.queue(429, &[("Retry-After", "18")], "{}");
    assert_eq!(
        ready(provider.stream_chat(&credential(), &request, &mut on_event)),
        Err(AiError::RateLimited {
            retry_after_secs: Some(18)
        })
    );
    http.queue(200, &[], concat!("event: response.output_text.delta\ndata: {\"delta\":\"partial\"}\n\n",
        "event: response.failed\ndata: {\"response\":{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\"}}}\n\n"));
    assert_eq!(
        ready(provider.stream_chat(&credential(), &request, &mut on_event)),
        Err(AiError::QuotaExceeded)
    );
    http.queue(200, &[], "data: [DONE]\n\n");
    assert!(matches!(
        ready(provider.stream_chat(&credential(), &request, &mut on_event)),
        Err(AiError::Parse(_))
    ));
    assert_eq!(delta_count, 1);
}

#[test]
fn context_preserves_selection_and_applies_a_character_budget() {
    let input = NoteContextInput {
        path: "n.md".into(),
        title: "n".into(),
        content: "not sent".into(),
        selection: Some("café 𐐷".into()),
        backlink_snippets: vec![("other.md".into(), "αλφα".into())],
    };
    let (summary, context) =
        build_note_context(input.clone(), "Note: n (n.md)\n\ncafé ".chars().count());
    assert_eq!(context, "Note: n (n.md)\n\ncafé ");
    assert!(summary.used_selection && summary.truncated);
    assert_eq!(summary.char_count, context.chars().count());
    assert_eq!(summary.extra_notes, 0);
    let (summary, context) = build_note_context(input, DEFAULT_CONTEXT_BUDGET);
    assert_eq!(summary.extra_notes, 1);
    assert!(!summary.truncated);
    assert!(context.contains("𐐷") && context.contains("αλφα") && !context.contains("not sent"));
}

#[test]
fn suggested_markdown_matches_the_study_parser_without_inserting_model_supplied_ids() {
    let cards = parse_flashcards_response(r#"{"cards":[
        {"kind":"single_line","question":"What?","answer":"This","markdown":"ignored"},
        {"kind":"multiline","question":"First line\nSecond line?","answer":"Answer\nAnother line","markdown":"ignored"},
        {"kind":"cloze","question":"A cloze","answer":"blank","markdown":"This is a ==blank==."}
    ]}"#).unwrap();
    assert_eq!(cards[0].markdown, "What? :: This");
    assert_eq!(
        cards[1].markdown,
        "First line\nSecond line?\n?\nAnswer\nAnother line"
    );
    assert_eq!(cards[2].markdown, "This is a ==blank==.");
    assert!(parse_flashcards_response(r#"{"cards":[{"kind":"cloze","question":"Q","answer":"blank","markdown":"This is a ==blank==. ^c-1234"}]}"#).is_err());
    assert!(parse_flashcards_response(r#"{"cards":[{"kind":"single_line","question":"Q :: Q2","answer":"A","markdown":"ignored"}]}"#).is_err());
}
