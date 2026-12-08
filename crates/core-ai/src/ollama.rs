//! Ollama's native chat API (`/api/tags`, `/api/chat` with NDJSON streaming). Wasm-safe: all
//! I/O goes through [`HttpClient`].

use std::ops::ControlFlow;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::{HttpClient, HttpRequest, Method, success};
use crate::openai::{MAX_OUTPUT_BYTES, http_error};
use crate::{
    AiClient, AiError, ChatRequest, ChatRole, InputItem, ModelInfo, StreamEvent, TokenUsage,
    ToolCall, rank_models,
};

pub const OLLAMA_DEFAULT_BASE: &str = "http://localhost:11434";

const MAX_LINE_BYTES: usize = 1024 * 1024;

pub struct OllamaClient<H> {
    http: H,
    base_url: String,
}

impl<H: HttpClient> OllamaClient<H> {
    pub fn new(http: H) -> Self {
        Self::with_base_url(http, OLLAMA_DEFAULT_BASE)
    }

    /// An empty `base_url` means [`OLLAMA_DEFAULT_BASE`].
    pub fn with_base_url(http: H, base_url: impl Into<String>) -> Self {
        let base_url = base_url.into();
        let base_url = base_url.trim().trim_end_matches('/');
        Self {
            http,
            base_url: if base_url.is_empty() {
                OLLAMA_DEFAULT_BASE.into()
            } else {
                base_url.into()
            },
        }
    }

    fn request(&self, method: Method, path: &str) -> HttpRequest {
        HttpRequest {
            method,
            url: format!("{}{path}", self.base_url),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    models: Vec<Tag>,
}

#[derive(Deserialize)]
struct Tag {
    name: Option<String>,
    model: Option<String>,
}

impl<H: HttpClient> AiClient for OllamaClient<H> {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        let response = self
            .http
            .request(self.request(Method::Get, "/api/tags"))
            .await?;
        if !success(response.status) {
            return Err(http_error(
                response.status,
                &response.headers,
                &response.body,
            ));
        }
        let tags: Tags = serde_json::from_slice(&response.body)
            .map_err(|_| AiError::Parse("invalid model catalog".into()))?;
        let mut models: Vec<ModelInfo> = tags
            .models
            .into_iter()
            .filter_map(|tag| tag.name.or(tag.model).filter(|id| !id.is_empty()))
            .map(|id| ModelInfo {
                label: id.clone(),
                id,
                visibility: None,
            })
            .collect();
        rank_models(&mut models);
        Ok(models)
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        if request.model.trim().is_empty() {
            return Err(AiError::InvalidState("select an AI model first".into()));
        }
        let mut http_request = self.request(Method::Post, "/api/chat");
        http_request.headers.extend([
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/x-ndjson".into()),
        ]);
        http_request.body = serde_json::to_vec(&chat_payload(request))
            .map_err(|_| AiError::BadRequest("invalid chat request".into()))?;

        let mut line = Vec::new();
        let mut state = OllamaStream::default();
        let mut events = Vec::new();
        let mut outcome: Option<Result<(), AiError>> = None;
        let head = self
            .http
            .request_stream(http_request, &mut |chunk| {
                for &byte in chunk {
                    if byte != b'\n' {
                        if line.len() == MAX_LINE_BYTES {
                            outcome = Some(Err(AiError::Parse("NDJSON line exceeds limit".into())));
                            return ControlFlow::Break(());
                        }
                        line.push(byte);
                        continue;
                    }
                    let result = state.decode(&line, &mut events);
                    line.clear();
                    match result {
                        Ok(done) => {
                            for event in events.drain(..) {
                                if on_event(event).is_break() {
                                    outcome = Some(Err(AiError::Cancelled));
                                    return ControlFlow::Break(());
                                }
                            }
                            if done {
                                outcome = Some(Ok(()));
                                return ControlFlow::Break(());
                            }
                        }
                        Err(error) => {
                            outcome = Some(Err(error));
                            return ControlFlow::Break(());
                        }
                    }
                }
                ControlFlow::Continue(())
            })
            .await?;
        if !success(head.status) {
            return Err(ollama_error(head.status, &head.error_body, &head.headers));
        }
        if outcome.is_none() && !line.is_empty() {
            // A final line without a trailing newline.
            match state.decode(&line, &mut events) {
                Ok(done) => {
                    for event in events.drain(..) {
                        if on_event(event).is_break() {
                            return Err(AiError::Cancelled);
                        }
                    }
                    if done {
                        outcome = Some(Ok(()));
                    }
                }
                Err(error) => outcome = Some(Err(error)),
            }
        }
        outcome.unwrap_or_else(|| {
            Err(AiError::Parse(
                "response stream ended before completion".into(),
            ))
        })
    }
}

fn ollama_error(status: u16, body: &[u8], headers: &[(String, String)]) -> AiError {
    // Ollama reports `{"error": "model 'x' not found"}` with 404; never surface the text.
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|payload| payload["error"].as_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    if message.contains("not found") {
        return AiError::ModelNotFound;
    }
    if message.contains("context") && message.contains("length") {
        return AiError::ContextTooLong;
    }
    http_error(status, &headers.to_vec(), body)
}

/// The `/api/chat` request body.
pub(crate) fn chat_payload(request: &ChatRequest) -> Value {
    let role = |role: ChatRole| match role {
        ChatRole::System => "system",
        ChatRole::User => "user",
        ChatRole::Assistant => "assistant",
    };
    let mut messages = Vec::new();
    if !request.instructions.is_empty() {
        messages.push(json!({ "role": "system", "content": request.instructions }));
    }
    for message in &request.messages {
        messages.push(json!({ "role": role(message.role), "content": message.content }));
    }
    let mut names = Vec::<(&str, &str)>::new();
    for item in &request.extra_items {
        match item {
            InputItem::Message(message) => {
                messages.push(json!({ "role": role(message.role), "content": message.content }))
            }
            InputItem::FunctionCall(call) => {
                names.push((call.call_id.as_str(), call.name.as_str()));
                let arguments: Value =
                    serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));
                let tool_call =
                    json!({ "function": { "name": call.name, "arguments": arguments } });
                // Consecutive calls belong to one assistant message.
                let last = messages.last_mut().filter(|last| {
                    last["role"] == "assistant"
                        && last["content"] == ""
                        && last["tool_calls"].is_array()
                });
                match last {
                    Some(last) => last["tool_calls"]
                        .as_array_mut()
                        .expect("checked above")
                        .push(tool_call),
                    None => messages.push(
                        json!({ "role": "assistant", "content": "", "tool_calls": [tool_call] }),
                    ),
                }
            }
            InputItem::FunctionCallOutput(result) => {
                let mut message = json!({ "role": "tool", "content": result.output });
                if let Some((_, name)) = names.iter().find(|(id, _)| *id == result.call_id) {
                    message["tool_name"] = json!(name);
                }
                messages.push(message);
            }
        }
    }
    let mut payload = json!({ "model": request.model, "messages": messages, "stream": true });
    if let Some(spec) = &request.json_schema {
        payload["format"] = spec.schema.clone();
    }
    if !request.tools.is_empty() {
        payload["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({ "type": "function", "function": {
                    "name": tool.name, "description": tool.description,
                    "parameters": tool.parameters,
                } })
            })
            .collect();
    }
    payload
}

