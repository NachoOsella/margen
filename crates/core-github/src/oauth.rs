//! Desktop OAuth exchange through the Margen authentication service.

use std::fmt;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::pairing::parse_scopes;
use crate::url::http_origin;
use crate::{GithubError, HttpClient, HttpRequest, HttpResponse, Method, Result, Token, User};

/// Default service address when the caller does not configure one.
pub const DEFAULT_AUTH_SERVICE_URL: &str = "https://auth.margen.app";

/// Computes a base64url-encoded SHA-256 PKCE challenge without padding.
pub fn s256_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(crate::sha256::digest(verifier.as_bytes()))
}

/// Checks a service base URL before any credential is sent to it.
/// Plain HTTP is allowed only on `localhost` or `127.0.0.1` for local development.
pub fn validate_service_url(base_url: &str) -> Result<()> {
    if !base_url.contains('?') && is_secure_url(base_url) {
        return Ok(());
    }
    Err(service_error(
        "the service address must be HTTPS or HTTP on localhost",
    ))
}

fn is_secure_url(url: &str) -> bool {
    http_origin(url).is_some_and(|(scheme, host, _, _)| {
        scheme.eq_ignore_ascii_case("https")
            || host.eq_ignore_ascii_case("localhost")
            || host == "127.0.0.1"
    })
}

/// An in-progress login. The verifier stays on the device until pickup.
#[derive(Clone)]
pub struct DesktopHandoff {
    pub handoff_id: String,
    pub authorize_url: String,
    pub verifier: String,
    pub expires_in: u64,
}

impl fmt::Debug for DesktopHandoff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopHandoff")
            .field("handoff_id", &"<redacted>")
            .field("authorize_url", &"<redacted>")
            .field("verifier", &"<redacted>")
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// Credentials and metadata from a successful desktop pickup or refresh.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthTokenBundle {
    pub access_token: Token,
    pub refresh_token: Option<Token>,
    pub expires_in: Option<u64>,
    pub refresh_token_expires_in: Option<u64>,
    pub scopes: Vec<String>,
    pub user: Option<User>,
}

impl fmt::Debug for OAuthTokenBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokenBundle")
            .field("access_token", &self.access_token)
            .field("refresh_token", &self.refresh_token)
            .field("expires_in", &self.expires_in)
            .field("refresh_token_expires_in", &self.refresh_token_expires_in)
            .finish_non_exhaustive()
    }
}

/// The state of a desktop login handoff. The caller controls when polling stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopPickupPoll {
    Pending,
    Ready(OAuthTokenBundle),
    Declined,
    Expired,
}

/// Calls the credential endpoints of the Margen authentication service.
/// The transport must not replay requests on redirects to another origin.
pub struct AuthServiceClient<H> {
    http: H,
    base_url: String,
}

