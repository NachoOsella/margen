use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub enum AiError {
    Unauthorized,
    InvalidGrant,
    QuotaExceeded,
    RateLimited {
        retry_after_secs: Option<u64>,
    },
    BadRequest(String),
    Network(String),
    Cancelled,
    Parse(String),
    InvalidState(String),
    /// The conversation and its context do not fit the model's context window.
    ContextTooLong,
    /// The selected model does not exist or the account cannot use it.
    ModelNotFound,
    /// The provider answered 502, 503 or 504, or is otherwise temporarily unavailable.
    ServerUnavailable,
    /// The agent reached its step limit without producing a final answer.
    ToolLoopLimit,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Detail strings may have originated outside Margen. Never print them.
        f.write_str(match self {
            Self::Unauthorized => "AI authorization is required",
            Self::InvalidGrant => "AI authorization has expired or been revoked",
            Self::QuotaExceeded => "AI usage limit reached",
            Self::RateLimited { .. } => "AI rate limit reached",
            Self::BadRequest(_) => "The AI provider rejected the request",
            Self::Network(_) => "Could not connect to the AI provider",
            Self::Cancelled => "AI operation cancelled",
            Self::Parse(_) => "The AI provider returned an invalid response",
            Self::InvalidState(_) => "The AI operation could not be completed",
            Self::ContextTooLong => "AI context length exceeded",
            Self::ModelNotFound => "The selected AI model is not available",
            Self::ServerUnavailable => "The AI provider is temporarily unavailable",
            Self::ToolLoopLimit => "The AI agent reached its step limit",
        })
    }
}

impl fmt::Debug for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for AiError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransportError;

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AI HTTP transport failed")
    }
}

impl std::error::Error for TransportError {}

impl From<TransportError> for AiError {
    fn from(_: TransportError) -> Self {
        Self::Network(String::new())
    }
}
