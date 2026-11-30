//! A GitHub REST client for the Git Data API, with no transport of its own.
//!
//! The crate does one job: turn Margen's vault operations into GitHub API calls and typed
//! answers. It sends requests through [`HttpClient`], an async trait the caller implements, so
//! the same sync code runs against `reqwest` on desktop and the browser's `fetch` on Margen Web.
//! Nothing here logs, prints or embeds a token: [`Token`]'s `Debug` and `Display` print
//! `<redacted>`, and request bodies are never formatted into errors.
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
//! is accepted only when the ref call succeeds, which is what [`BatchOutcome::ref_update`]
//! reports. A branch that moved in the meantime gets [`GithubError::NotFastForward`]: re-read the
//! ref, reconcile, and build a new batch on the fetched head.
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
//! [`GithubClient::new`].
//!
//! # Transport
//!
//! Native builds enable the `reqwest` feature for [`ReqwestHttp`], which uses rustls and no
//! OpenSSL. The wasm build compiles the client without any transport so the app can supply
//! `fetch`; only the transport is feature-gated, not the API.

mod account;
mod client;
mod device;
mod error;
mod git;
mod http;
mod rate_limit;
mod repo;
mod token;

#[cfg(all(feature = "reqwest", not(target_arch = "wasm32")))]
mod reqwest_http;

pub use account::{Permissions, RepoInfo, User};
pub use client::{GithubClient, RefResponse};
pub use device::{DeviceCode, DeviceFlow, TokenPoll};
pub use error::{DeviceFlowError, GithubError, Result, TransportError};
pub use git::{
    Batch, BatchOutcome, Blob, BlobWrite, CommitInfo, FileChange, GitObject, GitRef, NewCommit,
    NewTree, NewTreeEntry, RefUpdate, Tree, TreeEntry,
};
pub use http::{HttpClient, HttpRequest, HttpResponse, Method};
pub use rate_limit::RateLimit;
pub use repo::Repo;
pub use token::Token;

#[cfg(all(feature = "reqwest", not(target_arch = "wasm32")))]
pub use reqwest_http::ReqwestHttp;
