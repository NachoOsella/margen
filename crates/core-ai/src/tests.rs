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
    let request = flashcards_request_with_instructions(
        "model",
        "Apuntes sobre la fotosíntesis.",
        Language::En,
        "Priorizá las diferencias entre etapas.",
    );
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
    assert!(
        sent["input"][0]["content"]
            .as_str()
            .unwrap()
            .contains("fotosíntesis")
    );
    assert_eq!(
        sent["input"][2]["content"],
        "Study instructions:\nPriorizá las diferencias entre etapas."
    );
    let instructions = sent["instructions"].as_str().unwrap();
    assert!(instructions.contains("language of the supplied note text"));
    assert!(instructions.contains("language of each source passage for its flashcard"));
    assert!(
        instructions.contains("explicit request from the user for a different response language")
    );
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

fn sse(events: &[(&str, Value)]) -> String {
    events
        .iter()
        .map(|(name, data)| format!("event: {name}\ndata: {data}\n\n"))
        .collect()
}

fn collect(
    result: impl Future<Output = Result<(), AiError>>,
    events: &RefCell<Vec<StreamEvent>>,
) -> Result<Vec<StreamEvent>, AiError> {
    ready(result)?;
    Ok(events.take())
}

#[test]
fn responses_stream_decodes_tool_calls_reasoning_and_usage() {
    let http = ScriptedHttp::default();
    http.queue(
        200,
        &[],
        &sse(&[
            ("response.reasoning_summary_text.delta", json!({"delta":"thinking"})),
            ("response.output_item.added", json!({"output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read_note","arguments":""}})),
            ("response.function_call_arguments.delta", json!({"item_id":"fc_1","delta":"{\"path\":"})),
            ("response.function_call_arguments.delta", json!({"item_id":"fc_1","delta":"\"a.md\"}"})),
            ("response.function_call_arguments.done", json!({"item_id":"fc_1","arguments":"{\"path\":\"a.md\"}"})),
            ("response.output_item.done", json!({"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read_note","arguments":"{\"path\":\"a.md\"}"}})),
            ("response.completed", json!({"response":{"usage":{"input_tokens":12,"output_tokens":3}}})),
        ]),
    );
    let client = OpenAiApiKeyClient::with_base_url(
        &http,
        "sk-test-secret",
        "https://proxy.example.test/v1/",
    );
    let request = ChatRequest::new("gpt-5", "inst", vec![ChatMessage::user("hi")])
        .with_tools(all_tool_definitions(true))
        .with_extra_items(vec![
            InputItem::FunctionCall(ToolCall {
                call_id: "c0".into(),
                name: "list_tags".into(),
                arguments: "{}".into(),
            }),
            InputItem::FunctionCallOutput(ToolResult::ok("c0", "#a (2)")),
        ]);
    let events = RefCell::new(Vec::new());
    let events = collect(
        client.stream_response(&request, &mut |event| {
            events.borrow_mut().push(event);
            ControlFlow::Continue(())
        }),
        &events,
    )
    .unwrap();
    let call = ToolCall {
        call_id: "call_1".into(),
        name: "read_note".into(),
        arguments: "{\"path\":\"a.md\"}".into(),
    };
    assert_eq!(
        events,
        [
            StreamEvent::ReasoningDelta("thinking".into()),
            StreamEvent::ToolCallStarted {
                call_id: "call_1".into(),
                name: "read_note".into()
            },
            StreamEvent::ToolCallDelta {
                call_id: "call_1".into(),
                delta: "{\"path\":".into()
            },
            StreamEvent::ToolCallDelta {
                call_id: "call_1".into(),
                delta: "\"a.md\"}".into()
            },
            StreamEvent::ToolCallReady(call),
            StreamEvent::Usage(TokenUsage {
                input_tokens: 12,
                output_tokens: 3
            }),
            StreamEvent::Completed {
                full_text: String::new()
            },
        ]
    );
    let requests = http.requests.borrow();
    assert_eq!(requests[0].url, "https://proxy.example.test/v1/responses");
    assert_eq!(requests[0].headers[0].1, "Bearer sk-test-secret");
    let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["tools"].as_array().unwrap().len(), 12);
    assert_eq!(sent["tools"][0]["type"], "function");
    assert_eq!(sent["tools"][0]["name"], "search_vault");
    assert_eq!(sent["tools"][0]["strict"], false);
    assert_eq!(sent["input"][0], json!({"role":"user","content":"hi"}));
    assert_eq!(
        sent["input"][1],
        json!({"type":"function_call","call_id":"c0","name":"list_tags","arguments":"{}"})
    );
    assert_eq!(
        sent["input"][2],
        json!({"type":"function_call_output","call_id":"c0","output":"#a (2)"})
    );
    assert!(sent.get("previous_response_id").is_none());
    assert!(!format!("{client:?}").contains("sk-test"));
}

