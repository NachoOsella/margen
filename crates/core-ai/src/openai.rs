//! OpenAI Responses API clients: ChatGPT sign-in (SIWC) and API keys.

use std::cmp::Reverse;
use std::fmt;
use std::ops::ControlFlow;

use core_config::AiCredential;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::{Headers, HttpClient, HttpRequest, Method, success};
use crate::oauth::{API_RESOURCE, PLAN_SCOPE};
use crate::sse::{SseDecoder, SseEvent};
use crate::{
    AiClient, AiError, AiProvider, ChatRequest, InputItem, ModelInfo, StreamEvent, TokenUsage,
    ToolCall,
};

/// Default base URL of the OpenAI API.
pub const OPENAI_API_BASE: &str = API_RESOURCE;

pub(crate) const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

pub struct OpenAiSiwcClient<H> {
    http: H,
    base_url: String,
}

impl<H: HttpClient> OpenAiSiwcClient<H> {
    pub fn new(http: H) -> Self {
        Self::with_base_url(http, API_RESOURCE)
    }

    pub fn with_base_url(http: H, base_url: impl Into<String>) -> Self {
        Self {
            http,
            base_url: base_url.into(),
        }
    }

    /// Binds a credential so the client can be used as an [`AiClient`].
    pub fn session<'a>(&'a self, credential: &'a AiCredential) -> SiwcSession<'a, H> {
        SiwcSession {
            client: self,
            credential,
        }
    }

    fn request(
        &self,
        credential: &AiCredential,
        method: Method,
        path: &str,
    ) -> Result<HttpRequest, AiError> {
        if !credential.is_connected() {
            return Err(AiError::Unauthorized);
        }
        Ok(bearer_request(
            &self.base_url,
            method,
            path,
            &credential.access_token,
        ))
    }
}

/// An [`OpenAiSiwcClient`] bound to one credential.
pub struct SiwcSession<'a, H> {
    client: &'a OpenAiSiwcClient<H>,
    credential: &'a AiCredential,
}

impl<H: HttpClient> AiClient for SiwcSession<'_, H> {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        self.client.list_models(self.credential).await
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        self.client
            .stream_chat(self.credential, request, on_event)
            .await
    }
}

impl<H: HttpClient> AiProvider for OpenAiSiwcClient<H> {
    async fn list_models(&self, credential: &AiCredential) -> Result<Vec<ModelInfo>, AiError> {
        let request = self.request(credential, Method::Get, "/models")?;
        fetch_catalog(&self.http, request).await
    }

    async fn stream_chat(
        &self,
        credential: &AiCredential,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
            return Err(AiError::Unauthorized);
        }
        let http_request = self.request(credential, Method::Post, "/responses")?;
        stream_responses(&self.http, http_request, request, on_event).await
    }
}

/// The Responses API with an API key and an optional OpenAI-compatible base URL.
pub struct OpenAiApiKeyClient<H> {
    http: H,
    api_key: String,
    base_url: String,
}

impl<H> fmt::Debug for OpenAiApiKeyClient<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiApiKeyClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl<H: HttpClient> OpenAiApiKeyClient<H> {
    pub fn new(http: H, api_key: impl Into<String>) -> Self {
        Self::with_base_url(http, api_key, OPENAI_API_BASE)
    }

    /// An empty `base_url` means [`OPENAI_API_BASE`].
    pub fn with_base_url(http: H, api_key: impl Into<String>, base_url: impl Into<String>) -> Self {
        let base_url = base_url.into();
        Self {
            http,
            api_key: api_key.into(),
            base_url: if base_url.trim().is_empty() {
                OPENAI_API_BASE.into()
            } else {
                base_url.trim().into()
            },
        }
    }

    fn request(&self, method: Method, path: &str) -> Result<HttpRequest, AiError> {
        if self.api_key.trim().is_empty() {
            return Err(AiError::Unauthorized);
        }
        Ok(bearer_request(
            &self.base_url,
            method,
            path,
            self.api_key.trim(),
        ))
    }
}

