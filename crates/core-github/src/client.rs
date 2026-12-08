use std::fmt;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::account::{CreateRepoRequest, PrivateRepoList, RepoInfo, User};
use crate::error::{
    GithubError, Result, from_response, org_oauth_restricted, repo_name_conflict, ruleset_blocked,
};
use crate::git::{
    Batch, BatchOutcome, Blob, BlobWrite, CommitInfo, CreatedObject, GitObject, GitRef,
    InitialCommit, NewCommit, NewTree, NewTreeEntry, PathCommit, Tree,
};
use crate::http::{HttpClient, HttpRequest, HttpResponse, Method};
use crate::pairing::{PairingScopeReport, parse_scopes};
use crate::rate_limit::RateLimit;
use crate::repo::{Repo, validate_part, validate_path, validate_ref_part};
use crate::token::Token;
use crate::url::{encode_path, encode_query, http_origin};

const API_URL: &str = "https://api.github.com";
const USER_AGENT: &str = "margen";
const API_VERSION: &str = "2022-11-28";
/// The raw media type asks the Contents API for the file itself instead of base64 JSON.
const RAW_MEDIA_TYPE: &str = "application/vnd.github.raw+json";
/// GitHub caps a commits page at 100 entries.
const MAX_PER_PAGE: u32 = 100;
const MAX_REPO_PAGES: usize = 20;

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

    /// Lists active private repositories visible to the account, across at most `max_pages`
    /// pages (capped at 20). A page blocked by organization policy ends discovery without
    /// discarding the repositories already found.
    pub async fn list_private_repos(&self, max_pages: usize) -> Result<PrivateRepoList> {
        let mut url = self.root_url(&format!(
            "user/repos?affiliation=owner,collaborator,organization_member&sort=updated&per_page={MAX_PER_PAGE}"
        ));
        let mut list = PrivateRepoList::default();
        let pages = max_pages.min(MAX_REPO_PAGES);
        for page in 0..pages {
            let request = self.api_request(Method::Get, url.clone(), None);
            let response = self.send(request).await?;
            let restricted = org_oauth_restricted(&response);
            list.org_restricted |= restricted;
            if response.status == 403 && restricted {
                break;
            }
            for repo in parse_success::<Vec<RepoInfo>>(&response)? {
                if !repo.private {
                    list.skipped_public += 1;
                } else if !repo.is_selectable_private() {
                    list.skipped_archived += 1;
                } else {
                    list.repos.push(repo);
                }
            }
            if page + 1 == pages {
                break;
            }
            let Some(next) = next_page_link(&response) else {
                break;
            };
            url = same_origin_page(&self.base_url, &url, next).ok_or_else(|| GithubError::Api {
                status: response.status,
                message: "GitHub returned an unsafe repository pagination link".to_owned(),
            })?;
        }
        Ok(list)
    }

    /// Creates an uninitialized, private repository in the authenticated user's account.
    pub async fn create_private_repo(&self, req: &CreateRepoRequest) -> Result<RepoInfo> {
        #[derive(Serialize)]
        struct Body<'a> {
            name: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            description: Option<&'a str>,
            private: bool,
            auto_init: bool,
        }

        validate_part(&req.name, &req.name)?;
        let body = serde_json::to_vec(&Body {
            name: &req.name,
            description: req.description.as_deref(),
            private: true,
            auto_init: false,
        })
        .map_err(GithubError::Json)?;
        let request = self.api_request(Method::Post, self.root_url("user/repos"), Some(body));
        let response = self.send(request).await?;
        if repo_name_conflict(&response) {
            return Err(GithubError::RepoAlreadyExists(req.name.clone()));
        }
        parse_success(&response)
    }

    /// Checks whether this credential is safe to hand to Margen Web through a pairing QR code.
    ///
    /// The answer refuses a public repository, a token that cannot push, and a classic OAuth or
    /// personal access token, whose scopes reach beyond one repository. Only
    /// [`PairingScopeReport::SafeSingleRepo`] allows an automatic transfer; the caller asks the
    /// person for a confirmation or a fine-grained token otherwise.
    ///
    /// ```
    /// use core_github::{
    ///     GithubClient, HttpClient, HttpRequest, HttpResponse, Repo, Token, TransportError,
    /// };
    ///
    /// struct FineGrained;
    ///
    /// impl HttpClient for FineGrained {
    ///     async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
    ///         assert_eq!(request.url, "https://api.github.com/repos/margen/vault");
    ///         Ok(HttpResponse {
    ///             status: 200,
    ///             // A fine-grained token has permissions but no classic scopes.
    ///             headers: vec![("X-OAuth-Scopes".to_owned(), String::new())],
    ///             body: br#"{
    ///                 "name": "vault",
    ///                 "full_name": "margen/vault",
    ///                 "private": true,
    ///                 "default_branch": "main",
    ///                 "permissions": { "admin": false, "push": true, "pull": true }
    ///             }"#
    ///             .to_vec(),
    ///         })
    ///     }
    /// }
    ///
    /// let client = GithubClient::new(FineGrained, Token::new("github_pat_secret"));
    /// let repo = Repo::parse("margen/vault").expect("a repository");
    /// let report = pollster::block_on(client.check_pairing_scope(&repo)).expect("the scope reads");
    /// assert_eq!(report, core_github::PairingScopeReport::SafeSingleRepo);
    /// ```
    pub async fn check_pairing_scope(&self, repo: &Repo) -> Result<PairingScopeReport> {
        let request = self.api_request(Method::Get, self.repo_url(repo, ""), None);
        let response = self.send(request).await?;
        let scopes = parse_scopes(response.header("x-oauth-scopes"));
        let info: RepoInfo = parse_success(&response)?;
        Ok(PairingScopeReport::classify(scopes, &info))
    }

    /// Lists the commits that touched one path on a branch, newest first.
    ///
    /// `branch` may also be a commit SHA or a tag. `per_page` is the page size GitHub returns and
    /// is clamped to `1..=100`; GitHub orders commits newest first, so the first page is the most
    /// recent history. A path the branch never contained answers an empty list, while an unknown
    /// branch or repository is [`GithubError::NotFound`].
    ///
    /// ```
    /// use core_github::{
    ///     GithubClient, HttpClient, HttpRequest, HttpResponse, Repo, Token, TransportError,
    /// };
    ///
    /// struct OneCommit;
    ///
    /// impl HttpClient for OneCommit {
    ///     async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
    ///         // The page size is clamped, and the path is one query value.
    ///         assert_eq!(
    ///             request.url,
    ///             "https://api.github.com/repos/margen/vault/commits?sha=main&path=Notes%2FOne.md&per_page=100"
    ///         );
    ///         Ok(HttpResponse {
    ///             status: 200,
    ///             headers: Vec::new(),
    ///             body: br#"[{
    ///                 "sha": "commit-one",
    ///                 "commit": {
    ///                     "message": "write the note",
    ///                     "author": { "name": "Nacho", "date": "2026-11-29T10:00:00Z" }
    ///                 }
    ///             }]"#
    ///             .to_vec(),
    ///         })
    ///     }
    /// }
    ///
    /// let client = GithubClient::new(OneCommit, Token::new("ghp_secret"));
    /// let repo = Repo::parse("margen/vault").expect("a repository");
    /// let history = pollster::block_on(client.list_path_commits(&repo, "main", "Notes/One.md", 500))
    ///     .expect("the history reads");
    /// assert_eq!(history.len(), 1);
    /// assert_eq!(history[0].message, "write the note");
    /// assert_eq!(history[0].author_name.as_deref(), Some("Nacho"));
    /// ```
    pub async fn list_path_commits(
        &self,
        repo: &Repo,
        branch: &str,
        path: &str,
        per_page: u32,
    ) -> Result<Vec<PathCommit>> {
        let branch = validate_ref_part(branch)?;
        let path = validate_path(path)?;
        let per_page = per_page.clamp(1, MAX_PER_PAGE);
        let url = self.repo_url(
            repo,
            &format!(
                "commits?sha={}&path={}&per_page={per_page}",
                encode_query(branch),
                encode_query(path)
            ),
        );
        let request = self.api_request(Method::Get, url, None);
        let response = self.send(request).await?;
        parse_success(&response)
    }

    /// Reads a file's raw bytes at a branch, tag or commit SHA.
    ///
    /// The Contents API answers with the raw media type, so the bytes arrive exactly as Git
    /// stores them and a file above the 1 MB JSON limit is still readable. A path that does not
    /// exist at that ref is [`GithubError::NotFound`]; the default branch is never substituted.
    ///
    /// ```
    /// use core_github::{
    ///     GithubClient, HttpClient, HttpRequest, HttpResponse, Repo, Token, TransportError,
    /// };
    ///
    /// struct OneFile;
    ///
    /// impl HttpClient for OneFile {
    ///     async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
    ///         assert_eq!(
    ///             request.url,
    ///             "https://api.github.com/repos/margen/vault/contents/Notes/One.md?ref=commit-one"
    ///         );
    ///         Ok(HttpResponse {
    ///             status: 200,
    ///             headers: Vec::new(),
    ///             body: b"# One\n".to_vec(),
    ///         })
    ///     }
    /// }
    ///
    /// let client = GithubClient::new(OneFile, Token::new("ghp_secret"));
    /// let repo = Repo::parse("margen/vault").expect("a repository");
    /// let was = pollster::block_on(client.get_file_at_ref(&repo, "Notes/One.md", "commit-one"))
    ///     .expect("the note reads at that commit");
    /// assert_eq!(was, b"# One\n");
    /// ```
    pub async fn get_file_at_ref(
        &self,
        repo: &Repo,
        path: &str,
        reference: &str,
    ) -> Result<Vec<u8>> {
        let path = validate_path(path)?;
        let reference = validate_ref_part(reference)?;
        let url = self.repo_url(
            repo,
            &format!(
                "contents/{}?ref={}",
                encode_path(path),
                encode_query(reference)
            ),
        );
        let mut request = self.api_request(Method::Get, url, None);
        set_accept(&mut request, RAW_MEDIA_TYPE);
        let response = self.send(request).await?;
        if !(200..300).contains(&response.status) {
            return Err(from_response(&response));
        }
        Ok(response.body)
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
    /// [`GithubError::NotFastForward`], so the caller reconciles and commits again. A ruleset
    /// or branch protection rejection instead returns [`GithubError::RulesetBlocked`].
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
        if ruleset_blocked(&response) {
            return Err(GithubError::RulesetBlocked);
        }
        parse_success(&response)
    }

    /// Creates a branch at an existing commit.
    ///
    /// `branch` may include the `refs/heads/` prefix and is validated like every other ref. A
    /// branch that already exists answers [`GithubError::ReferenceExists`] (`422`): this call
    /// never moves a ref, so the caller reuses it or picks another name. An invalid ref name from
    /// GitHub is [`GithubError::Unprocessable`].
    ///
    /// ```
    /// use core_github::{
    ///     GithubClient, HttpClient, HttpRequest, HttpResponse, Repo, Token, TransportError,
    /// };
    ///
    /// struct Created;
    ///
    /// impl HttpClient for Created {
    ///     async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
    ///         assert_eq!(request.url, "https://api.github.com/repos/margen/vault/git/refs");
    ///         assert_eq!(
    ///             request.body.as_deref(),
    ///             Some(br#"{"ref":"refs/heads/history","sha":"base-sha"}"#.as_slice())
    ///         );
    ///         Ok(HttpResponse {
    ///             status: 201,
    ///             headers: Vec::new(),
    ///             body: br#"{
    ///                 "ref": "refs/heads/history",
    ///                 "object": { "sha": "base-sha", "type": "commit" }
    ///             }"#
    ///             .to_vec(),
    ///         })
    ///     }
    /// }
    ///
    /// let client = GithubClient::new(Created, Token::new("ghp_secret"));
    /// let repo = Repo::parse("margen/vault").expect("a repository");
    /// let git_ref = pollster::block_on(client.create_branch(&repo, "refs/heads/history", "base-sha"))
    ///     .expect("the branch is created");
    /// assert_eq!(git_ref.name, "refs/heads/history");
    /// assert_eq!(git_ref.commit_sha(), "base-sha");
    /// ```
    pub async fn create_branch(&self, repo: &Repo, branch: &str, base: &str) -> Result<GitRef> {
        #[derive(Serialize)]
        struct Body<'a> {
            #[serde(rename = "ref")]
            name: String,
            sha: &'a str,
        }

        let branch = validate_ref_part(branch)?;
        let body = serde_json::to_vec(&Body {
            name: format!("refs/heads/{branch}"),
            sha: base,
        })
        .map_err(GithubError::Json)?;
        let request = self.api_request(Method::Post, self.repo_url(repo, "git/refs"), Some(body));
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
        self.commit_batch_with_progress(repo, batch, |_, _| {})
            .await
    }

    /// Reports completed and total blob writes, once initially and after each blob.
    ///
    /// All blobs being written is not proof the batch was accepted. The tree, commit and ref
    /// still need to be written before this returns successfully.
    pub async fn commit_batch_with_progress(
        &self,
        repo: &Repo,
        batch: &Batch,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<BatchOutcome> {
        let total = batch
            .changes
            .iter()
            .filter(|change| matches!(change, crate::git::FileChange::Write { .. }))
            .count();
        progress(0, total);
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
                    progress(blobs.len(), total);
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

fn next_page_link(response: &HttpResponse) -> Option<&str> {
    response
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("link"))
        .flat_map(|(_, value)| split_link(value, ','))
        .find_map(|link| {
            let (target, params) = link.trim().strip_prefix('<')?.split_once('>')?;
            let is_next = split_link(params, ';').any(|param| {
                let Some((name, rel)) = param.trim().split_once('=') else {
                    return false;
                };
                let rel = rel.trim();
                let rel = rel
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .unwrap_or(rel);
                name.trim().eq_ignore_ascii_case("rel")
                    && rel
                        .split_ascii_whitespace()
                        .any(|value| value.eq_ignore_ascii_case("next"))
            });
            is_next.then_some(target)
        })
}

fn split_link(value: &str, delimiter: char) -> impl Iterator<Item = &str> {
    let (mut target, mut quoted, mut escaped) = (false, false, false);
    value.split(move |c| {
        if target {
            target = c != '>';
        } else if escaped {
            escaped = false;
        } else if quoted {
            escaped = c == '\\';
            quoted = c != '"';
        } else if c == '"' {
            quoted = true;
        } else if c == '<' {
            target = true;
        } else if c == delimiter {
            return true;
        }
        false
    })
}

fn same_origin_page(base: &str, current: &str, next: &str) -> Option<String> {
    let (scheme, host, port, end) = http_origin(base)?;
    let url = if next.starts_with('/') && !next.starts_with("//") {
        format!("{}{next}", &base[..end])
    } else if next.starts_with('?') {
        let path = current.split_once('?').map_or(current, |(path, _)| path);
        format!("{path}{next}")
    } else {
        next.to_owned()
    };
    let (next_scheme, next_host, next_port, _) = http_origin(&url)?;
    (scheme.eq_ignore_ascii_case(next_scheme)
        && host.eq_ignore_ascii_case(next_host)
        && port == next_port)
        .then_some(url)
}

#[derive(serde::Deserialize)]
struct BlobBody {
    sha: String,
    content: String,
}

/// Replaces the default `Accept` value for the calls that ask for a raw body.
fn set_accept(request: &mut HttpRequest, media_type: &str) {
    match request
        .headers
        .iter_mut()
        .find(|(name, _)| name.eq_ignore_ascii_case("accept"))
    {
        Some((_, value)) => *value = media_type.to_owned(),
        None => request
            .headers
            .push(("Accept".to_owned(), media_type.to_owned())),
    }
}

fn parse_success<T: DeserializeOwned>(response: &HttpResponse) -> Result<T> {
    if !(200..300).contains(&response.status) {
        return Err(from_response(response));
    }
    serde_json::from_slice(&response.body)
        .map_err(|_| GithubError::Json(serde::de::Error::custom("invalid GitHub response body")))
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
