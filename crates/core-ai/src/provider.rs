use std::fmt;
use std::ops::ControlFlow;

use core_config::AiCredential;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::AiError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub label: String,
    pub visibility: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
        }
    }
}

impl fmt::Debug for ChatMessage {
    // Message text is user content; keep it out of logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMessage")
            .field("role", &self.role)
            .field("chars", &self.content.chars().count())
            .finish()
    }
}

/// How Margen authenticates with a provider. Secrets never appear in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub enum ProviderAuth {
    /// ChatGPT sign-in (OAuth, requires the plan scope).
    ChatGptOAuth(AiCredential),
    /// An OpenAI-compatible Responses API with a bearer API key.
    OpenAiApiKey {
        api_key: String,
        /// Defaults to `https://api.openai.com/v1` when `None` or empty.
        base_url: Option<String>,
    },
    /// A local or remote Ollama server, such as `http://localhost:11434`.
    Ollama { base_url: String },
}

impl ProviderAuth {
    /// Stable provider identifier for settings and audit entries.
    pub fn provider_id(&self) -> &'static str {
        match self {
            Self::ChatGptOAuth(_) => "chatgpt",
            Self::OpenAiApiKey { .. } => "openai",
            Self::Ollama { .. } => "ollama",
        }
    }

    /// Secrets an implementation must redact from anything it logs.
    pub fn secrets(&self) -> Vec<&str> {
        match self {
            Self::ChatGptOAuth(credential) => {
                let mut secrets = vec![credential.access_token.as_str()];
                secrets.extend(credential.refresh_token.as_deref());
                secrets
            }
            Self::OpenAiApiKey { api_key, .. } => vec![api_key.as_str()],
            Self::Ollama { .. } => Vec::new(),
        }
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .collect()
    }
}

impl fmt::Debug for ProviderAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChatGptOAuth(credential) => {
                f.debug_tuple("ChatGptOAuth").field(credential).finish()
            }
            Self::OpenAiApiKey { api_key, base_url } => f
                .debug_struct("OpenAiApiKey")
                .field(
                    "api_key",
                    &if api_key.is_empty() { "" } else { "<redacted>" },
                )
                .field("base_url", base_url)
                .finish(),
            Self::Ollama { base_url } => f
                .debug_struct("Ollama")
                .field("base_url", base_url)
                .finish(),
        }
    }
}

#[derive(Clone)]
pub struct JsonSchemaSpec {
    pub name: String,
    pub schema: Value,
}

/// A function the model may call. `parameters` is a JSON Schema object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// A function call the model requested. `arguments` is the raw JSON text it produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: String,
}

/// The result Margen returns for a [`ToolCall`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub output: String,
    pub is_error: bool,
}

impl ToolResult {
    pub fn ok(call_id: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            call_id: call_id.into(),
            output: output.into(),
            is_error: false,
        }
    }

    pub fn error(call_id: impl Into<String>, output: impl Into<String>) -> Self {
        Self {
            call_id: call_id.into(),
            output: output.into(),
            is_error: true,
        }
    }
}

/// Conversation items sent after [`ChatRequest::messages`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputItem {
    Message(ChatMessage),
    FunctionCall(ToolCall),
    FunctionCallOutput(ToolResult),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Default)]
pub struct ChatRequest {
    pub model: String,
    pub instructions: String,
    pub messages: Vec<ChatMessage>,
    pub json_schema: Option<JsonSchemaSpec>,
    /// Functions the model may call. Empty disables tool calling.
    pub tools: Vec<ToolDefinition>,
    /// Items appended after `messages`, such as tool calls and their outputs.
    pub extra_items: Vec<InputItem>,
    /// Continues a stored response (Responses API only). Margen sends `store: false`,
    /// so this is only useful with providers that store responses.
    pub previous_response_id: Option<String>,
}

impl ChatRequest {
    pub fn new(
        model: impl Into<String>,
        instructions: impl Into<String>,
        messages: Vec<ChatMessage>,
    ) -> Self {
        Self {
            model: model.into(),
            instructions: instructions.into(),
            messages,
            ..Self::default()
        }
    }

    pub fn with_tools(mut self, tools: Vec<ToolDefinition>) -> Self {
        self.tools = tools;
        self
    }

    pub fn with_extra_items(mut self, items: Vec<InputItem>) -> Self {
        self.extra_items = items;
        self
    }
}

/// Streaming events. Every provider ends a successful stream with exactly one `Completed`.
/// Consumers that only render text may ignore every other variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Delta(String),
    Completed {
        full_text: String,
    },
    /// Reasoning summary text, shown apart from the answer.
    ReasoningDelta(String),
    ToolCallStarted {
        call_id: String,
        name: String,
    },
    ToolCallDelta {
        call_id: String,
        delta: String,
    },
    /// A complete tool call. Sent before `Completed`.
    ToolCallReady(ToolCall),
    /// Sent before `Completed` when the provider reports usage.
    Usage(TokenUsage),
}

/// The original ChatGPT-credential provider interface, kept for existing callers.
#[allow(async_fn_in_trait)]
pub trait AiProvider {
    async fn list_models(&self, credential: &AiCredential) -> Result<Vec<ModelInfo>, AiError>;

    async fn stream_chat(
        &self,
        credential: &AiCredential,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError>;

    async fn complete_structured<T: DeserializeOwned>(
        &self,
        credential: &AiCredential,
        request: &ChatRequest,
    ) -> Result<T, AiError> {
        if request.json_schema.is_none() {
            return Err(AiError::InvalidState(
                "structured completion requires a JSON schema".into(),
            ));
        }
        let mut output = None;
        self.stream_chat(credential, request, &mut |event| {
            if let StreamEvent::Completed { full_text } = event {
                output = Some(full_text);
            }
            ControlFlow::Continue(())
        })
        .await?;
        parse_structured(output)
    }
}

/// A provider client that already holds its authentication. Implemented by
/// [`crate::OpenAiApiKeyClient`], [`crate::OllamaClient`], [`crate::SiwcSession`] and
/// [`crate::AuthedClient`]; [`crate::run_agent_turn`] runs on top of it.
#[allow(async_fn_in_trait)]
pub trait AiClient {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError>;

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError>;

    async fn complete_structured_response<T: DeserializeOwned>(
        &self,
        request: &ChatRequest,
    ) -> Result<T, AiError> {
        if request.json_schema.is_none() {
            return Err(AiError::InvalidState(
                "structured completion requires a JSON schema".into(),
            ));
        }
        let mut output = None;
        self.stream_response(request, &mut |event| {
            if let StreamEvent::Completed { full_text } = event {
                output = Some(full_text);
            }
            ControlFlow::Continue(())
        })
        .await?;
        parse_structured(output)
    }
}

impl<T: AiClient + ?Sized> AiClient for &T {
    async fn fetch_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        (**self).fetch_models().await
    }

    async fn stream_response(
        &self,
        request: &ChatRequest,
        on_event: &mut dyn FnMut(StreamEvent) -> ControlFlow<()>,
    ) -> Result<(), AiError> {
        (**self).stream_response(request, on_event).await
    }
}

fn parse_structured<T: DeserializeOwned>(output: Option<String>) -> Result<T, AiError> {
    serde_json::from_str(output.as_deref().unwrap_or_default())
        .map_err(|_| AiError::Parse("invalid structured response".into()))
}
