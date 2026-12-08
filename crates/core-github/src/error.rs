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
    /// Organization policy or SSO restricts this OAuth credential.
    OrgOAuthRestricted,
    /// A repository ruleset or branch protection refused a ref update.
    RulesetBlocked,
    /// The requested new repository name is already in use.
    RepoAlreadyExists(String),
    /// The authentication service could not complete a request.
    AuthService(String),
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
            Self::Forbidden { .. } | Self::OrgOAuthRestricted => Some(403),
            Self::NotFound { .. } => Some(404),
            Self::EmptyRepository { .. } | Self::Conflict { .. } => Some(409),
            Self::NotFastForward { .. }
            | Self::ReferenceExists { .. }
            | Self::Unprocessable { .. }
            | Self::RepoAlreadyExists(_) => Some(422),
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
            Self::OrgOAuthRestricted => f.write_str("GitHub organization policy restricts access"),
            Self::RulesetBlocked => {
                f.write_str("GitHub branch protection or a ruleset blocked the ref update")
            }
            Self::RepoAlreadyExists(name) => {
                write!(f, "the repository name {name:?} is already in use")
            }
            Self::AuthService(message) => write!(f, "GitHub sign-in service: {message}"),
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
    let remote = remote_message(response);
    let fixed = str::to_owned;
    match response.status {
        401 => GithubError::Unauthorized {
            message: fixed("Bad credentials"),
        },
        403 if org_oauth_restricted(response) => GithubError::OrgOAuthRestricted,
        403 => GithubError::Forbidden {
            message: fixed(if remote.contains("rate limit") {
                "rate limit exceeded"
            } else {
                "Forbidden"
            }),
        },
        404 => GithubError::NotFound {
            message: fixed("Not Found"),
        },
        409 if remote.contains("repository is empty") => GithubError::EmptyRepository {
            message: fixed("Git Repository is empty."),
        },
        409 => GithubError::Conflict {
            message: fixed("Conflict"),
        },
        422 if remote.contains("fast forward") || remote.contains("fast-forward") => {
            GithubError::NotFastForward {
                message: fixed("Update is not a fast forward"),
            }
        }
        422 if remote.contains("reference already exists") => GithubError::ReferenceExists {
            message: fixed("Reference already exists"),
        },
        422 => GithubError::Unprocessable {
            message: fixed(if remote == "invalid ref name" {
                "Invalid ref name"
            } else {
                "Validation failed"
            }),
        },
        status => GithubError::Api {
            status,
            message: fixed("Unexpected HTTP status"),
        },
    }
}

pub(crate) fn org_oauth_restricted(response: &crate::HttpResponse) -> bool {
    if response
        .header("x-github-sso")
        .is_some_and(|value| !value.trim().is_empty())
    {
        return true;
    }
    if response.status != 403 {
        return false;
    }
    let message = remote_message(response);
    message.contains("saml enforcement")
        || message.contains("saml sso")
        || message.contains("oauth app access restriction")
        || (message.contains("organization")
            && message.contains("oauth app")
            && (message.contains("restrict") || message.contains("approv")))
}

pub(crate) fn ruleset_blocked(response: &crate::HttpResponse) -> bool {
    if !matches!(response.status, 403 | 422) {
        return false;
    }
    let message = remote_message(response);
    [
        "gh006",
        "gh013",
        "protected branch",
        "branch protection",
        "repository rule",
        "ruleset",
    ]
    .iter()
    .any(|signal| message.contains(signal))
}

pub(crate) fn repo_name_conflict(response: &crate::HttpResponse) -> bool {
    if response.status != 422 {
        return false;
    }
    let is_conflict = |message: &str| {
        let message = message.to_ascii_lowercase();
        message.contains("already exists") || message.contains("already taken")
    };
    let message = remote_message(response);
    if (message.contains("repository") || message.contains("name")) && is_conflict(&message) {
        return true;
    }
    let Ok(body) = serde_json::from_slice::<serde_json::Value>(&response.body) else {
        return false;
    };
    body["errors"].as_array().is_some_and(|errors| {
        errors.iter().any(|error| {
            error["field"].as_str() == Some("name")
                && (error["code"].as_str() == Some("already_exists")
                    || error["message"].as_str().is_some_and(is_conflict))
        })
    })
}

// Remote text may echo credentials. Use it to classify failures, never to render them.
fn remote_message(response: &crate::HttpResponse) -> String {
    #[derive(serde::Deserialize)]
    struct Body {
        message: String,
    }

    if let Ok(body) = serde_json::from_slice::<Body>(&response.body) {
        body.message.to_ascii_lowercase()
    } else {
        String::from_utf8_lossy(&response.body).to_ascii_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_do_not_echo_plain_text_or_json_bodies() {
        for body in [
            b"bad gateway shared-secret".as_slice(),
            br#"{"message":"shared-secret"}"#,
        ] {
            let error = from_response(&crate::HttpResponse {
                status: 502,
                headers: Vec::new(),
                body: body.to_vec(),
            });
            assert_eq!(error.status(), Some(502));
            assert!(!format!("{error} {error:?}").contains("shared-secret"));
        }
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
