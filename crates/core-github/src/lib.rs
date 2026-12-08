//! A GitHub REST client for the Git Data API, with no transport of its own.
//!
//! The crate does one job: turn Margen's vault operations into GitHub API calls and typed
//! answers. It sends requests through [`HttpClient`], an async trait the caller implements, so
//! the same sync code runs against `reqwest` on desktop and the browser's `fetch` on Margen Web.
//! Nothing here logs, prints or embeds a credential: [`Token`]'s `Debug` and `Display`, the
//! request's `Debug` and [`DeviceCode`]'s `Debug` redact what must stay secret, and request
//! bodies and remote error text are never formatted into errors.
//!
//! ```
//! use core_github::{Repo, Token};
//!
//! let repo = Repo::parse("margen/vault").expect("an owner and a name");
//! assert_eq!(repo.slug(), "margen/vault");
//! assert_eq!(format!("{:?}", Token::new("ghp_secret")), "Token(<redacted>)");
//! ```
//!
//! # Batch commits
//!
//! [`GithubClient::commit_batch`] performs the sequence the sync guide describes: create a blob
//! per written file, create the tree against the parent's tree (deletions are `sha: null`
//! entries), create the commit, then move the branch with a **non-forced** ref update. The batch
//! is accepted only when the ref call succeeds, which is what [`BatchOutcome::git_ref`] reports.
//! A branch that moved in the meantime gets [`GithubError::NotFastForward`]: re-read the ref,
//! reconcile, and build a new batch on the fetched head.
//!
//! A repository with no commits has no branch to move, and GitHub refuses to create one through
//! the Git Data API. [`GithubClient::initialize_empty_repo`] writes `.app/.keep` through the
//! Contents API instead, which creates the first commit on the default branch. Git Data calls on
//! an uninitialized repository answer [`GithubError::EmptyRepository`].
//!
//! # Walking trees
//!
//! [`GithubClient::get_tree`] lists a tree recursively. GitHub caps a large listing and sets
//! [`Tree::truncated`]; [`GithubClient::get_tree_shallow`] reads one level so the caller can walk
//! the subtrees it still needs.
//!
//! # Note history
//!
//! [`GithubClient::list_path_commits`] lists the commits that touched one note, newest first, and
//! [`GithubClient::get_file_at_ref`] reads the note's bytes at any of those commits, so the app can
//! diff a version and restore it through a normal batch commit. Both send their branch, ref and
//! path as encoded query values, so a note named `Notas #1.md` names itself and not a fragment.
//!
//! # Creating a branch
//!
//! [`GithubClient::create_branch`] creates `refs/heads/{branch}` at a commit the caller already
//! read. A branch that exists is [`GithubError::ReferenceExists`], never a moved ref.
//!
//! # Pairing a browser
//!
//! Margen Web receives its credential through a pairing QR code, so the desktop verifies the
//! token before exporting it. [`GithubClient::check_pairing_scope`] reads the `X-OAuth-Scopes`
//! header and the repository permissions: only [`PairingScopeReport::SafeSingleRepo`], a
//! fine-grained token that can push to a private repository, is safe to transfer. A token from
//! the device flow carries classic scopes such as `repo`, which reach every private repository
//! the account can see, and is reported as [`PairingScopeReport::BroadClassicScopes`].
//!
//! [`PairingPayload`] builds the link that carries a safe credential: `token`, `repo` and
//! `branch` are percent-encoded into the URL fragment, which a browser keeps to itself.
//! [`QrMatrix`] turns that link into modules the desktop paints as a QR code, and
//! [`PairingPayload::parse_fragment`] reads the link back on Margen Web.
//!
//! # Polling a branch
//!
//! [`GithubClient::get_ref`] takes the ETag from the previous answer. GitHub replies
//! `304 Not Modified` with no body when the branch has not moved, and that answer does not count
//! toward the primary rate limit. [`GithubClient::last_rate_limit`] exposes the parsed
//! [`RateLimit`] of the last response so the caller can back off.
//!
//! # Sign-in
//!
//! [`DeviceFlow`] requests a device code and polls it for an access token, mapping
//! `authorization_pending`, `slow_down`, `expired_token` and `access_denied` to [`TokenPoll`].
//! The caller owns the timer and the UI. A fine-grained token can also be passed straight to
//! [`GithubClient::new`]. [`AuthServiceClient`] starts a desktop browser sign-in and collects
//! the credential through a PKCE-protected handoff.
//!
//! [`GithubClient::list_private_repos`] reads active private repositories without writing to
//! them. [`GithubClient::create_private_repo`] creates an empty private repository on request.
//!
//! # Transport
//!
//! Native builds enable the `reqwest` feature for `ReqwestHttp`, which uses rustls and no
//! OpenSSL. The wasm build enables `fetch` for `FetchHttp`, which sends the same requests through
//! the browser. Only the transport is feature-gated, not the API.

mod account;
mod client;
mod device;
mod error;
mod git;
mod http;
pub mod oauth;
mod pairing;
mod qr;
mod rate_limit;
mod repo;
mod sha256;
mod token;
mod url;

#[cfg(all(feature = "reqwest", not(target_arch = "wasm32")))]
mod reqwest_http;

#[cfg(all(feature = "fetch", target_arch = "wasm32"))]
mod fetch_http;

pub use account::{CreateRepoRequest, Permissions, PrivateRepoList, RepoInfo, User};
pub use client::{GithubClient, RefResponse};
pub use device::{DeviceCode, DeviceFlow, TokenPoll};
pub use error::{DeviceFlowError, GithubError, Result, TransportError};
pub use git::{
    Batch, BatchOutcome, Blob, BlobWrite, CommitInfo, FileChange, GitObject, GitRef, InitialCommit,
    NewCommit, NewTree, NewTreeEntry, PathCommit, Tree, TreeEntry,
};
pub use http::{HttpClient, HttpRequest, HttpResponse, Method};
pub use oauth::{
    AuthServiceClient, DEFAULT_AUTH_SERVICE_URL, DesktopHandoff, DesktopPickupPoll,
    OAuthTokenBundle, s256_challenge, validate_service_url,
};
pub use pairing::{
    DEFAULT_MARGEN_WEB_URL, PairingError, PairingPayload, PairingScopeReport, validate_base_url,
};
pub use qr::{QrError, QrMatrix};
pub use rate_limit::RateLimit;
pub use repo::Repo;
pub use token::Token;

#[cfg(all(feature = "reqwest", not(target_arch = "wasm32")))]
pub use reqwest_http::ReqwestHttp;

#[cfg(all(feature = "fetch", target_arch = "wasm32"))]
pub use fetch_http::FetchHttp;