#[derive(Default)]
struct OllamaStream {
    full_text: String,
    bytes: usize,
    calls: usize,
}

impl OllamaStream {
    fn decode(&mut self, line: &[u8], out: &mut Vec<StreamEvent>) -> Result<bool, AiError> {
        let line = std::str::from_utf8(line)
            .map_err(|_| AiError::Parse("invalid NDJSON UTF-8".into()))?
            .trim();
        if line.is_empty() {
            return Ok(false);
        }
        let payload: Value =
            serde_json::from_str(line).map_err(|_| AiError::Parse("invalid NDJSON".into()))?;
        if let Some(error) = payload["error"].as_str() {
            let error = error.to_ascii_lowercase();
            return Err(if error.contains("not found") {
                AiError::ModelNotFound
            } else if error.contains("context") {
                AiError::ContextTooLong
            } else {
                AiError::BadRequest(String::new())
            });
        }
        let message = &payload["message"];
        if let Some(thinking) = message["thinking"].as_str().filter(|text| !text.is_empty()) {
            self.count(thinking.len())?;
            out.push(StreamEvent::ReasoningDelta(thinking.into()));
        }
        if let Some(content) = message["content"].as_str().filter(|text| !text.is_empty()) {
            self.count(content.len())?;
            self.full_text.push_str(content);
            out.push(StreamEvent::Delta(content.into()));
        }
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            let function = &call["function"];
            let name = function["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or_else(|| AiError::Parse("function call missing name".into()))?;
            let arguments = match &function["arguments"] {
                Value::String(text) => text.clone(),
                Value::Null => "{}".into(),
                other => other.to_string(),
            };
            self.count(arguments.len())?;
            self.calls += 1;
            let call_id = call["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("call_{}", self.calls));
            out.push(StreamEvent::ToolCallStarted {
                call_id: call_id.clone(),
                name: name.into(),
            });
            out.push(StreamEvent::ToolCallReady(ToolCall {
                call_id,
                name: name.into(),
                arguments,
            }));
        }
        if payload["done"] == true {
            if payload["done_reason"] == "length" && self.full_text.is_empty() && self.calls == 0 {
                return Err(AiError::Parse("incomplete response".into()));
            }
            let input_tokens = payload["prompt_eval_count"].as_u64();
            let output_tokens = payload["eval_count"].as_u64();
            if input_tokens.is_some() || output_tokens.is_some() {
                out.push(StreamEvent::Usage(TokenUsage {
                    input_tokens: input_tokens.unwrap_or(0),
                    output_tokens: output_tokens.unwrap_or(0),
                }));
            }
            out.push(StreamEvent::Completed {
                full_text: std::mem::take(&mut self.full_text),
            });
            return Ok(true);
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
}
