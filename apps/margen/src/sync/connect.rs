//! Connection checks that need GitHub: the pairing scope of the stored token, and creating the
//! branch a vault is about to sync to.
//!
//! Both calls run on a task thread. [`BranchError`] keeps the app's own outcomes (a branch that
//! already exists, a repository with no commits) separate from a remote message, so the panel
//! can name the first two in the active language and only pass the remote text through the
//! redaction step.

use core_github::{
    CreateRepoRequest, GithubClient, GithubError, HttpClient, PairingScopeReport, PrivateRepoList,
    Repo, RepoInfo, Token,
};

pub(super) async fn list_private_repos(
    http: impl HttpClient,
) -> core_github::Result<PrivateRepoList> {
    GithubClient::new(http, Token::new(""))
        .list_private_repos(20)
        .await
}

pub(super) async fn create_private_repo(
    http: impl HttpClient,
    request: &CreateRepoRequest,
) -> core_github::Result<RepoInfo> {
    GithubClient::new(http, Token::new(""))
        .create_private_repo(request)
        .await
}

pub(super) async fn verify_private_repo(
    http: impl HttpClient,
    slug: &str,
    branch: &str,
) -> core_github::Result<RepoInfo> {
    let repo = Repo::parse(slug)?;
    let client = GithubClient::new(http, Token::new(""));
    let info = client.repo(&repo).await?;
    if info.is_selectable_private() && (info.permissions.is_none() || info.can_push()) {
        match client.get_ref(&repo, branch, None).await {
            Ok(_) => {}
            Err(GithubError::EmptyRepository { .. }) if branch == info.default_branch => {}
            Err(error) => return Err(error),
        }
    }
    Ok(info)
}

/// Why a branch could not be created from the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchError {
    /// The branch exists, and the client never moves a ref while creating one.
    Exists,
    /// The repository has no commit to branch from.
    Empty,
    /// GitHub or the transport refused.
    Remote(String),
}

/// Checks whether this token may travel to Margen Web through a pairing QR code.
pub async fn check_scope<H: HttpClient>(
    http: H,
    token: Token,
    repo: &Repo,
) -> Result<PairingScopeReport, String> {
    GithubClient::new(http, token)
        .check_pairing_scope(repo)
        .await
        .map_err(|error| error.to_string())
}

/// Creates `branch` at the default branch's head.
///
/// The target is checked first so an existing branch is reported as [`BranchError::Exists`]
/// instead of a generic `422`. An empty repository has no commit to branch from, so the caller
/// runs a sync first, which seeds the default branch.
pub async fn create_branch<H: HttpClient>(
    http: H,
    token: Token,
    repo: &Repo,
    branch: &str,
) -> Result<String, BranchError> {
    let client = GithubClient::new(http, token);
    let info = client.repo(repo).await.map_err(remote)?;

    match client.get_ref(repo, branch, None).await {
        Ok(_) => return Err(BranchError::Exists),
        Err(GithubError::NotFound { .. }) => {}
        Err(GithubError::EmptyRepository { .. }) => return Err(BranchError::Empty),
        Err(error) => return Err(remote(error)),
    }

    let base = match client.get_ref(repo, &info.default_branch, None).await {
        Ok(answer) => answer
            .git_ref
            .map(|git_ref| git_ref.commit_sha().to_owned())
            .ok_or(BranchError::Empty)?,
        Err(GithubError::EmptyRepository { .. }) => return Err(BranchError::Empty),
        Err(error) => return Err(remote(error)),
    };

    match client.create_branch(repo, branch, &base).await {
        Ok(git_ref) => Ok(git_ref.name.trim_start_matches("refs/heads/").to_owned()),
        Err(GithubError::ReferenceExists { .. }) => Err(BranchError::Exists),
        Err(error) => Err(remote(error)),
    }
}

fn remote(error: GithubError) -> BranchError {
    BranchError::Remote(error.to_string())
}
