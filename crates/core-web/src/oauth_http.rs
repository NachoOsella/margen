//! Same-origin cookie transport for web login and the bound GitHub vault.

use std::fmt;

use core_github::{HttpClient, HttpRequest, HttpResponse, Method, Repo, TransportError};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const REQUEST_HEADER: &str = "X-Margen-Request";
const GITHUB_REPOS_PREFIX: &str = "https://api.github.com/repos/";

/// Routes GitHub repository requests through the vault service without bearer credentials.
pub struct ServiceHttp<H> {
    http: H,
    service_origin: String,
}

impl<H> ServiceHttp<H> {
    /// Pass an empty origin for relative service URLs.
    pub fn new(http: H, service_origin: impl Into<String>) -> Self {
        Self {
            http,
            service_origin: service_origin.into(),
        }
    }
}

impl<H: HttpClient> HttpClient for ServiceHttp<H> {
    async fn request(&self, mut request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let suffix = repo_suffix(&request.url).ok_or_else(|| {
            TransportError::new("the vault service requires a GitHub repository URL")
        })?;
        let origin = service_origin(&self.service_origin)
            .ok_or_else(|| TransportError::new("the vault service origin is invalid"))?;
        request.url = format!("{origin}/api/github/vault/repos/{suffix}");
        request.headers.retain(|(name, _)| {
            !name.eq_ignore_ascii_case("Authorization")
                && !name.eq_ignore_ascii_case(REQUEST_HEADER)
        });
        mark_write(&mut request);
        self.http
            .request(request)
            .await
            .map_err(|_| TransportError::new("the vault service request failed"))
    }
}

fn repo_suffix(url: &str) -> Option<&str> {
    let suffix = url.strip_prefix(GITHUB_REPOS_PREFIX)?;
    if suffix
        .bytes()
        .any(|b| b.is_ascii_control() || matches!(b, b'\\' | b'#' | b' '))
    {
        return None;
    }
    let path = suffix.split('?').next()?;
    let mut segments = path.split('/');
    Repo::new(segments.next()?, segments.next()?).ok()?;
    // Browsers normalize dot segments before fetch, including encoded dots.
    if path.split('/').any(|segment| {
        let dots = segment.to_ascii_lowercase().replace("%2e", ".");
        matches!(dots.as_str(), "." | "..")
    }) {
        return None;
    }
    Some(suffix)
}

fn service_origin(value: &str) -> Option<&str> {
    let value = value.trim_end_matches('/');
    if value.is_empty() {
        return Some("");
    }
    let authority = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))?;
    (!authority.is_empty()
        && authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']')))
    .then_some(value)
}

