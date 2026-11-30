use std::fmt;

/// A GitHub credential: an OAuth access token or a fine-grained personal access token.
///
/// The value is only reachable through [`Token::expose`]. [`Debug`] and [`Display`] print
/// `<redacted>`, so a token can travel through logs, errors and `{:?}` without leaking.
///
/// ```
/// use core_github::Token;
///
/// let token = Token::new("ghp_secret");
/// assert_eq!(format!("{token:?}"), "Token(<redacted>)");
/// assert_eq!(format!("{token}"), "Token(<redacted>)");
/// assert_eq!(token.expose(), "ghp_secret");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// Wraps a token value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The token value, for the `Authorization` header and for credential storage.
    ///
    /// Every caller that exposes it is responsible for keeping it out of logs and error
    /// messages.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether the token has no value.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

impl From<&str> for Token {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for Token {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}
