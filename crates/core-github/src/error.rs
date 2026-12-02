use std::fmt;

/// Result of a GitHub API or device flow call.
pub type Result<T> = std::result::Result<T, GithubError>;

/// A failure that produced no HTTP response, such as a refused connection or a TLS error.
///
/// The message never contains the token: the token travels in the `Authorization` header, not in
/// the URL that transports put in their messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportError {
    message: String,
}

impl TransportError {
    /// Wraps a transport message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The transport message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TransportError {}

/// A device flow failure GitHub will not resolve by polling again.
///
/// The variant is a fixed classification rather than the remote text: GitHub's `error` and
/// `error_description` fields are untrusted and may echo request content, so no error or log
/// carries them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceFlowError {
    /// The device code was not issued by GitHub, or the client id does not match it.
    IncorrectDeviceCode,
    /// The client is not allowed to use the device flow grant.
    UnsupportedGrantType,
    /// GitHub reported an error code this client does not classify.
    Unknown,
    /// The response was not the JSON the device flow expects.
    InvalidResponse,
}

impl fmt::Display for DeviceFlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IncorrectDeviceCode => {
                f.write_str("the device code was not issued to this client")
            }
            Self::UnsupportedGrantType => {
                f.write_str("GitHub does not accept the device flow grant for this client")
            }
            Self::Unknown => f.write_str("GitHub reported an unrecognized device flow error"),
            Self::InvalidResponse => {
                f.write_str("GitHub returned an unexpected device flow response")
            }
        }
    }
}

impl std::error::Error for DeviceFlowError {}

/// Something a GitHub call could not do.
#[derive(Debug)]
pub enum GithubError {
    /// The string is not an `owner/name` repository coordinate.
    InvalidRepoSlug(String),
    /// The string is not a branch name this client can put in a URL.
    InvalidBranch(String),
    /// The string is not a non-empty repository path.
    InvalidPath(String),
    /// GitHub rejected the token (`401`).
    Unauthorized { message: String },
    /// The token is valid but lacks access (`403`). A rate limit also answers with this status;
    /// read [`GithubClient::last_rate_limit`](crate::GithubClient::last_rate_limit).
    Forbidden { message: String },
    /// The repository, ref, commit, tree or blob does not exist, or the token cannot see it
    /// (`404`).
    NotFound { message: String },
    /// The repository has no commits yet (`409`).
    ///
    /// The Git Data API cannot create a ref here. Seed the default branch with
    /// [`GithubClient::initialize_empty_repo`](crate::GithubClient::initialize_empty_repo), then
    /// build batches on the commit it returns.
    EmptyRepository { message: String },
    /// GitHub refused the operation for another reason (`409`).
    Conflict { message: String },
    /// The branch moved and the non-forced ref update would lose commits (`422`).
    ///
    /// The caller re-reads the ref, reconciles, and builds a new commit on the fetched head.
    NotFastForward { message: String },
    /// The ref a create call named already exists (`422`).
    ///
    /// GitHub's ref creation never moves an existing ref, so the caller either reuses the branch
    /// or picks another name.
    ReferenceExists { message: String },
    /// GitHub rejected the request body (`422`) for another reason.
    Unprocessable { message: String },
    /// Any other non-success status.
    Api { status: u16, message: String },
    /// The device flow ended without a token.
    DeviceFlow(DeviceFlowError),
    /// The request never produced a response.
    Transport(TransportError),
    /// A request body could not be serialized, or a response body was not the expected JSON.
    Json(serde_json::Error),
    /// A blob's `content` field is not valid base64.
    Base64(base64::DecodeError),
    /// A response omitted a field the call needs.
    MissingField(&'static str),
}

impl GithubError {
    /// The HTTP status the failure came from, when it came from a response.
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Unauthorized { .. } => Some(401),
            Self::Forbidden { .. } => Some(403),
            Self::NotFound { .. } => Some(404),
            Self::EmptyRepository { .. } | Self::Conflict { .. } => Some(409),
            Self::NotFastForward { .. }
            | Self::ReferenceExists { .. }
            | Self::Unprocessable { .. } => Some(422),
            Self::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// The server's message, for the variants that carry one.
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Unauthorized { message }
            | Self::Forbidden { message }
            | Self::NotFound { message }
            | Self::EmptyRepository { message }
            | Self::Conflict { message }
            | Self::NotFastForward { message }
            | Self::ReferenceExists { message }
            | Self::Unprocessable { message }
            | Self::Api { message, .. } => Some(message),
            _ => None,
        }
    }
}

impl fmt::Display for GithubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRepoSlug(slug) => {
                write!(f, "{slug:?} is not an owner/name repository")
            }
            Self::InvalidBranch(branch) => write!(f, "{branch:?} is not a valid branch name"),
            Self::InvalidPath(path) => write!(f, "{path:?} is not a valid vault path"),
            Self::Unauthorized { message } => {
                write!(f, "GitHub rejected the token: {message}")
            }
            Self::Forbidden { message } => write!(f, "GitHub denied access: {message}"),
            Self::NotFound { message } => write!(f, "GitHub found nothing: {message}"),
            Self::EmptyRepository { message } => {
                write!(f, "the repository has no commits yet: {message}")
            }
            Self::Conflict { message } => write!(f, "GitHub refused the operation: {message}"),
            Self::NotFastForward { message } => {
                write!(f, "the branch moved while pushing: {message}")
            }
            Self::ReferenceExists { message } => {
                write!(f, "the reference already exists: {message}")
            }
            Self::Unprocessable { message } => {
                write!(f, "GitHub rejected the request: {message}")
            }
            Self::Api { status, message } => {
                write!(f, "GitHub returned {status}: {message}")
            }
            Self::DeviceFlow(error) => write!(f, "device flow failed: {error}"),
            Self::Transport(error) => write!(f, "GitHub request failed: {error}"),
            Self::Json(error) => write!(f, "GitHub JSON failed: {error}"),
            Self::Base64(error) => write!(f, "the blob content is not valid base64: {error}"),
            Self::MissingField(field) => {
                write!(f, "the GitHub response has no {field:?} field")
            }
        }
    }
}

