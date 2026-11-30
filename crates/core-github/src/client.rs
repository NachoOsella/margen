use std::fmt;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::account::{RepoInfo, User};
use crate::error::{GithubError, Result, from_response};
use crate::git::{
    Batch, BatchOutcome, Blob, BlobWrite, CommitInfo, CreatedObject, GitObject, GitRef,
    InitialCommit, NewCommit, NewTree, NewTreeEntry, Tree,
};
use crate::http::{HttpClient, HttpRequest, HttpResponse, Method};
use crate::rate_limit::RateLimit;
use crate::repo::{Repo, validate_ref_part};
use crate::token::Token;
use crate::url::encode_path;

const API_URL: &str = "https://api.github.com";
const USER_AGENT: &str = "margen";
const API_VERSION: &str = "2022-11-28";

/// The answer to a branch poll.
///
/// A `304 Not Modified` does not count toward the primary rate limit, so the caller keeps polling
/// with the ETag it got back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefResponse {
    /// The ref, or `None` when GitHub answered `304 Not Modified`.
    pub git_ref: Option<GitRef>,
    /// The ETag to send as `If-None-Match` on the next poll, when GitHub sent one.
    pub etag: Option<String>,
}

impl RefResponse {
    /// Whether GitHub answered `304 Not Modified`.
    pub fn not_modified(&self) -> bool {
        self.git_ref.is_none()
    }
}

/// A GitHub REST client for one token.
///
/// The token and transport are fixed per client and never logged: [`Debug`] redacts both the
/// token and the transport. Every call records the rate limit headers it saw, available through
/// [`GithubClient::last_rate_limit`].
pub struct GithubClient<H> {
    http: H,
    token: Token,
    base_url: String,
    rate_limit: Mutex<Option<RateLimit>>,
}

impl<H> fmt::Debug for GithubClient<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl<H: HttpClient> GithubClient<H> {
    /// A client for `api.github.com`.
    pub fn new(http: H, token: Token) -> Self {
        Self::with_base_url(http, token, API_URL)
    }

    /// A client for another API host, such as a GitHub Enterprise instance or a test server.
    pub fn with_base_url(http: H, token: Token, base_url: impl Into<String>) -> Self {
        Self {
            http,
            token,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            rate_limit: Mutex::new(None),
        }
    }

