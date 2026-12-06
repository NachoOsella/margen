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

#[derive(Clone)]
pub struct JsonSchemaSpec {
    pub name: String,
    pub schema: Value,
}

#[derive(Clone)]
pub struct ChatRequest {
    pub model: String,
    pub instructions: String,
    pub messages: Vec<ChatMessage>,
    pub json_schema: Option<JsonSchemaSpec>,
}

pub enum StreamEvent {
    Delta(String),
    Completed { full_text: String },
}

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
        serde_json::from_str(output.as_deref().unwrap_or_default())
            .map_err(|_| AiError::Parse("invalid structured response".into()))
    }
}