impl std::error::Error for GithubError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Base64(error) => Some(error),
            Self::DeviceFlow(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TransportError> for GithubError {
    fn from(error: TransportError) -> Self {
        Self::Transport(error)
    }
}

impl From<DeviceFlowError> for GithubError {
    fn from(error: DeviceFlowError) -> Self {
        Self::DeviceFlow(error)
    }
}

/// Maps a non-success response to the matching error variant.
pub(crate) fn from_response(response: &crate::HttpResponse) -> GithubError {
    let message = message_of(&response.body);
    match response.status {
        401 => GithubError::Unauthorized { message },
        403 => GithubError::Forbidden { message },
        404 => GithubError::NotFound { message },
        409 if is_empty_repository(&message) => GithubError::EmptyRepository { message },
        409 => GithubError::Conflict { message },
        422 if is_not_fast_forward(&message) => GithubError::NotFastForward { message },
        422 if reference_exists(&message) => GithubError::ReferenceExists { message },
        422 => GithubError::Unprocessable { message },
        status => GithubError::Api { status, message },
    }
}

/// GitHub answers Git Data calls in an empty repository with `Git Repository is empty.`
fn is_empty_repository(message: &str) -> bool {
    message.to_ascii_lowercase().contains("empty")
}

/// GitHub answers ref updates with `Update is not a fast forward`.
fn is_not_fast_forward(message: &str) -> bool {
    let folded = message.to_ascii_lowercase();
    folded.contains("fast forward") || folded.contains("fast-forward")
}

/// GitHub answers a ref create with `Reference already exists`. A missing base is `Object does
/// not exist`, which stays [`GithubError::Unprocessable`].
fn reference_exists(message: &str) -> bool {
    message.to_ascii_lowercase().contains("already exists")
}

fn message_of(body: &[u8]) -> String {
    #[derive(serde::Deserialize)]
    struct Body {
        message: String,
    }

    match serde_json::from_slice::<Body>(body) {
        Ok(body) => body.message,
        Err(_) => {
            // Keep a proxy's HTML error page out of the log. Long bodies are truncated on a
            // character boundary so a multibyte note never panics.
            let text = String::from_utf8_lossy(body);
            let trimmed = text.trim();
            match trimmed.char_indices().nth(300) {
                Some((cut, _)) => format!("{}...", &trimmed[..cut]),
                None => trimmed.to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_text_body_is_kept_as_the_message() {
        let response = crate::HttpResponse {
            status: 502,
            headers: Vec::new(),
            body: b"bad gateway".to_vec(),
        };
        let error = from_response(&response);
        assert_eq!(error.status(), Some(502));
        assert_eq!(error.message(), Some("bad gateway"));
    }

    #[test]
    fn a_long_body_is_truncated_on_a_character_boundary() {
        let body = "ñ".repeat(400);
        let message = message_of(body.as_bytes());
        assert_eq!(message.chars().count(), 303);
        assert!(message.ends_with("..."));
    }

    #[test]
    fn an_existing_reference_rejection_is_typed() {
        let response = crate::HttpResponse {
            status: 422,
            headers: Vec::new(),
            body: br#"{"message":"Reference already exists"}"#.to_vec(),
        };
        let error = from_response(&response);
        assert!(matches!(error, GithubError::ReferenceExists { .. }));
        assert_eq!(error.status(), Some(422));
        assert_eq!(error.message(), Some("Reference already exists"));

        let missing_base = crate::HttpResponse {
            status: 422,
            headers: Vec::new(),
            body: br#"{"message":"Object does not exist"}"#.to_vec(),
        };
        assert!(matches!(
            from_response(&missing_base),
            GithubError::Unprocessable { .. }
        ));
    }

    #[test]
    fn a_fast_forward_rejection_is_typed() {
        let response = crate::HttpResponse {
            status: 422,
            headers: Vec::new(),
            body: br#"{"message":"Update is not a fast forward"}"#.to_vec(),
        };
        assert!(matches!(
            from_response(&response),
            GithubError::NotFastForward { .. }
        ));
        let other = crate::HttpResponse {
            status: 422,
            headers: Vec::new(),
            body: br#"{"message":"Tree SHA does not exist"}"#.to_vec(),
        };
        assert!(matches!(
            from_response(&other),
            GithubError::Unprocessable { .. }
        ));
    }

    #[test]
    fn an_empty_repository_conflict_is_typed() {
        let response = crate::HttpResponse {
            status: 409,
            headers: Vec::new(),
            body: br#"{"message":"Git Repository is empty."}"#.to_vec(),
        };
        let error = from_response(&response);
        assert!(matches!(error, GithubError::EmptyRepository { .. }));
        assert_eq!(error.status(), Some(409));

        let other = crate::HttpResponse {
            status: 409,
            headers: Vec::new(),
            body: br#"{"message":"The repository is locked"}"#.to_vec(),
        };
        assert!(matches!(
            from_response(&other),
            GithubError::Conflict { .. }
        ));
    }
}