impl<H: HttpClient> AiClient for OpenAiApiKeyClient<H> {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        fetch_catalog(&self.http, self.request(Method::Get, "/models")?).await
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        let http_request = self.request(Method::Post, "/responses")?;
        stream_responses(&self.http, http_request, request, on_event).await
    }
}

fn bearer_request(base_url: &str, method: Method, path: &str, token: &str) -> HttpRequest {
    HttpRequest {
        method,
        url: format!("{}{}", base_url.trim_end_matches('/'), path),
        headers: vec![("Authorization".into(), format!("Bearer {token}"))],
        body: Vec::new(),
    }
}

#[derive(Deserialize)]
struct ModelResponse {
    #[serde(alias = "models")]
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    // The SIWC catalog uses slug/display_name, while the ordinary models endpoint uses id.
    id: Option<String>,
    slug: Option<String>,
    label: Option<String>,
    display_name: Option<String>,
    visibility: Option<String>,
}

async fn fetch_catalog<H: HttpClient>(
    http: &H,
    request: HttpRequest,
) -> Result<Vec<ModelInfo>, AiError> {
    let response = http.request(request).await?;
    if !success(response.status) {
        return Err(http_error(
            response.status,
            &response.headers,
            &response.body,
        ));
    }
    let response: ModelResponse = serde_json::from_slice(&response.body)
        .map_err(|_| AiError::Parse("invalid model catalog".into()))?;
    let mut models = Vec::new();
    for model in response.data {
        if model
            .visibility
            .as_deref()
            .is_some_and(|visibility| visibility != "list")
        {
            continue;
        }
        let id = model
            .slug
            .or(model.id)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| AiError::Parse("model missing identifier".into()))?;
        models.push(ModelInfo {
            label: model
                .display_name
                .or(model.label)
                .unwrap_or_else(|| id.clone()),
            id,
            visibility: model.visibility,
        });
    }
    rank_models(&mut models);
    Ok(models)
}

/// Sorts models so the best general chat model comes first: current flagship families
/// (gpt-5 and later, then o4/o3, gpt-4.1, gpt-4o), newer versions first, full models before
/// mini/nano/pro/codex variants and dated snapshots, then unknown families (for example local
/// Ollama models), then legacy models, then specialized ones (embeddings, audio, images,
/// moderation). Ties break alphabetically.
pub fn rank_models(models: &mut [ModelInfo]) {
    models.sort_by_cached_key(|model| {
        let (tier, version, penalty) = model_rank(&model.id);
        (tier, Reverse(version), penalty, model.id.clone())
    });
}

/// `(tier, version, variant penalty)`; lower tiers and penalties rank first.
fn model_rank(id: &str) -> (u8, (u32, u32), u8) {
    let id = id.to_ascii_lowercase();
    let id = id.rsplit('/').next().unwrap_or(&id);
    const SPECIALIZED: [&str; 14] = [
        "embedding",
        "tts",
        "whisper",
        "dall-e",
        "image",
        "audio",
        "realtime",
        "transcribe",
        "moderation",
        "search",
        "computer-use",
        "davinci",
        "babbage",
        "instruct",
    ];
    if SPECIALIZED.iter().any(|word| id.contains(word)) {
        return (6, (0, 0), 0);
    }
    let mut penalty = 0;
    for (word, cost) in [
        ("nano", 3),
        ("mini", 2),
        ("pro", 1),
        ("codex", 1),
        ("preview", 1),
        ("chat-latest", 1),
        ("oss", 1),
    ] {
        if id.contains(word) {
            penalty += cost;
        }
    }
    if has_date_snapshot(id) {
        penalty += 1;
    }
    let (tier, version) = if let Some(rest) = id.strip_prefix("gpt-") {
        let version = leading_version(rest);
        match version {
            (major, _) if major >= 5 => (0, version),
            (4, 1) => (2, version),
            (4, _) if rest.starts_with("4o") => (3, version),
            (major, _) if major > 0 => (5, version),
            _ => (4, version),
        }
    } else if let Some(rest) = id.strip_prefix('o')
        && rest.starts_with(|c: char| c.is_ascii_digit())
    {
        let version = leading_version(rest);
        if version.0 >= 3 {
            (1, version)
        } else {
            (5, version)
        }
    } else {
        (4, (0, 0))
    };
    (tier, version, penalty)
}

