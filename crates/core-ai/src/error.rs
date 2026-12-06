use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub enum AiError {
    Unauthorized,
    InvalidGrant,
    QuotaExceeded,
    RateLimited { retry_after_secs: Option<u64> },
    BadRequest(String),
    Network(String),
    Cancelled,
    Parse(String),
    InvalidState(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Detail strings may have originated outside Margen. Never print them.
        f.write_str(match self {
            Self::Unauthorized => "ChatGPT authorization is required",
            Self::InvalidGrant => "ChatGPT authorization has expired or been revoked",
            Self::QuotaExceeded => "ChatGPT usage limit reached",
            Self::RateLimited { .. } => "ChatGPT rate limit reached",
            Self::BadRequest(_) => "ChatGPT rejected the request",
            Self::Network(_) => "Could not connect to ChatGPT",
            Self::Cancelled => "AI operation cancelled",
            Self::Parse(_) => "ChatGPT returned an invalid response",
            Self::InvalidState(_) => "The AI operation could not be completed",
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
