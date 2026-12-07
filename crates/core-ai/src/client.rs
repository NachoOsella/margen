//! Dispatch from a [`ProviderAuth`] to the matching provider client.

use std::ops::ControlFlow;

use crate::http::HttpClient;
use crate::{
    AiClient, AiError, ChatRequest, ModelInfo, OllamaClient, OpenAiApiKeyClient, OpenAiSiwcClient,
    ProviderAuth, StreamEvent,
};

/// Any configured provider as an [`AiClient`]. Borrowing keeps one pooled transport and
/// lets the caller refresh a ChatGPT credential between turns.
pub struct AuthedClient<'a, H> {
    pub http: &'a H,
    pub auth: &'a ProviderAuth,
}

impl<'a, H: HttpClient> AuthedClient<'a, H> {
    pub fn new(http: &'a H, auth: &'a ProviderAuth) -> Self {
        Self { http, auth }
    }
}

impl<H: HttpClient> AiClient for AuthedClient<'_, H> {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        list_models_with_auth(self.http, self.auth).await
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        stream_with_auth(self.http, self.auth, request, on_event).await
    }
}

pub async fn list_models_with_auth<H: HttpClient>(
    http: &H,
    auth: &ProviderAuth,
) -> Result<Vec<ModelInfo>, AiError> {
    match auth {
        ProviderAuth::ChatGptOAuth(credential) => {
            OpenAiSiwcClient::new(http)
                .session(credential)
                .fetch_models()
                .await
        }
        ProviderAuth::OpenAiApiKey { api_key, base_url } => {
            OpenAiApiKeyClient::with_base_url(
                http,
                api_key.as_str(),
                base_url.as_deref().unwrap_or_default(),
            )
            .fetch_models()
            .await
        }
        ProviderAuth::Ollama { base_url } => {
            OllamaClient::with_base_url(http, base_url.as_str())
                .fetch_models()
                .await
        }
    }
}

pub async fn stream_with_auth<H: HttpClient>(
    http: &H,
    auth: &ProviderAuth,
    request: &ChatRequest,
    on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
) -> Result<(), AiError> {
    if request.model.trim().is_empty() {
        return Err(AiError::InvalidState("select an AI model first".into()));
    }
    match auth {
        ProviderAuth::ChatGptOAuth(credential) => {
            OpenAiSiwcClient::new(http)
                .session(credential)
                .stream_response(request, on_event)
                .await
        }
        ProviderAuth::OpenAiApiKey { api_key, base_url } => {
            OpenAiApiKeyClient::with_base_url(
                http,
                api_key.as_str(),
                base_url.as_deref().unwrap_or_default(),
            )
            .stream_response(request, on_event)
            .await
        }
        ProviderAuth::Ollama { base_url } => {
            OllamaClient::with_base_url(http, base_url.as_str())
                .stream_response(request, on_event)
                .await
        }
    }
}