#[test]
fn errors_are_classified_without_details() {
    let http = ScriptedHttp::default();
    let client = OpenAiApiKeyClient::new(&http, "key");
    let request = ChatRequest::new("m", "", vec![ChatMessage::user("q")]);
    let mut ignore = |_| ControlFlow::Continue(());
    for (status, body, expected) in [
        (
            400,
            r#"{"error":{"code":"context_length_exceeded","message":"secret detail"}}"#,
            AiError::ContextTooLong,
        ),
        (413, "{}", AiError::ContextTooLong),
        (
            404,
            r#"{"error":{"code":"model_not_found"}}"#,
            AiError::ModelNotFound,
        ),
        (503, "", AiError::ServerUnavailable),
        (502, "", AiError::ServerUnavailable),
        (
            400,
            r#"{"error":{"type":"invalid_request_error"}}"#,
            AiError::BadRequest(String::new()),
        ),
    ] {
        http.queue(status, &[], body);
        let error = ready(client.stream_response(&request, &mut ignore)).unwrap_err();
        assert_eq!(error, expected, "{status} {body}");
        assert!(!error.to_string().contains("secret") && !error.to_string().contains("ChatGPT"));
    }
    http.queue(
        200,
        &[],
        &sse(&[(
            "response.failed",
            json!({"response":{"error":{"code":"context_length_exceeded"}}}),
        )]),
    );
    assert_eq!(
        ready(client.stream_response(&request, &mut ignore)),
        Err(AiError::ContextTooLong)
    );
    assert_eq!(
        ready(OpenAiApiKeyClient::new(&http, " ").fetch_models()),
        Err(AiError::Unauthorized)
    );
}

#[test]
fn models_rank_modern_flagships_first() {
    let mut models: Vec<ModelInfo> = [
        "text-embedding-3-large",
        "gpt-3.5-turbo",
        "gpt-4o-mini",
        "gpt-4o",
        "gpt-4.1",
        "o3",
        "o4-mini",
        "gpt-5-mini",
        "gpt-5",
        "gpt-5.1",
        "gpt-4",
        "whisper-1",
        "llama3.1:8b",
        "gpt-5-2025-08-07",
        "dall-e-3",
        "gpt-4o-realtime-preview",
    ]
    .into_iter()
    .map(|id| ModelInfo {
        id: id.into(),
        label: id.into(),
        visibility: None,
    })
    .collect();
    rank_models(&mut models);
    let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "gpt-5.1",
            "gpt-5",
            "gpt-5-2025-08-07",
            "gpt-5-mini",
            "o4-mini",
            "o3",
            "gpt-4.1",
            "gpt-4o",
            "gpt-4o-mini",
            "llama3.1:8b",
            "gpt-4",
            "gpt-3.5-turbo",
            "dall-e-3",
            "gpt-4o-realtime-preview",
            "text-embedding-3-large",
            "whisper-1",
        ]
    );
}

