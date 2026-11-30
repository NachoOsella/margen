//! GitHub's OAuth device flow, the desktop sign-in that needs no client secret.
//!
//! The flow has no timer of its own so it stays runtime-agnostic and testable: the caller sleeps
//! and polls. GitHub ignores a poll that arrives early and answers `slow_down`, so the loop below
//! is the contract.
//!
//! ```no_run
//! # use core_github::{DeviceFlow, HttpClient, TokenPoll};
//! # async fn sign_in<H: HttpClient>(http: H, client_id: &str) -> core_github::Result<()> {
//! let flow = DeviceFlow::new(http, client_id);
//! let code = flow.request_code(&["repo"]).await?;
//! println!("Open {} and enter {}", code.verification_uri, code.user_code);
//!
//! let mut interval = code.interval;
//! loop {
//!     // Sleep `interval` seconds here, with the app's own timer.
//!     let poll = flow.poll(&code).await?;
//!     interval = poll.next_interval(interval);
//!     match poll {
//!         TokenPoll::Authorized { token, .. } => {
//!             let _ = token;
//!             return Ok(());
//!         }
//!         TokenPoll::Pending | TokenPoll::SlowDown { .. } => {}
//!         TokenPoll::Expired | TokenPoll::Denied => return Ok(()),
//!     }
//! }
//! # }
//! ```
//!
//! The scopes decide what the token can do. Vault sync needs `repo`, which is read and write
//! access to private repositories; a token from the flow cannot be narrowed to one repository.

use std::fmt;
use std::fmt::Write as _;

use serde::Deserialize;

use crate::error::{DeviceFlowError, GithubError, Result};
use crate::http::{HttpClient, HttpRequest, HttpResponse, Method};
use crate::token::Token;

const GITHUB_URL: &str = "https://github.com";
const USER_AGENT: &str = "margen";
const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SLOW_DOWN_STEP: u64 = 5;

/// The code a person types at `verification_uri`.
///
/// `Debug` redacts `device_code`, the value the app polls with, and shows the instructions.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// The secret code the app polls with; never logged.
    pub device_code: String,
    /// The short code the person types.
    pub user_code: String,
    /// The page where the code is entered, such as `https://github.com/login/device`.
    pub verification_uri: String,
    /// Seconds the code stays valid.
    pub expires_in: u64,
    /// Minimum seconds between polls.
    pub interval: u64,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("device_code", &"<redacted>")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

/// The answer to one poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenPoll {
    /// The person has not authorized the code yet.
    Pending,
    /// Polling is too fast; wait before the next attempt.
    SlowDown {
        /// The interval GitHub asked for, when the response includes one.
        interval: Option<u64>,
    },
    /// The code expired before the person authorized it.
    Expired,
    /// The person declined the authorization.
    Denied,
    /// The authorization finished.
    Authorized {
        /// The access token, redacted in `Debug`.
        token: Token,
        /// The scopes GitHub granted, space separated.
        scope: String,
        /// The token type, normally `bearer`.
        token_type: String,
    },
}

impl TokenPoll {
    /// Seconds to wait after this answer, adding GitHub's step on `slow_down`.
    pub fn next_interval(&self, current: u64) -> u64 {
        match self {
            Self::SlowDown { interval } => interval.unwrap_or(current + SLOW_DOWN_STEP),
            _ => current,
        }
    }
}

/// Requests device codes and polls them for a token.
///
/// The `client_id` is the GitHub OAuth app's public id; the device flow has no client secret.
/// [`DeviceFlow::with_base_url`] points the flow at another host, which is what the tests use.
pub struct DeviceFlow<H> {
    http: H,
    client_id: String,
    base_url: String,
}

impl<H> fmt::Debug for DeviceFlow<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceFlow")
            .field("base_url", &self.base_url)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

impl<H: HttpClient> DeviceFlow<H> {
    /// A flow against `github.com`.
    pub fn new(http: H, client_id: impl Into<String>) -> Self {
        Self::with_base_url(http, client_id, GITHUB_URL)
    }

    /// A flow against another host.
    pub fn with_base_url(
        http: H,
        client_id: impl Into<String>,
        base_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            client_id: client_id.into(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
        }
    }

    /// The OAuth app id the flow authenticates as.
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// Asks GitHub for a device code. Show [`DeviceCode::user_code`] and
    /// [`DeviceCode::verification_uri`] to the person.
    pub async fn request_code(&self, scopes: &[&str]) -> Result<DeviceCode> {
        let mut form = vec![("client_id".to_owned(), self.client_id.clone())];
        if !scopes.is_empty() {
            form.push(("scope".to_owned(), scopes.join(" ")));
        }
        let body = self.post("login/device/code", &form).await?;
        if let Some(code) = body.error.as_deref() {
            return Err(flow_error(code));
        }
        Ok(DeviceCode {
            device_code: body
                .device_code
                .ok_or(GithubError::MissingField("device_code"))?,
            user_code: body
                .user_code
                .ok_or(GithubError::MissingField("user_code"))?,
            verification_uri: body
                .verification_uri
                .ok_or(GithubError::MissingField("verification_uri"))?,
            expires_in: body.expires_in.unwrap_or(900),
            interval: body.interval.unwrap_or(5),
        })
    }