impl<H: HttpClient> AuthServiceClient<H> {
    /// Creates a client for a validated service address.
    pub fn new(http: H, base_url: impl Into<String>) -> Result<Self> {
        let base_url = base_url.into();
        validate_service_url(&base_url)?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
        })
    }

    /// Starts a login with a fresh, cryptographically random PKCE verifier from the caller.
    pub async fn start_desktop_login(&self, verifier: String) -> Result<DesktopHandoff> {
        #[derive(Deserialize)]
        struct Start {
            handoff_id: String,
            authorize_url: String,
            expires_in: u64,
        }

        if !(43..=128).contains(&verifier.len())
            || !verifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
        {
            return Err(service_error("invalid desktop handoff verifier"));
        }
        let response = self
            .post(
                "start",
                &serde_json::json!({
                    "client": "desktop",
                    "handoff_challenge": s256_challenge(&verifier),
                }),
                None,
            )
            .await?;
        let start: Start = parse_success(&response)?;
        if start.handoff_id.is_empty() || !is_secure_url(&start.authorize_url) {
            return Err(service_error("invalid desktop handoff response"));
        }
        Ok(DesktopHandoff {
            handoff_id: start.handoff_id,
            authorize_url: start.authorize_url,
            verifier,
            expires_in: start.expires_in,
        })
    }

    /// Attempts to collect the result of a desktop login.
    pub async fn poll_desktop_pickup(&self, handoff: &DesktopHandoff) -> Result<DesktopPickupPoll> {
        let response = self
            .post(
                "desktop/pickup",
                &serde_json::json!({
                    "handoff_id": handoff.handoff_id,
                    "handoff_verifier": handoff.verifier,
                }),
                None,
            )
            .await?;
        match response.status {
            202 => Ok(DesktopPickupPoll::Pending),
            200 => parse_tokens(&response).map(DesktopPickupPoll::Ready),
            403 => Ok(DesktopPickupPoll::Declined),
            410 => Ok(DesktopPickupPoll::Expired),
            _ => Err(service_error("desktop pickup failed")),
        }
    }

    /// Exchanges a desktop refresh token for the newest credentials.
    pub async fn refresh_desktop_tokens(&self, refresh_token: &Token) -> Result<OAuthTokenBundle> {
        let response = self
            .post(
                "desktop/refresh",
                &serde_json::json!({ "refresh_token": refresh_token.expose() }),
                None,
            )
            .await?;
        if response.status == 401 {
            return Err(GithubError::Unauthorized {
                message: "the authentication service rejected the refresh token".to_owned(),
            });
        }
        parse_tokens(&response)
    }

    /// Revokes a desktop authorization at the service.
    pub async fn revoke_desktop_grant(&self, access_token: &Token) -> Result<()> {
        let response = self
            .post("desktop/revoke", &serde_json::json!({}), Some(access_token))
            .await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(service_error("desktop grant revocation failed"))
        }
    }

    async fn post(
        &self,
        endpoint: &str,
        body: &impl Serialize,
        authorization: Option<&Token>,
    ) -> Result<HttpResponse> {
        let body =
            serde_json::to_vec(body).map_err(|_| service_error("invalid service request"))?;
        let mut headers = vec![
            ("Accept".to_owned(), "application/json".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ];
        if let Some(token) = authorization {
            headers.push((
                "Authorization".to_owned(),
                format!("Bearer {}", token.expose()),
            ));
        }
        self.http
            .request(HttpRequest {
                method: Method::Post,
                url: format!("{}/api/auth/{endpoint}", self.base_url),
                headers,
                body: Some(body),
            })
            .await
            .map_err(|_| service_error("the service could not be reached"))
    }
}

fn service_error(message: &'static str) -> GithubError {
    GithubError::AuthService(message.to_owned())
}

fn parse_success<T: DeserializeOwned>(response: &HttpResponse) -> Result<T> {
    if !(200..300).contains(&response.status) {
        return Err(service_error("the service rejected the request"));
    }
    serde_json::from_slice(&response.body).map_err(|_| service_error("invalid service response"))
}

fn parse_tokens(response: &HttpResponse) -> Result<OAuthTokenBundle> {
    #[derive(Deserialize)]
    struct Bundle {
        access_token: String,
        refresh_token: Option<String>,
        expires_in: Option<u64>,
        refresh_token_expires_in: Option<u64>,
        scopes: Option<Vec<String>>,
        scope: Option<String>,
        user: Option<User>,
    }

    let bundle: Bundle = parse_success(response)?;
    if bundle.access_token.is_empty() {
        return Err(service_error("service response omitted the access token"));
    }
    Ok(OAuthTokenBundle {
        access_token: Token::new(bundle.access_token),
        refresh_token: bundle
            .refresh_token
            .filter(|token| !token.is_empty())
            .map(Token::new),
        expires_in: bundle.expires_in,
        refresh_token_expires_in: bundle.refresh_token_expires_in,
        scopes: bundle
            .scopes
            .unwrap_or_else(|| parse_scopes(bundle.scope.as_deref())),
        user: bundle.user,
    })
}