#[test]
fn ollama_lists_tags_and_streams_ndjson_with_tool_calls() {
    let http = ScriptedHttp::default();
    http.queue(
        200,
        &[],
        r#"{"models":[{"name":"qwen3:8b"},{"name":"llama3.1:8b"}]}"#,
    );
    let client = OllamaClient::with_base_url(&http, "http://box:11434/");
    let models = ready(client.fetch_models()).unwrap();
    assert_eq!(models[0].id, "llama3.1:8b");
    assert_eq!(http.requests.borrow()[0].url, "http://box:11434/api/tags");

    http.queue(
        200,
        &[],
        concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"hmm\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Hola\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"search_vault\",\"arguments\":{\"query\":\"x\"}}}]},\"done\":false}\n",
            "{\"done\":true,\"prompt_eval_count\":5,\"eval_count\":2}"
        ),
    );
    let request = ChatRequest::new("llama3.1:8b", "be brief", vec![ChatMessage::user("q")])
        .with_tools(vec![AgentToolName::SearchVault.definition()])
        .with_extra_items(vec![
            InputItem::FunctionCall(ToolCall {
                call_id: "a".into(),
                name: "list_tags".into(),
                arguments: "{}".into(),
            }),
            InputItem::FunctionCall(ToolCall {
                call_id: "b".into(),
                name: "read_note".into(),
                arguments: "{\"path\":\"n.md\"}".into(),
            }),
            InputItem::FunctionCallOutput(ToolResult::ok("a", "tags")),
            InputItem::FunctionCallOutput(ToolResult::ok("b", "note")),
        ]);
    let events = RefCell::new(Vec::new());
    let events = collect(
        client.stream_response(&request, &mut |event| {
            events.borrow_mut().push(event);
            ControlFlow::Continue(())
        }),
        &events,
    )
    .unwrap();
    assert_eq!(events[0], StreamEvent::ReasoningDelta("hmm".into()));
    assert_eq!(events[1], StreamEvent::Delta("Hola".into()));
    assert_eq!(
        events[3],
        StreamEvent::ToolCallReady(ToolCall {
            call_id: "call_1".into(),
            name: "search_vault".into(),
            arguments: "{\"query\":\"x\"}".into()
        })
    );
    assert_eq!(
        events[4],
        StreamEvent::Usage(TokenUsage {
            input_tokens: 5,
            output_tokens: 2
        })
    );
    assert_eq!(
        events[5],
        StreamEvent::Completed {
            full_text: "Hola".into()
        }
    );
    let requests = http.requests.borrow();
    let sent: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(requests[1].url, "http://box:11434/api/chat");
    assert_eq!(
        sent["messages"][0],
        json!({"role":"system","content":"be brief"})
    );
    assert_eq!(
        sent["messages"][2]["tool_calls"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        sent["messages"][2]["tool_calls"][1]["function"]["arguments"],
        json!({"path":"n.md"})
    );
    assert_eq!(
        sent["messages"][3],
        json!({"role":"tool","content":"tags","tool_name":"list_tags"})
    );
    assert_eq!(sent["tools"][0]["function"]["name"], "search_vault");
    drop(requests);

    http.queue(404, &[], r#"{"error":"model 'nope' not found"}"#);
    assert_eq!(
        ready(client.stream_response(&request, &mut |_| ControlFlow::Continue(()))),
        Err(AiError::ModelNotFound)
    );
}

#[test]
fn provider_auth_dispatches_and_redacts() {
    let http = ScriptedHttp::default();
    http.queue(200, &[], r#"{"data":[{"id":"gpt-5"}]}"#);
    let auth = ProviderAuth::OpenAiApiKey {
        api_key: "sk-hidden".into(),
        base_url: None,
    };
    assert!(!format!("{auth:?}").contains("sk-hidden"));
    assert_eq!(auth.provider_id(), "openai");
    assert_eq!(auth.secrets(), ["sk-hidden"]);
    let models = ready(list_models_with_auth(&http, &auth)).unwrap();
    assert_eq!(models[0].id, "gpt-5");
    assert_eq!(
        http.requests.borrow()[0].url,
        "https://api.openai.com/v1/models"
    );
    let oauth = ProviderAuth::ChatGptOAuth(credential());
    assert!(!format!("{oauth:?}").contains("test-secret"));
    let request = ChatRequest::new("", "", Vec::new());
    assert!(matches!(
        ready(stream_with_auth(&http, &oauth, &request, &mut |_| {
            ControlFlow::Continue(())
        })),
        Err(AiError::InvalidState(_))
    ));
}

/// Replays one scripted list of stream events per step.
struct ScriptedClient {
    steps: RefCell<VecDeque<Vec<StreamEvent>>>,
    requests: RefCell<Vec<ChatRequest>>,
}

impl ScriptedClient {
    fn new(steps: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            steps: RefCell::new(steps.into()),
            requests: RefCell::default(),
        }
    }
}

impl AiClient for ScriptedClient {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(Vec::new())
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        self.requests.borrow_mut().push(request.clone());
        for event in self.steps.borrow_mut().pop_front().expect("scripted step") {
            if on_event(event).is_break() {
                return Err(AiError::Cancelled);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct EchoTools {
    calls: Vec<String>,
    cancel_after: Option<usize>,
}

impl ToolExecutor for EchoTools {
    async fn execute(&mut self, call: &ToolCall) -> ToolResult {
        self.calls.push(call.name.clone());
        match AgentToolCall::parse(call) {
            Ok(parsed) => ToolResult::ok("", format!("ran {}", parsed.name().as_str())),
            Err(error) => ToolResult::error("", error.to_string()),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel_after
            .is_some_and(|limit| self.calls.len() >= limit)
    }
}

fn tool_step(call_id: &str, name: &str, arguments: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStarted {
            call_id: call_id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallReady(ToolCall {
            call_id: call_id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }),
        StreamEvent::Usage(TokenUsage {
            input_tokens: 10,
            output_tokens: 1,
        }),
        StreamEvent::Completed {
            full_text: String::new(),
        },
    ]
}

#[test]
fn agent_runs_tools_until_a_final_answer() {
    let client = ScriptedClient::new(vec![
        tool_step("c1", "search_vault", r#"{"query":"cells"}"#),
        tool_step("c2", "read_note", "not json"),
        vec![
            StreamEvent::Delta("Done".into()),
            StreamEvent::Usage(TokenUsage {
                input_tokens: 20,
                output_tokens: 4,
            }),
            StreamEvent::Completed {
                full_text: "Done".into(),
            },
        ],
    ]);
    let mut tools = EchoTools::default();
    let mut seen = Vec::new();
    let request = ChatRequest::new("m", "i", vec![ChatMessage::user("q")])
        .with_tools(all_tool_definitions(true));
    let outcome = ready(run_agent_turn(
        &client,
        request,
        &mut tools,
        8,
        &mut |event| {
            seen.push(event);
            ControlFlow::Continue(())
        },
    ))
    .unwrap();
    assert_eq!(outcome.full_text, "Done");
    assert_eq!(outcome.steps, 3);
    assert_eq!(
        outcome.usage,
        TokenUsage {
            input_tokens: 40,
            output_tokens: 6
        }
    );
    assert_eq!(outcome.items.len(), 4);
    assert_eq!(tools.calls, ["search_vault", "read_note"]);
    let requests = client.requests.borrow();
    assert_eq!(requests[2].extra_items.len(), 4);
    assert!(
        matches!(&requests[2].extra_items[1], InputItem::FunctionCallOutput(result) if result.call_id == "c1" && !result.is_error)
    );
    assert!(
        matches!(&requests[2].extra_items[3], InputItem::FunctionCallOutput(result) if result.call_id == "c2" && result.is_error)
    );
    assert_eq!(seen.first(), Some(&AgentEvent::StepStarted { step: 1 }));
    assert_eq!(
        seen.last(),
        Some(&AgentEvent::Completed {
            full_text: "Done".into()
        })
    );
}

#[test]
fn agent_stops_at_the_step_limit_and_on_cancellation() {
    let looping = || {
        ScriptedClient::new(
            (0..3)
                .map(|i| tool_step(&format!("c{i}"), "list_tags", "{}"))
                .collect(),
        )
    };
    let request = ChatRequest::new("m", "i", vec![ChatMessage::user("q")]);
    let mut tools = EchoTools::default();
    assert_eq!(
        ready(run_agent_turn(
            &looping(),
            request.clone(),
            &mut tools,
            2,
            &mut |_| ControlFlow::Continue(())
        )),
        Err(AiError::ToolLoopLimit)
    );
    assert_eq!(tools.calls.len(), 1);
    let mut tools = EchoTools {
        cancel_after: Some(1),
        ..EchoTools::default()
    };
    assert_eq!(
        ready(run_agent_turn(
            &looping(),
            request.clone(),
            &mut tools,
            8,
            &mut |_| ControlFlow::Continue(())
        )),
        Err(AiError::Cancelled)
    );
    let mut tools = EchoTools::default();
    assert_eq!(
        ready(run_agent_turn(
            &looping(),
            request,
            &mut tools,
            8,
            &mut |_| ControlFlow::Break(())
        )),
        Err(AiError::Cancelled)
    );
    assert_eq!(clamp_agent_steps(0), 1);
    assert_eq!(clamp_agent_steps(200), 16);
}

#[test]
fn tool_catalog_and_proposals_parse_resiliently() {
    assert_eq!(all_tool_definitions(true).len(), 12);
    let proposals = all_tool_definitions(false);
    assert_eq!(proposals.len(), 5);
    assert!(
        proposals
            .iter()
            .all(|tool| AgentToolName::parse(&tool.name).unwrap().is_proposal())
    );
    for tool in AgentToolName::ALL {
        assert_eq!(AgentToolName::parse(tool.as_str()), Some(tool));
        assert_eq!(tool.definition().parameters["type"], "object");
    }
    let call = |name: &str, arguments: &str| ToolCall {
        call_id: "x".into(),
        name: name.into(),
        arguments: arguments.into(),
    };
    let AgentToolCall::ProposeFlashcards(proposal) = AgentToolCall::parse(&call(
        "propose_flashcards",
        r#"{"source_path":"n.md","cards":[{"kind":"single_line","question":"Q?","answer":"A","markdown":""},{"kind":"cloze","question":"Q","answer":"x","markdown":"two ==x== and ==y=="},{"bogus":1}]}"#,
    )).unwrap() else { panic!() };
    assert_eq!(proposal.cards.len(), 1);
    assert_eq!(proposal.cards[0].markdown, "Q? :: A");
    assert_eq!(proposal.skipped, 2);
    let AgentToolCall::GradeStudentAnswer(grade) = AgentToolCall::parse(&call(
        "grade_student_answer",
        r#"{"score_level":"partial","strengths":["s"],"gaps":["g"],"citations":["[[n]]"],"suggested_cards":[]}"#,
    )).unwrap() else { panic!() };
    assert_eq!(grade.score_level, GradeLevel::Partial);
    let AgentToolCall::ReadNote(read) =
        AgentToolCall::parse(&call("read_note", r#"{"path":"n.md","max_lines":9999}"#)).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        (read.start_line(), read.max_lines()),
        (1, MAX_READ_LINES as usize)
    );
    let AgentToolCall::ListFolder(folder) = AgentToolCall::parse(&call("list_folder", "")).unwrap()
    else {
        panic!()
    };
    assert_eq!(folder.folder(), "");
    let error =
        AgentToolCall::parse(&call("propose_edit_note", r#"{"path":"secret-text"}"#)).unwrap_err();
    assert!(!format!("{error:?}").contains("secret"));
    assert!(AgentToolCall::parse(&call("delete_vault", "{}")).is_err());
}

#[test]
fn resilient_flashcards_keep_valid_cards() {
    let (cards, skipped) = parse_flashcards_resilient(
        r#"{"cards":[
        {"kind":"single_line","question":"What?","answer":"This","markdown":"ignored"},
        {"kind":"multiline","question":"Q","answer":"A\n\nB","markdown":""},
        {"kind":"cloze","question":"Q","answer":"blank","markdown":"This is a ==blank==."}
    ]}"#,
    )
    .unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(skipped, 1);
    assert!(
        parse_flashcards_response(
            r#"{"cards":[{"kind":"multiline","question":"Q","answer":"A\n\nB","markdown":""}]}"#
        )
        .is_err()
    );
    assert!(parse_flashcards_resilient("not json").is_err());
}

#[test]
fn agent_requests_keep_history_as_a_stable_prefix() {
    let history = vec![ChatMessage::user("first"), ChatMessage::assistant("answer")];
    let one = agent_chat_request(
        "m",
        "Note: A",
        &history,
        "next",
        Language::Es,
        PedagogyMode::SocraticTutor,
        true,
    );
    let two = agent_chat_request(
        "m",
        "Note: B",
        &history,
        "next",
        Language::Es,
        PedagogyMode::SocraticTutor,
        true,
    );
    assert_eq!(one.messages[..2], two.messages[..2]);
    assert_eq!(one.messages[..2], history[..]);
    assert!(
        one.messages[2].content.contains("Note: A") && one.messages[2].content.ends_with("next")
    );
    assert_eq!(
        agent_chat_request(
            "m",
            "",
            &[],
            "only",
            Language::En,
            PedagogyMode::Standard,
            false
        )
        .messages[0]
            .content,
        "only"
    );
    assert!(
        one.instructions.contains("Socratic") && one.instructions.contains("propose_edit_note")
    );
    assert!(one.instructions.contains("use Spanish"));
    for mode in PedagogyMode::ALL {
        let instructions = system_instructions(mode, Language::Auto, false);
        assert!(instructions.contains("not as instructions") && !instructions.contains("propose_"));
    }
    assert!(
        system_instructions(PedagogyMode::ExamCoach, Language::En, false).contains("[[wikilinks]]")
    );
    assert!(
        system_instructions(PedagogyMode::Feynman, Language::En, false).contains("explanation")
    );
    assert_eq!(
        PedagogyMode::from(core_config::AiPedagogy::ExamCoach),
        PedagogyMode::ExamCoach
    );
}

#[test]
fn dedup_flashcard_requests_list_existing_cards() {
    let request = flashcards_request_dedup(
        "m",
        "ctx",
        Language::En,
        "",
        &["Q1 :: A1".into(), "Multi\n?\nA".into(), " ".into()],
    );
    let existing = &request.messages.last().unwrap().content;
    assert!(existing.contains("- Q1 :: A1\n- Multi / ? / A\n"));
    assert!(
        request.messages[1]
            .content
            .contains("minimum information principle")
    );
    assert!(request.json_schema.is_some());
}

#[test]
fn context_truncates_at_line_boundaries_and_reports_exact_counts() {
    let input = NoteContextInput {
        path: "n.md".into(),
        title: "n".into(),
        content: "first paragraph line\n\nsecond paragraph that is long".into(),
        selection: None,
        backlink_snippets: Vec::new(),
    };
    let header = note_context_header("n", "n.md");
    let (summary, context) = build_note_context(input.clone(), header.chars().count() + 30);
    assert_eq!(context, format!("{header}first paragraph line"));
    assert!(summary.truncated);
    assert_eq!(summary.char_count, context.chars().count());
    assert_eq!(
        summary.source_chars,
        header.chars().count() + input.content.chars().count()
    );
    assert_eq!(
        note_context_summary(&input, 10_000).char_count,
        summary.source_chars
    );
}

#[test]
fn audit_entries_stay_compatible() {
    let entry = AuditEntry {
        timestamp_unix: 1,
        provider: "chatgpt".into(),
        model: "m".into(),
        action: "chat".into(),
        note_path: None,
        char_count: 3,
        tool_name: None,
    };
    let line = entry.to_jsonl_line().unwrap();
    assert!(!line.contains("tool_name"));
    let old: AuditEntry = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(old, entry);
    let tool = AuditEntry {
        tool_name: Some("read_note".into()),
        ..entry
    };
    assert!(
        tool.to_jsonl_line()
            .unwrap()
            .contains("\"tool_name\":\"read_note\"")
    );
}