    /// Polls the token endpoint once.
    ///
    /// [`TokenPoll::Authorized`] carries the token; the other answers tell the caller whether to
    /// wait, stop, or show the person that the code expired or was declined. An answer that needs
    /// a new client or code, such as `incorrect_device_code`, is an error.
    pub async fn poll(&self, code: &DeviceCode) -> Result<TokenPoll> {
        let form = vec![
            ("client_id".to_owned(), self.client_id.clone()),
            ("device_code".to_owned(), code.device_code.clone()),
            ("grant_type".to_owned(), GRANT_TYPE.to_owned()),
        ];
        let body = self.post("login/oauth/access_token", &form).await?;

        match body.error.as_deref() {
            Some("authorization_pending") => Ok(TokenPoll::Pending),
            Some("slow_down") => Ok(TokenPoll::SlowDown {
                interval: body.interval,
            }),
            Some("expired_token") => Ok(TokenPoll::Expired),
            Some("access_denied") => Ok(TokenPoll::Denied),
            Some(code) => Err(flow_error(code)),
            None => {
                let token = body
                    .access_token
                    .ok_or(GithubError::MissingField("access_token"))?;
                Ok(TokenPoll::Authorized {
                    token: Token::new(token),
                    scope: body.scope.unwrap_or_default(),
                    token_type: body.token_type.unwrap_or_default(),
                })
            }
        }
    }

    async fn post(&self, path: &str, form: &[(String, String)]) -> Result<OAuthBody> {
        let request = HttpRequest {
            method: Method::Post,
            url: format!("{}/{path}", self.base_url),
            headers: vec![
                ("Accept".to_owned(), "application/json".to_owned()),
                (
                    "Content-Type".to_owned(),
                    "application/x-www-form-urlencoded".to_owned(),
                ),
                ("User-Agent".to_owned(), USER_AGENT.to_owned()),
            ],
            body: Some(form_encode(form)),
        };
        let response = self
            .http
            .request(request)
            .await
            .map_err(GithubError::Transport)?;
        parse_oauth(&response)
    }
}

/// One shape for the device code, token and error responses; GitHub answers the OAuth endpoints
/// with 200 and an `error` field for the expected failures.
///
/// The OAuth endpoints send the device code and the access token in this body; the manual
/// `Debug` keeps both out of logs. `error_description` is deliberately not parsed: it is remote
/// text that may echo request content, so no error carries it.
#[derive(Default, Deserialize)]
struct OAuthBody {
    #[serde(default)]
    device_code: Option<String>,
    #[serde(default)]
    user_code: Option<String>,
    #[serde(default)]
    verification_uri: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    interval: Option<u64>,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

impl fmt::Debug for OAuthBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthBody")
            .field(
                "device_code",
                &self.device_code.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "access_token",
                &self.access_token.as_ref().map(|_| "<redacted>"),
            )
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

fn parse_oauth(response: &HttpResponse) -> Result<OAuthBody> {
    let success = (200..300).contains(&response.status);
    match serde_json::from_slice::<OAuthBody>(&response.body) {
        // A 200 with an error field is a normal answer the caller interprets; a non-2xx with one
        // is still a flow failure, but the classification describes it better than the status.
        Ok(body) if success || body.error.is_some() => Ok(body),
        Ok(_) => Err(status_error(response.status)),
        // serde includes the offending value in its message, and that value may be a token or a
        // device code. Report a fixed variant instead.
        Err(_) if success => Err(GithubError::DeviceFlow(DeviceFlowError::InvalidResponse)),
        Err(_) => Err(status_error(response.status)),
    }
}

fn flow_error(code: &str) -> GithubError {
    let error = match code {
        "incorrect_device_code" => DeviceFlowError::IncorrectDeviceCode,
        "unsupported_grant_type" => DeviceFlowError::UnsupportedGrantType,
        _ => DeviceFlowError::Unknown,
    };
    GithubError::DeviceFlow(error)
}

/// The OAuth endpoints answer with error JSON, so a body that does not parse says nothing the
/// client can trust. Report the status only; the raw response never reaches an error.
fn status_error(status: u16) -> GithubError {
    GithubError::Api {
        status,
        message: "the OAuth endpoint failed without an error code".to_owned(),
    }
}

/// Percent-encodes an `application/x-www-form-urlencoded` body. The crate has no other form use,
/// so it does not carry a URL library.
fn form_encode(form: &[(String, String)]) -> Vec<u8> {
    let mut encoded = String::new();
    for (index, (key, value)) in form.iter().enumerate() {
        if index > 0 {
            encoded.push('&');
        }
        encode_component(key, &mut encoded);
        encoded.push('=');
        encode_component(value, &mut encoded);
    }
    encoded.into_bytes()
}

fn encode_component(value: &str, out: &mut String) {
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_bodies_percent_encode_reserved_bytes() {
        let form = vec![
            ("client_id".to_owned(), "abc".to_owned()),
            ("scope".to_owned(), "repo gist".to_owned()),
            ("grant_type".to_owned(), GRANT_TYPE.to_owned()),
        ];
        let body = String::from_utf8(form_encode(&form)).unwrap();
        assert_eq!(
            body,
            "client_id=abc&scope=repo%20gist&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"
        );
    }

    #[test]
    fn slow_down_moves_the_interval_by_five_seconds_or_what_github_asks() {
        assert_eq!(TokenPoll::SlowDown { interval: None }.next_interval(5), 10);
        assert_eq!(
            TokenPoll::SlowDown { interval: Some(30) }.next_interval(5),
            30
        );
        assert_eq!(TokenPoll::Pending.next_interval(5), 5);
    }
}