    /// The API root the client sends to.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The rate limit headers of the last response this client received.
    pub fn last_rate_limit(&self) -> Option<RateLimit> {
        *self
            .rate_limit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The authenticated user, for the setup wizard and the account label.
    pub async fn user(&self) -> Result<User> {
        let request = self.api_request(Method::Get, self.root_url("user"), None);
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// A repository and the token's permissions on it.
    pub async fn repo(&self, repo: &Repo) -> Result<RepoInfo> {
        let request = self.api_request(Method::Get, self.repo_url(repo, ""), None);
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// Polls a branch.
    ///
    /// Pass the previous [`RefResponse::etag`] to get a `304` instead of a body when the branch
    /// has not moved. The ref is read from `refs/heads/{branch}`; the prefix may be included in
    /// `branch`.
    pub async fn get_ref(
        &self,
        repo: &Repo,
        branch: &str,
        etag: Option<&str>,
    ) -> Result<RefResponse> {
        let branch = validate_ref_part(branch)?;
        let url = self.repo_url(repo, &format!("git/ref/heads/{}", encode_path(branch)));
        let mut request = self.api_request(Method::Get, url, None);
        if let Some(etag) = etag {
            request
                .headers
                .push(("If-None-Match".to_owned(), etag.to_owned()));
        }
        let response = self.send(request).await?;
        let response_etag = response.header("etag").map(str::to_owned);
        if response.status == 304 {
            return Ok(RefResponse {
                git_ref: None,
                // A 304 usually repeats the tag, but the request's tag still names this version
                // when it does not.
                etag: response_etag.or_else(|| etag.map(str::to_owned)),
            });
        }
        let git_ref = parse_success(&response)?;
        Ok(RefResponse {
            git_ref: Some(git_ref),
            // A 200 without an ETag means the next poll must send none.
            etag: response_etag,
        })
    }

    /// Reads a commit, including its root tree SHA and parents.
    pub async fn get_commit(&self, repo: &Repo, sha: &str) -> Result<CommitInfo> {
        let request = self.api_request(
            Method::Get,
            self.repo_url(repo, &format!("git/commits/{sha}")),
            None,
        );
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// Reads a tree recursively.
    ///
    /// GitHub caps a large listing and sets [`Tree::truncated`]. Walk the subtrees with
    /// [`GithubClient::get_tree_shallow`] when that happens.
    pub async fn get_tree(&self, repo: &Repo, sha: &str) -> Result<Tree> {
        self.read_tree(repo, sha, true).await
    }

    /// Reads one tree's direct entries, without descending into subtrees.
    ///
    /// This is how a caller walks a truncated recursive listing: the entries typed `tree` carry
    /// the SHA to pass back here.
    pub async fn get_tree_shallow(&self, repo: &Repo, sha: &str) -> Result<Tree> {
        self.read_tree(repo, sha, false).await
    }

    async fn read_tree(&self, repo: &Repo, sha: &str, recursive: bool) -> Result<Tree> {
        let path = if recursive {
            format!("git/trees/{sha}?recursive=1")
        } else {
            format!("git/trees/{sha}")
        };
        let request = self.api_request(Method::Get, self.repo_url(repo, &path), None);
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// Reads and base64-decodes a blob.
    pub async fn get_blob(&self, repo: &Repo, sha: &str) -> Result<Blob> {
        let request = self.api_request(
            Method::Get,
            self.repo_url(repo, &format!("git/blobs/{sha}")),
            None,
        );
        let response = self.send(request).await?;
        let blob: BlobBody = parse_success(&response)?;
        let content = decode_base64(&blob.content)?;
        Ok(Blob {
            sha: blob.sha,
            content,
        })
    }

    /// Creates a blob and returns its SHA.
    ///
    /// The content is always sent as base64 so binary attachments survive unchanged.
    pub async fn create_blob(&self, repo: &Repo, content: &[u8]) -> Result<String> {
        #[derive(Serialize)]
        struct Body<'a> {
            content: String,
            encoding: &'a str,
        }

        let body = serde_json::to_vec(&Body {
            content: STANDARD.encode(content),
            encoding: "base64",
        })
        .map_err(GithubError::Json)?;
        let request = self.api_request(Method::Post, self.repo_url(repo, "git/blobs"), Some(body));
        let response = self.send(request).await?;
        let created: CreatedObject = parse_success(&response)?;
        Ok(created.sha)
    }

    /// Creates a tree and returns its SHA.
    pub async fn create_tree(&self, repo: &Repo, tree: &NewTree) -> Result<String> {
        let body = serde_json::to_vec(tree).map_err(GithubError::Json)?;
        let request = self.api_request(Method::Post, self.repo_url(repo, "git/trees"), Some(body));
        let response = self.send(request).await?;
        let created: CreatedObject = parse_success(&response)?;
        Ok(created.sha)
    }

    /// Creates a commit and returns its SHA.
    pub async fn create_commit(&self, repo: &Repo, commit: &NewCommit) -> Result<String> {
        let body = serde_json::to_vec(commit).map_err(GithubError::Json)?;
        let request =
            self.api_request(Method::Post, self.repo_url(repo, "git/commits"), Some(body));
        let response = self.send(request).await?;
        let created: CreatedObject = parse_success(&response)?;
        Ok(created.sha)
    }

    /// Moves a branch with a non-forced ref update.
    ///
    /// Forcing is not offered: a force update would discard commits another device pushed. When
    /// the branch moved, GitHub answers `422` and this returns
    /// [`GithubError::NotFastForward`], so the caller reconciles and commits again.
    pub async fn update_ref(&self, repo: &Repo, branch: &str, commit: &str) -> Result<GitRef> {
        #[derive(Serialize)]
        struct Body<'a> {
            sha: &'a str,
            force: bool,
        }

        let branch = validate_ref_part(branch)?;
        let body = serde_json::to_vec(&Body {
            sha: commit,
            force: false,
        })
        .map_err(GithubError::Json)?;
        let request = self.api_request(
            Method::Patch,
            self.repo_url(repo, &format!("git/refs/heads/{}", encode_path(branch))),
            Some(body),
        );
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// Seeds an empty repository through the Contents API.
    ///
    /// GitHub refuses to create a ref in a repository without commits. Writing one file with
    /// `PUT /repos/{owner}/{repo}/contents/{path}` creates the first commit on the repository's
    /// default branch, and that branch then accepts batch commits like any other.
    ///
    /// `path` is the file to create, such as `.app/.keep`; its content is empty and `message` is
    /// the commit message. The response's commit SHA is the parent of the first batch.
    pub async fn initialize_empty_repo(
        &self,
        repo: &Repo,
        path: &str,
        message: &str,
    ) -> Result<InitialCommit> {
        #[derive(Serialize)]
        struct Body<'a> {
            message: &'a str,
            content: String,
        }

        #[derive(serde::Deserialize)]
        struct Created {
            commit: CreatedCommit,
        }

        #[derive(serde::Deserialize)]
        struct CreatedCommit {
            sha: String,
            tree: GitObject,
        }

        let body = serde_json::to_vec(&Body {
            message,
            content: STANDARD.encode(b""),
        })
        .map_err(GithubError::Json)?;
        let url = self.repo_url(repo, &format!("contents/{}", encode_path(path)));
        let request = self.api_request(Method::Put, url, Some(body));
        let response = self.send(request).await?;
        let created: Created = parse_success(&response)?;
        Ok(InitialCommit {
            commit: created.commit.sha,
            tree: created.commit.tree.sha,
        })
    }

    /// Commits a batch of changes in one commit: blobs, tree, commit, then the ref.
    ///
    /// The parent commit's tree becomes `base_tree`, deletions arrive as `sha: null` entries, and
    /// the branch moves with a non-forced update. The batch is only accepted once the ref call
    /// succeeds; [`BatchOutcome::git_ref`] is the proof of that, and [`BatchOutcome::blobs`]
    /// feeds the sync state.
    pub async fn commit_batch(&self, repo: &Repo, batch: &Batch) -> Result<BatchOutcome> {
        let base_tree = self.get_commit(repo, &batch.parent).await?.tree.sha;

        let mut entries = Vec::with_capacity(batch.changes.len());
        let mut blobs = Vec::new();
        for change in &batch.changes {
            match change {
                crate::git::FileChange::Write { path, content } => {
                    let sha = self.create_blob(repo, content).await?;
                    blobs.push(BlobWrite {
                        path: path.clone(),
                        sha: sha.clone(),
                    });
                    entries.push(NewTreeEntry::file(path.clone(), sha));
                }
                crate::git::FileChange::Delete { path } => {
                    entries.push(NewTreeEntry::delete(path.clone()));
                }
            }
        }

        let tree = self
            .create_tree(
                repo,
                &NewTree {
                    base_tree: Some(base_tree),
                    tree: entries,
                },
            )
            .await?;
        let commit = self
            .create_commit(
                repo,
                &NewCommit {
                    message: batch.message.clone(),
                    tree: tree.clone(),
                    parents: vec![batch.parent.clone()],
                },
            )
            .await?;
        let git_ref = self.update_ref(repo, &batch.branch, &commit).await?;

        Ok(BatchOutcome {
            commit,
            tree,
            blobs,
            git_ref,
        })
    }

    fn root_url(&self, path: &str) -> String {
        if path.is_empty() {
            self.base_url.clone()
        } else {
            format!("{}/{path}", self.base_url)
        }
    }

    fn repo_url(&self, repo: &Repo, path: &str) -> String {
        let owner = encode_path(repo.owner());
        let name = encode_path(repo.name());
        if path.is_empty() {
            self.root_url(&format!("repos/{owner}/{name}"))
        } else {
            self.root_url(&format!("repos/{owner}/{name}/{path}"))
        }
    }

    fn api_request(&self, method: Method, url: String, body: Option<Vec<u8>>) -> HttpRequest {
        let mut headers = vec![
            (
                "Accept".to_owned(),
                "application/vnd.github+json".to_owned(),
            ),
            ("X-GitHub-Api-Version".to_owned(), API_VERSION.to_owned()),
            ("User-Agent".to_owned(), USER_AGENT.to_owned()),
            (
                "Authorization".to_owned(),
                format!("Bearer {}", self.token.expose()),
            ),
        ];
        if body.is_some() {
            headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
        }
        HttpRequest {
            method,
            url,
            headers,
            body,
        }
    }

    async fn send(&self, request: HttpRequest) -> Result<HttpResponse> {
        let response = self
            .http
            .request(request)
            .await
            .map_err(GithubError::Transport)?;
        if let Some(rate_limit) = RateLimit::from_headers(&response.headers) {
            *self
                .rate_limit
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(rate_limit);
        }
        Ok(response)
    }
}

#[derive(serde::Deserialize)]
struct BlobBody {
    sha: String,
    content: String,
}

fn parse_success<T: DeserializeOwned>(response: &HttpResponse) -> Result<T> {
    if !(200..300).contains(&response.status) {
        return Err(from_response(response));
    }
    serde_json::from_slice(&response.body).map_err(GithubError::Json)
}

/// Git writes blob base64 with a newline every 60 characters; the engine decodes a continuous
/// stream, so whitespace is dropped first.
fn decode_base64(content: &str) -> Result<Vec<u8>> {
    let compact: String = content
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    STANDARD
        .decode(compact.as_bytes())
        .map_err(GithubError::Base64)
}