fn mark_write(request: &mut HttpRequest) {
    if request.method != Method::Get {
        request.headers.push((REQUEST_HEADER.into(), "1".into()));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAuthUser {
    pub id: u64,
    pub login: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAuthStatus {
    pub authenticated: bool,
    pub user: Option<WebAuthUser>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    #[serde(default)]
    pub expired: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebRepoItem {
    pub full_name: String,
    pub name: String,
    pub private: bool,
    pub archived: bool,
    pub disabled: bool,
    pub default_branch: String,
    pub can_push: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebRepoList {
    pub repos: Vec<WebRepoItem>,
    #[serde(default)]
    pub skipped_public: usize,
    #[serde(default)]
    pub skipped_archived: usize,
    #[serde(default)]
    pub org_restricted: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartLoginResponse {
    pub authorize_url: String,
}

impl fmt::Debug for StartLoginResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartLoginResponse").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebAuthError {
    SessionExpired,
    OrgRestricted,
    RepoAlreadyExists,
    Forbidden,
    Network,
    Protocol,
}

impl fmt::Display for WebAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SessionExpired => "the GitHub session expired",
            Self::OrgRestricted => "the organization restricts GitHub OAuth access",
            Self::RepoAlreadyExists => "a repository already uses that name",
            Self::Forbidden => "the GitHub service denied access",
            Self::Network => "the GitHub service could not be reached",
            Self::Protocol => "the GitHub service returned an unexpected response",
        })
    }
}

impl std::error::Error for WebAuthError {}

/// Browser session and repository picker API. Credentials are carried only by the transport.
pub struct WebAuthClient<H> {
    http: H,
    service_origin: String,
}

impl<H: HttpClient> WebAuthClient<H> {
    /// Pass an empty origin for relative service URLs.
    pub fn new(http: H, service_origin: impl Into<String>) -> Self {
        Self {
            http,
            service_origin: service_origin.into(),
        }
    }

    pub async fn get_session(&self) -> Result<WebAuthStatus, WebAuthError> {
        decode(&self.request("/api/session", None).await?)
    }

    pub async fn start_login(&self, return_to: &str) -> Result<StartLoginResponse, WebAuthError> {
        let body = json!({"client": "web", "return_to": return_to});
        decode(&self.request("/api/auth/start", Some(body)).await?)
    }

    pub async fn list_private_repos(&self, max_pages: usize) -> Result<WebRepoList, WebAuthError> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Page {
            List(Vec<WebRepoItem>),
            WithCounts(WebRepoList),
        }

        let mut result = WebRepoList::default();
        for page in 1..=max_pages {
            let path = format!("/api/github/repos?page={page}&per_page=100");
            let response = self.request(&path, None).await?;
            let repos = match decode(&response)? {
                Page::List(repos) => repos,
                Page::WithCounts(page) => {
                    result.org_restricted |= page.org_restricted;
                    result.skipped_archived += page.skipped_archived;
                    result.skipped_public += page.skipped_public;
                    page.repos
                }
            };
            for repo in repos {
                if !repo.private {
                    result.skipped_public += 1;
                } else if repo.archived || repo.disabled {
                    result.skipped_archived += 1;
                } else {
                    result.repos.push(repo);
                }
            }
            // Use only the relation, never the supplied URL, to keep requests same-origin.
            if !response.headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("Link")
                    && value.split(',').any(|link| {
                        link.split_once('>').is_some_and(|(_, params)| {
                            params.split(';').any(|param| {
                                param.trim().strip_prefix("rel=").is_some_and(|rel| {
                                    rel.trim_matches('"')
                                        .split_ascii_whitespace()
                                        .any(|r| r == "next")
                                })
                            })
                        })
                    })
            }) {
                break;
            }
        }
        Ok(result)
    }

    pub async fn create_private_repo(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<WebRepoItem, WebAuthError> {
        let body = json!({"name": name, "description": description});
        let repo: WebRepoItem = decode(&self.request("/api/github/repos", Some(body)).await?)?;
        if !repo.private {
            return Err(WebAuthError::Protocol);
        }
        Ok(repo)
    }

    pub async fn bind_target(&self, repo: &Repo, branch: &str) -> Result<(), WebAuthError> {
        let body = json!({"repo": repo.slug(), "branch": branch});
        self.request("/api/session/target", Some(body)).await?;
        Ok(())
    }

    pub async fn logout(&self, revoke_github: bool) -> Result<(), WebAuthError> {
        let body = json!({"revoke_github": revoke_github});
        self.request("/api/session/logout", Some(body)).await?;
        Ok(())
    }

    async fn request(&self, path: &str, body: Option<Value>) -> Result<HttpResponse, WebAuthError> {
        let origin = service_origin(&self.service_origin).ok_or(WebAuthError::Protocol)?;
        let mut request = HttpRequest {
            method: if body.is_some() {
                Method::Post
            } else {
                Method::Get
            },
            url: format!("{origin}{path}"),
            headers: vec![("Accept".into(), "application/json".into())],
            body: body.map(|json| json.to_string().into_bytes()),
        };
        if request.body.is_some() {
            request
                .headers
                .push(("Content-Type".into(), "application/json".into()));
        }
        mark_write(&mut request);
        let response = self
            .http
            .request(request)
            .await
            .map_err(|_| WebAuthError::Network)?;
        if (200..300).contains(&response.status) {
            return Ok(response);
        }
        let details: Value = serde_json::from_slice(&response.body).unwrap_or_default();
        let code = details
            .get("code")
            .or_else(|| details.get("error"))
            .and_then(Value::as_str);
        Err(match (response.status, code) {
            (401, _) => WebAuthError::SessionExpired,
            (403, Some("org_restricted")) => WebAuthError::OrgRestricted,
            (403, _) if response.header("X-GitHub-SSO").is_some() => WebAuthError::OrgRestricted,
            (403, _) => WebAuthError::Forbidden,
            (409 | 422, Some("repo_already_exists")) => WebAuthError::RepoAlreadyExists,
            _ => WebAuthError::Protocol,
        })
    }
}

fn decode<T: DeserializeOwned>(response: &HttpResponse) -> Result<T, WebAuthError> {
    serde_json::from_slice(&response.body).map_err(|_| WebAuthError::Protocol)
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::SameOriginFetchHttp;