fn leading_version(text: &str) -> (u32, u32) {
    let mut parts = text.splitn(2, '.');
    let digits = |part: Option<&str>| {
        part.map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0)
    };
    let major = digits(parts.next());
    let minor = digits(parts.next());
    (major, minor)
}

fn has_date_snapshot(id: &str) -> bool {
    id.split('-')
        .any(|part| part.len() == 4 && part.starts_with("20") && part.parse::<u32>().is_ok())
        || id
            .split('-')
            .any(|part| part.len() == 8 && part.chars().all(|c| c.is_ascii_digit()))
}

/// The Responses API request body.
pub(crate) fn responses_payload(request: &ChatRequest) -> Value {
    let mut input: Vec<Value> = request
        .messages
        .iter()
        .map(|message| json!({ "role": message.role, "content": message.content }))
        .collect();
    for item in &request.extra_items {
        input.push(match item {
            InputItem::Message(message) => {
                json!({ "role": message.role, "content": message.content })
            }
            InputItem::FunctionCall(call) => json!({
                "type": "function_call", "call_id": call.call_id,
                "name": call.name, "arguments": call.arguments,
            }),
            InputItem::FunctionCallOutput(result) => json!({
                "type": "function_call_output", "call_id": result.call_id,
                "output": result.output,
            }),
        });
    }
    let mut payload = json!({
        "model": request.model, "instructions": request.instructions,
        "input": input, "stream": true, "store": false,
    });
    if let Some(spec) = &request.json_schema {
        payload["text"] = json!({ "format": {
            "type": "json_schema", "name": spec.name, "schema": spec.schema, "strict": true,
        } });
    }
    if !request.tools.is_empty() {
        payload["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function", "name": tool.name, "description": tool.description,
                    "parameters": tool.parameters, "strict": false,
                })
            })
            .collect();
    }
    if let Some(id) = request
        .previous_response_id
        .as_deref()
        .filter(|id| !id.is_empty())
    {
        payload["previous_response_id"] = json!(id);
    }
    payload
}

