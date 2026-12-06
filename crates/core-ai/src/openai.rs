use std::ops::ControlFlow;

use core_config::AiCredential;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::{Headers, HttpClient, HttpRequest, Method, success};
use crate::oauth::{API_RESOURCE, PLAN_SCOPE};
use crate::sse::{SseDecoder, SseEvent};
use crate::{AiError, AiProvider, ChatRequest, ModelInfo, StreamEvent};

const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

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

    fn request(
        &self,
        credential: &AiCredential,
        method: Method,
        path: &str,
    ) -> Result<HttpRequest, AiError> {
        if !credential.is_connected() {
            return Err(AiError::Unauthorized);
        }
        Ok(HttpRequest {
            method,
            url: format!("{}{}", self.base_url.trim_end_matches('/'), path),
            headers: vec![(
                "Authorization".into(),
                format!("Bearer {}", credential.access_token),
            )],
            body: Vec::new(),
        })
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

impl<H: HttpClient> AiProvider for OpenAiSiwcClient<H> {
    async fn list_models(&self, credential: &AiCredential) -> Result<Vec<ModelInfo>, AiError> {
        let response = self
            .http
            .request(self.request(credential, Method::Get, "/models")?)
            .await?;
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
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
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
        let mut http_request = self.request(credential, Method::Post, "/responses")?;
        http_request.headers.extend([
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "text/event-stream".into()),
        ]);
        let mut payload = json!({
            "model": request.model, "instructions": request.instructions,
            "input": request.messages, "stream": true, "store": false,
        });
        if let Some(spec) = &request.json_schema {
            payload["text"] = json!({ "format": {
                "type": "json_schema", "name": spec.name, "schema": spec.schema, "strict": true,
            } });
        }
        http_request.body = serde_json::to_vec(&payload)
            .map_err(|_| AiError::BadRequest("invalid chat request".into()))?;

        let mut decoder = SseDecoder::new();
        let mut full_text = String::new();
        let mut outcome = None;
        let head = self
            .http
            .request_stream(http_request, &mut |chunk| {
                let result = decoder.push(chunk, |event| {
                    let SseEvent::Message { event, data } = event else {
                        return ControlFlow::Break(());
                    };
                    match decode_event(event.as_deref(), &data) {
                        Ok(ResponseEvent::Delta(delta))
                            if full_text.len() + delta.len() <= MAX_OUTPUT_BYTES =>
                        {
                            full_text.push_str(&delta);
                            if on_event(StreamEvent::Delta(delta)).is_break() {
                                outcome = Some(Err(AiError::Cancelled));
                            }
                        }
                        Ok(ResponseEvent::Delta(_)) => {
                            outcome = Some(Err(AiError::Parse("response exceeds limit".into())))
                        }
                        Ok(ResponseEvent::Completed) => {
                            let flow = on_event(StreamEvent::Completed {
                                full_text: std::mem::take(&mut full_text),
                            });
                            outcome = Some(if flow.is_break() {
                                Err(AiError::Cancelled)
                            } else {
                                Ok(())
                            });
                        }
                        Ok(ResponseEvent::Other) => {}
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
}

enum ResponseEvent {
    Delta(String),
    Completed,
    Other,
}

fn decode_event(event: Option<&str>, data: &str) -> Result<ResponseEvent, AiError> {
    let payload: Value =
        serde_json::from_str(data).map_err(|_| AiError::Parse("invalid response event".into()))?;
    Ok(
        match event
            .filter(|name| *name != "message")
            .or_else(|| payload["type"].as_str())
        {
            Some("response.output_text.delta") => ResponseEvent::Delta(
                payload["delta"]
                    .as_str()
                    .ok_or_else(|| AiError::Parse("missing response delta".into()))?
                    .into(),
            ),
            Some("response.completed") => ResponseEvent::Completed,
            Some("response.failed" | "error") => {
                let code = payload
                    .pointer("/response/error/code")
                    .or_else(|| payload.pointer("/error/code"))
                    .or_else(|| payload.get("code"))
                    .and_then(Value::as_str);
                return Err(map_error(None, code, &[]));
            }
            Some("response.incomplete") => {
                return Err(AiError::Parse("incomplete response".into()));
            }
            _ => ResponseEvent::Other,
        },
    )
}

pub(crate) fn http_error(status: u16, headers: &Headers, body: &[u8]) -> AiError {
    let payload: Value = serde_json::from_slice(body).unwrap_or_default();
    let code = payload
        .pointer("/error/code")
        .or_else(|| payload.get("code"))
        .and_then(Value::as_str);
    map_error(Some(status), code, headers)
}

fn map_error(status: Option<u16>, code: Option<&str>, headers: &[(String, String)]) -> AiError {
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
        (Some(400 | 403 | 422), _) | (_, Some("invalid_request_error")) => {
            AiError::BadRequest(String::new())
        }
        _ => AiError::Network(String::new()),
    }
}