pub(crate) async fn stream_responses<H: HttpClient>(
    http: &H,
    mut http_request: HttpRequest,
    request: &ChatRequest,
    on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
) -> Result<(), AiError> {
    http_request.headers.extend([
        ("Content-Type".into(), "application/json".into()),
        ("Accept".into(), "text/event-stream".into()),
    ]);
    http_request.body = serde_json::to_vec(&responses_payload(request))
        .map_err(|_| AiError::BadRequest("invalid chat request".into()))?;

    let mut decoder = SseDecoder::new();
    let mut responses = ResponsesDecoder::default();
    let mut events = Vec::new();
    let mut outcome = None;
    let head = http
        .request_stream(http_request, &mut |chunk| {
            let result = decoder.push(chunk, |event| {
                let SseEvent::Message { event, data } = event else {
                    return ControlFlow::Break(());
                };
                match responses.decode(event.as_deref(), &data, &mut events) {
                    Ok(completed) => {
                        for event in events.drain(..) {
                            if on_event(event).is_break() {
                                outcome = Some(Err(AiError::Cancelled));
                                break;
                            }
                        }
                        if completed && outcome.is_none() {
                            outcome = Some(Ok(()));
                        }
                    }
                    Err(error) => outcome = Some(Err(error)),
                }
                if outcome.is_some() {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
            match result {
                Ok(flow) => flow,
                Err(error) => {
                    outcome = Some(Err(error));
                    ControlFlow::Break(())
                }
            }
        })
        .await?;
    if !success(head.status) {
        return Err(http_error(head.status, &head.headers, &head.error_body));
    }
    outcome.unwrap_or_else(|| {
        Err(AiError::Parse(
            "response stream ended before completion".into(),
        ))
    })
}

struct PendingCall {
    item_id: String,
    call: ToolCall,
    ready: bool,
}

/// Turns Responses API events into [`StreamEvent`]s.
#[derive(Default)]
struct ResponsesDecoder {
    full_text: String,
    bytes: usize,
    calls: Vec<PendingCall>,
}

impl ResponsesDecoder {
    /// Returns true once the response completed.
    fn decode(
        &mut self,
        event: Option<&str>,
        data: &str,
        out: &mut Vec<StreamEvent>,
    ) -> Result<bool, AiError> {
        let payload: Value = serde_json::from_str(data)
            .map_err(|_| AiError::Parse("invalid response event".into()))?;
        match event
            .filter(|name| *name != "message")
            .or_else(|| payload["type"].as_str())
        {
            Some("response.output_text.delta") => {
                let delta = payload["delta"]
                    .as_str()
                    .ok_or_else(|| AiError::Parse("missing response delta".into()))?;
                self.count(delta.len())?;
                self.full_text.push_str(delta);
                out.push(StreamEvent::Delta(delta.into()));
            }
            Some("response.reasoning_summary_text.delta" | "response.reasoning_text.delta") => {
                if let Some(delta) = payload["delta"].as_str() {
                    self.count(delta.len())?;
                    out.push(StreamEvent::ReasoningDelta(delta.into()));
                }
            }
            Some("response.output_item.added") => {
                if payload["item"]["type"] == "function_call" {
                    self.upsert(&payload["item"], out, false)?;
                }
            }
            Some("response.function_call_arguments.delta") => {
                let delta = payload["delta"].as_str().unwrap_or_default();
                self.count(delta.len())?;
                if let Some(pending) = self.find(&payload) {
                    pending.call.arguments.push_str(delta);
                    let call_id = pending.call.call_id.clone();
                    out.push(StreamEvent::ToolCallDelta {
                        call_id,
                        delta: delta.into(),
                    });
                }
            }
            Some("response.function_call_arguments.done") => {
                let arguments = payload["arguments"].as_str().map(str::to_owned);
                if let (Some(pending), Some(arguments)) = (self.find(&payload), arguments) {
                    pending.call.arguments = arguments;
                }
            }
            Some("response.output_item.done") => {
                if payload["item"]["type"] == "function_call" {
                    self.upsert(&payload["item"], out, true)?;
                }
            }
            Some("response.completed") => {
                if let Some(output) = payload
                    .pointer("/response/output")
                    .and_then(Value::as_array)
                {
                    for item in output.iter().filter(|item| item["type"] == "function_call") {
                        self.upsert(item, out, true)?;
                    }
                }
                for pending in self.calls.iter_mut().filter(|pending| !pending.ready) {
                    pending.ready = true;
                    out.push(StreamEvent::ToolCallReady(pending.call.clone()));
                }
                if let Some(usage) = payload
                    .pointer("/response/usage")
                    .or_else(|| payload.get("usage"))
                    .filter(|usage| usage.is_object())
                {
                    out.push(StreamEvent::Usage(TokenUsage {
                        input_tokens: usage["input_tokens"].as_u64().unwrap_or(0),
                        output_tokens: usage["output_tokens"].as_u64().unwrap_or(0),
                    }));
                }
                out.push(StreamEvent::Completed {
                    full_text: std::mem::take(&mut self.full_text),
                });
                return Ok(true);
            }
            Some("response.failed" | "error") => {
                let error = payload
                    .pointer("/response/error")
                    .or_else(|| payload.get("error"))
                    .unwrap_or(&payload);
                let code = error
                    .get("code")
                    .and_then(Value::as_str)
                    .or_else(|| error.get("type").and_then(Value::as_str));
                return Err(map_error(None, code, &[]));
            }
            Some("response.incomplete") => {
                return Err(AiError::Parse("incomplete response".into()));
            }
            _ => {}
        }
        Ok(false)
    }

    fn count(&mut self, bytes: usize) -> Result<(), AiError> {
        self.bytes += bytes;
        if self.bytes > MAX_OUTPUT_BYTES {
            return Err(AiError::Parse("response exceeds limit".into()));
        }
        Ok(())
    }

    fn find(&mut self, payload: &Value) -> Option<&mut PendingCall> {
        let item_id = payload["item_id"].as_str();
        let call_id = payload["call_id"].as_str();
        let index = payload["output_index"].as_u64();
        let position = self
            .calls
            .iter()
            .position(|pending| {
                item_id.is_some_and(|id| id == pending.item_id)
                    || call_id.is_some_and(|id| id == pending.call.call_id)
            })
            .or_else(|| {
                // Some servers omit item ids; fall back to the only pending call.
                (item_id.is_none() && call_id.is_none() && index.is_some())
                    .then(|| self.calls.iter().rposition(|pending| !pending.ready))
                    .flatten()
            })?;
        self.calls.get_mut(position)
    }

    /// Registers or updates a function-call item. `done` marks it ready.
    fn upsert(
        &mut self,
        item: &Value,
        out: &mut Vec<StreamEvent>,
        done: bool,
    ) -> Result<(), AiError> {
        let item_id = item["id"].as_str().unwrap_or_default();
        let call_id = item["call_id"].as_str().unwrap_or(item_id);
        let name = item["name"].as_str().unwrap_or_default();
        let arguments = item["arguments"].as_str();
        if call_id.is_empty() {
            return Err(AiError::Parse("function call missing identifier".into()));
        }
        let position = self.calls.iter().position(|pending| {
            (!item_id.is_empty() && pending.item_id == item_id) || pending.call.call_id == call_id
        });
        let pending = match position {
            Some(position) => &mut self.calls[position],
            None => {
                self.calls.push(PendingCall {
                    item_id: item_id.into(),
                    call: ToolCall {
                        call_id: call_id.into(),
                        name: name.into(),
                        arguments: String::new(),
                    },
                    ready: false,
                });
                out.push(StreamEvent::ToolCallStarted {
                    call_id: call_id.into(),
                    name: name.into(),
                });
                self.calls.last_mut().expect("just pushed")
            }
        };
        if !name.is_empty() {
            pending.call.name = name.into();
        }
        if let Some(arguments) = arguments.filter(|arguments| !arguments.is_empty() || done) {
            pending.call.arguments = arguments.into();
        }
        if done && !pending.ready {
            if pending.call.name.is_empty() {
                return Err(AiError::Parse("function call missing name".into()));
            }
            pending.ready = true;
            out.push(StreamEvent::ToolCallReady(pending.call.clone()));
        }
        Ok(())
    }
}

pub(crate) fn http_error(status: u16, headers: &Headers, body: &[u8]) -> AiError {
    let payload: Value = serde_json::from_slice(body).unwrap_or_default();
    let code = payload
        .pointer("/error/code")
        .or_else(|| payload.get("code"))
        .and_then(Value::as_str)
        .or_else(|| payload.pointer("/error/type").and_then(Value::as_str));
    map_error(Some(status), code, headers)
}

pub(crate) fn map_error(
    status: Option<u16>,
    code: Option<&str>,
    headers: &[(String, String)],
) -> AiError {
    match (status, code) {
        (Some(401), _) | (_, Some("invalid_api_key" | "invalid_token")) => AiError::Unauthorized,
        (
            _,
            Some(
                "insufficient_quota"
                | "usage_limit_reached"
                | "subscription_sharing_usage_limit_exceeded",
            ),
        ) => AiError::QuotaExceeded,
        (Some(429), _) | (_, Some("rate_limit_exceeded")) => AiError::RateLimited {
            retry_after_secs: headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
                .and_then(|(_, value)| value.trim().parse().ok()),
        },
        (Some(413), _) | (_, Some("context_length_exceeded" | "string_above_max_length")) => {
            AiError::ContextTooLong
        }
        (Some(404), _) | (_, Some("model_not_found")) => AiError::ModelNotFound,
        (Some(502..=504), _) | (_, Some("server_is_overloaded" | "service_unavailable")) => {
            AiError::ServerUnavailable
        }
        (Some(400 | 403 | 422), _) | (_, Some("invalid_request_error")) => {
            AiError::BadRequest(String::new())
        }
        _ => AiError::Network(String::new()),
    }
}
