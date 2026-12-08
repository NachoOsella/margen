use std::collections::BTreeMap;
use std::sync::Arc;

use core_github::{
    GithubError, HttpClient, HttpRequest, HttpResponse, PairingPayload, Repo, TransportError,
};
use core_index::Index;
use core_review::Rating;
use core_vault::{VaultPath, VaultTree};
use core_web::{
    CacheBackend, SessionQueue, WebAuthClient, WebAuthError, WebAuthStatus, WebRepoItem,
    WebRepoList, WebSession, WebStoreError, WebStudyOverview, WebVaultStore,
};
use time::{Date, OffsetDateTime};

/// The session service shares the client's origin, so its URLs are relative.
pub(crate) const SERVICE_ORIGIN: &str = "";
/// Pages of 100 repositories the picker asks for before showing what it has.
const REPO_PAGES: usize = 10;
/// The only place a sign-in may send the browser.
const GITHUB_AUTHORIZE: &str = "https://github.com/login/oauth/authorize";

/// What the views read: the vault, its derived views and today's study state.
///
/// The file map, the explorer tree and the note index are shared with the store, so publishing a
/// snapshot after a rating, a save or a sync copies three pointers instead of the whole vault.
#[derive(Default)]
pub(crate) struct Vault {
    pub files: Arc<BTreeMap<String, Vec<u8>>>,
    pub tree: Arc<VaultTree>,
    pub index: Arc<Index>,
    pub overview: WebStudyOverview,
    pub queue: SessionQueue,
    pub today: Option<Date>,
    pub revision: u64,
}

#[derive(Default)]
pub(crate) struct SyncStatus {
    pub pending: usize,
    pub conflicts: Vec<String>,
    /// `owner/name` and branch of the connected vault, empty before connecting.
    pub repo: String,
    pub branch: String,
    pub last_synced: Option<i64>,
    /// Queued study logs: reviews recorded on this device that have not reached GitHub.
    pub reviews: usize,
    /// The vault syncs through the same-origin cookie session.
    pub oauth: bool,
    /// The GitHub account the vault was linked with, when known.
    pub login: Option<String>,
}

impl SyncStatus {
    pub fn from_store<C: CacheBackend>(store: &WebVaultStore<C>) -> Self {
        Self {
            pending: store.dirty_paths().len() + store.deleted_paths().len(),
            conflicts: store.conflict_copies().to_vec(),
            repo: store
                .session
                .as_ref()
                .map(|s| s.repo_slug.clone())
                .unwrap_or_default(),
            branch: store
                .session
                .as_ref()
                .map(|s| s.branch.clone())
                .unwrap_or_default(),
            last_synced: store.meta.last_synced_unix,
            reviews: store
                .dirty_paths()
                .iter()
                .filter(|path| {
                    VaultPath::new(path.as_str()).is_ok_and(|p| core_sync::is_study_log(&p))
                })
                .count(),
            oauth: store.session.as_ref().is_some_and(WebSession::is_oauth),
            login: store.session.as_ref().and_then(|s| s.login.clone()),
        }
    }

    /// Whether this browser still holds a token-based vault from the old route.
    pub fn legacy(&self) -> bool {
        !self.oauth && !self.repo.is_empty()
    }
}

impl Vault {
    pub fn from_store<C: CacheBackend>(store: &WebVaultStore<C>, today: Date) -> Self {
        let snapshot = core_web::study_snapshot(store, today);
        Self {
            files: Arc::clone(&store.files),
            tree: Arc::clone(&store.tree),
            index: Arc::clone(&store.index),
            overview: snapshot.overview,
            queue: snapshot.queue,
            today: Some(today),
            revision: store.content_revision(),
        }
    }

    pub fn note(&self, path: &VaultPath) -> Option<&str> {
        std::str::from_utf8(self.files.get(path.as_str())?).ok()
    }
}

pub(crate) enum Command {
    #[cfg(any(target_arch = "wasm32", test))]
    Boot(Result<Option<PairingPayload>, ()>),
    /// Parses the cached notes once the first frame of a restored vault is on screen.
    #[cfg(any(target_arch = "wasm32", test))]
    FinishWarmStart,
    Connect(PairingPayload),
    Sync,
    Save {
        path: VaultPath,
        base: String,
        draft: String,
    },
    Review {
        id: String,
        rating: Rating,
    },
    Resolve {
        path: String,
        use_copy: bool,
    },
    /// Ends the session. OAuth sessions also end the cookie, and revoke the grant on request.
    SignOut {
        discard_pending: bool,
        revoke_github: bool,
    },
    /// Asks the session service who is signed in.
    AuthStatus,
    /// Starts GitHub sign-in; the event carries the authorization page.
    AuthStart {
        return_to: String,
    },
    /// Ends this browser's GitHub session and starts sign-in again, for another account.
    SwitchAccount {
        return_to: String,
    },
    /// Lists the signed-in account's private repositories.
    AuthRepos,
    /// Creates a private repository for the vault, only on request.
    CreateRepo {
        name: String,
        description: Option<String>,
    },
    /// Binds the reviewed repository and branch and runs the first sync.
    OpenOAuth {
        repo: Repo,
        branch: String,
    },
    /// Resumes the cached OAuth vault after sign-in, keeping its baseline and queue.
    #[cfg(any(target_arch = "wasm32", test))]
    Reconnect,
}

/// What a session-service request learned, for the sign-in screens.
pub(crate) enum AuthUpdate {
    Status(WebAuthStatus),
    /// This address has no session service, such as the old Pages route.
    Unavailable,
    Redirect(String),
    Repos(WebRepoList),
    Created(WebRepoItem),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Issue {
    Fields,
    Coordinates,
    #[cfg(any(target_arch = "wasm32", test))]
    Pairing,
    OtherVault,
    Denied,
    Public,
    Offline,
    Sync,
    Cache,
    Changed,
    PendingSignOut,
    /// The cookie session ended; the cached vault and its queue are untouched.
    SessionExpired,
    /// Queued work belongs to the current repository and cannot follow a switch.
    TargetPending,
    OrgRestricted,
    RepoExists,
    RepoName,
    /// This address cannot start GitHub sign-in.
    AuthUnavailable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Session,
    Sync,
    Save,
    Review,
    Resolve,
    SignOut,
    /// A session-service request that does not change the vault.
    Auth,
}

pub(crate) struct WebEvent {
    pub action: Action,
    pub result: Result<(), Issue>,
    pub vault: Option<Vault>,
    pub status: SyncStatus,
    pub connected: bool,
    pub auth: Option<AuthUpdate>,
}

/// Lends a transport to clients that take theirs by value.
struct By<'a, H>(&'a H);

impl<H: HttpClient> HttpClient for By<'_, H> {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.0.request(request).await
    }
}

#[cfg(target_arch = "wasm32")]
impl WebEvent {
    pub fn should_sync(&self) -> bool {
        self.connected
            && self.result.is_ok()
            && matches!(self.action, Action::Save | Action::Review | Action::Resolve)
    }
}

pub(crate) async fn execute<C: CacheBackend + Default, H: HttpClient>(
    store: &mut WebVaultStore<C>,
    command: Command,
    http: &H,
    now: OffsetDateTime,
    snapshot: Option<(Date, u64)>,
) -> WebEvent {
    let mut auth = None;
    let (action, result) = match command {
        #[cfg(any(target_arch = "wasm32", test))]
        Command::Boot(pair) => {
            // A restored vault shows its files before the notes are parsed: the browser queues
            // FinishWarmStart as soon as this event publishes the list. A pairing (or a rejected
            // fragment) needs the complete views before it can sync, so it keeps the full load.
            let fast = matches!(&pair, Ok(None));
            let restored = if fast {
                store.load_cached_vault().await
            } else {
                store.load_from_cache().await
            };
            if restored.is_err() {
                // A partial cache read must not expose a partially restored vault.
                *store = WebVaultStore::new(std::mem::take(&mut store.cache));
                return WebEvent {
                    action: Action::Session,
                    result: Err(Issue::Cache),
                    vault: None,
                    status: SyncStatus::default(),
                    connected: false,
                    auth: None,
                };
            }
            let result = match pair {
                Ok(Some(pair)) => connect(store, pair, http, now).await,
                Ok(None) => Ok(()),
                Err(()) => Err(Issue::Pairing),
            };
            (Action::Session, result)
        }
        #[cfg(any(target_arch = "wasm32", test))]
        Command::FinishWarmStart => (
            Action::Session,
            store.build_derived_views().await.map_err(issue),
        ),
        Command::Connect(pair) => {
            let result = if store.load_from_cache().await.is_ok() {
                connect(store, pair, http, now).await
            } else {
                *store = WebVaultStore::new(std::mem::take(&mut store.cache));
                Err(Issue::Cache)
            };
            (Action::Session, result)
        }
        Command::Sync => (
            Action::Sync,
            sync_result(store.sync(http, now.unix_timestamp()).await),
        ),
        Command::Save { path, base, draft } => {
            let current = store.files.get(path.as_str()).map(Vec::as_slice);
            let result = if current != Some(base.as_bytes()) && current != Some(draft.as_bytes()) {
                Err(Issue::Changed)
            } else {
                store.save_note(&path, &draft).await.map_err(issue)
            };
            (Action::Save, result)
        }
        Command::Review { id, rating } => (
            Action::Review,
            store
                .record_review(&id, rating, now)
                .await
                .map(|_| ())
                .map_err(issue),
        ),
        Command::Resolve { path, use_copy } => (
            Action::Resolve,
            store
                .resolve_conflict_keep(&path, use_copy)
                .await
                .map_err(issue),
        ),
        Command::SignOut {
            discard_pending,
            revoke_github,
        } => {
            let pending = !store.dirty_paths().is_empty() || !store.deleted_paths().is_empty();
            let result = if pending && !discard_pending {
                Err(Issue::PendingSignOut)
            } else if store.session.as_ref().is_some_and(WebSession::is_oauth) {
                store
                    .sign_out_keeping_no_token(http, revoke_github, discard_pending)
                    .await
                    .map_err(issue)
            } else {
                store.sign_out().await.map_err(issue)
            };
            (Action::SignOut, result)
        }
        Command::AuthStatus => {
            let client = WebAuthClient::new(By(http), SERVICE_ORIGIN);
            let result = match client.get_session().await {
                Ok(status) => {
                    auth = Some(AuthUpdate::Status(status));
                    Ok(())
                }
                Err(WebAuthError::SessionExpired) => {
                    auth = Some(AuthUpdate::Status(signed_out()));
                    Ok(())
                }
                Err(WebAuthError::Network) => Err(Issue::Offline),
                Err(_) => {
                    auth = Some(AuthUpdate::Unavailable);
                    Ok(())
                }
            };
            (Action::Auth, result)
        }
        Command::AuthStart { return_to } => {
            let result = start_login(http, &return_to).await.map(|url| {
                auth = Some(AuthUpdate::Redirect(url));
            });
            (Action::Auth, result)
        }
        Command::SwitchAccount { return_to } => {
            let ended = if store.session.as_ref().is_some_and(WebSession::is_oauth) {
                store
                    .sign_out_keeping_no_token(http, false, false)
                    .await
                    .map_err(issue)
            } else if store.can_switch_target() {
                match WebAuthClient::new(By(http), SERVICE_ORIGIN)
                    .logout(false)
                    .await
                {
                    Ok(()) | Err(WebAuthError::SessionExpired) => Ok(()),
                    Err(error) => Err(auth_issue(error)),
                }
            } else {
                Err(Issue::TargetPending)
            };
            let result = match ended {
                Ok(()) => start_login(http, &return_to).await.map(|url| {
                    auth = Some(AuthUpdate::Redirect(url));
                }),
                Err(error) => Err(error),
            };
            // A failed sign-in after a finished sign-out still leaves the browser signed out.
            let action = if store.session.is_none() {
                Action::SignOut
            } else {
                Action::Auth
            };
            (action, result)
        }
        Command::AuthRepos => {
            let client = WebAuthClient::new(By(http), SERVICE_ORIGIN);
            let result = match client.list_private_repos(REPO_PAGES).await {
                Ok(list) => {
                    auth = Some(AuthUpdate::Repos(list));
                    Ok(())
                }
                Err(error) => Err(auth_issue(error)),
            };
            (Action::Auth, result)
        }
        Command::CreateRepo { name, description } => {
            let client = WebAuthClient::new(By(http), SERVICE_ORIGIN);
            let result = match client
                .create_private_repo(&name, description.as_deref())
                .await
            {
                Ok(repo) => {
                    auth = Some(AuthUpdate::Created(repo));
                    Ok(())
                }
                Err(error) => Err(auth_issue(error)),
            };
            (Action::Auth, result)
        }
        Command::OpenOAuth { repo, branch } => {
            let loaded = if store.session.is_none() && store.files.is_empty() {
                store.load_from_cache().await.map(|_| ())
            } else {
                Ok(())
            };
            let result = match loaded {
                Ok(()) => sync_result(
                    store
                        .open_oauth(repo, branch, SERVICE_ORIGIN, http, now.unix_timestamp())
                        .await,
                ),
                Err(_) => {
                    *store = WebVaultStore::new(std::mem::take(&mut store.cache));
                    Err(Issue::Cache)
                }
            };
            (Action::Session, result)
        }
        #[cfg(any(target_arch = "wasm32", test))]
        Command::Reconnect => (
            Action::Session,
            sync_result(
                store
                    .reconnect_same_target(http, now.unix_timestamp())
                    .await,
            ),
        ),
    };
    let connected = store.session.is_some();
    let refresh = match action {
        Action::Sync => snapshot != Some((now.date(), store.content_revision())),
        Action::Session => true,
        Action::Auth => false,
        _ => result.is_ok(),
    };
    let vault = (connected && refresh).then(|| Vault::from_store(store, now.date()));
    WebEvent {
        action,
        result,
        vault,
        status: SyncStatus::from_store(store),
        connected,
        auth,
    }
}

fn signed_out() -> WebAuthStatus {
    WebAuthStatus {
        authenticated: false,
        user: None,
        repo: None,
        branch: None,
        expired: true,
    }
}

/// Asks the service for GitHub's authorization page, and refuses to go anywhere else.
async fn start_login<H: HttpClient>(http: &H, return_to: &str) -> Result<String, Issue> {
    let client = WebAuthClient::new(By(http), SERVICE_ORIGIN);
    match client.start_login(return_to).await {
        Ok(response)
            if response
                .authorize_url
                .strip_prefix(GITHUB_AUTHORIZE)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('?')) =>
        {
            Ok(response.authorize_url)
        }
        Ok(_) | Err(WebAuthError::Protocol | WebAuthError::Forbidden) => {
            Err(Issue::AuthUnavailable)
        }
        Err(error) => Err(auth_issue(error)),
    }
}

fn auth_issue(error: WebAuthError) -> Issue {
    match error {
        WebAuthError::SessionExpired => Issue::SessionExpired,
        WebAuthError::OrgRestricted => Issue::OrgRestricted,
        WebAuthError::RepoAlreadyExists => Issue::RepoExists,
        WebAuthError::Forbidden => Issue::Denied,
        WebAuthError::Network => Issue::Offline,
        WebAuthError::Protocol => Issue::Sync,
    }
}

async fn connect<C: CacheBackend, H: HttpClient>(
    store: &mut WebVaultStore<C>,
    pair: PairingPayload,
    http: &H,
    now: OffsetDateTime,
) -> Result<(), Issue> {
    let previous = store.session.clone();
    if previous
        .as_ref()
        .is_some_and(|s| s.repo_slug != pair.repo.slug() || s.branch != pair.branch)
    {
        return Err(Issue::OtherVault);
    }
    let result = store
        .connect(
            pair.token,
            pair.repo,
            pair.branch,
            http,
            now.unix_timestamp(),
            false,
        )
        .await;
    if matches!(&result, Err(WebStoreError::Cache(_))) {
        // Do not enter a new session if the store could not finish persisting its credentials.
        store.session = previous;
    }
    sync_result(result)
}

fn sync_result(result: Result<core_web::SyncReport, WebStoreError>) -> Result<(), Issue> {
    match result {
        Ok(report) if report.offline_queued => Err(Issue::Offline),
        Ok(_) => Ok(()),
        Err(error) => Err(issue(error)),
    }
}

fn issue(error: WebStoreError) -> Issue {
    match error {
        WebStoreError::InvalidRepo | WebStoreError::InvalidBranch => Issue::Coordinates,
        WebStoreError::PublicRepository => Issue::Public,
        WebStoreError::MissingWritePermission
        | WebStoreError::Github(
            GithubError::Unauthorized { .. }
            | GithubError::Forbidden { .. }
            | GithubError::NotFound { .. },
        ) => Issue::Denied,
        WebStoreError::Github(GithubError::Transport(_)) => Issue::Offline,
        WebStoreError::Cache(_) => Issue::Cache,
        WebStoreError::SessionExpired => Issue::SessionExpired,
        WebStoreError::TargetSwitchHasPendingChanges => Issue::TargetPending,
        WebStoreError::Auth(error) => auth_issue(error),
        _ => Issue::Sync,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod preview {
    use core_github::{HttpRequest, HttpResponse, Method, TransportError};
    use core_web::WebAuthUser;
    use std::{
        cell::RefCell,
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::*;

    /// The preview's stand-in for the same-origin session service and the demo repository.
    ///
    /// It holds only synthetic accounts and repositories, answers synchronously, and records
    /// what the client asked for so tests can check sign-out, revocation and binding.
    #[derive(Default)]
    pub(crate) struct PreviewService {
        pub state: RefCell<ServiceState>,
    }

    #[derive(Default)]
    pub(crate) struct ServiceState {
        /// The address has no session service, like the old Pages route.
        pub unavailable: bool,
        /// Every request answers `401` until the user signs in again.
        pub expired: bool,
        pub user: Option<WebAuthUser>,
        pub bound: Option<(String, String)>,
        pub repos: Vec<WebRepoItem>,
        pub skipped_public: usize,
        pub skipped_archived: usize,
        pub org_restricted: bool,
        /// The `revoke_github` flag of each logout, in order.
        pub logouts: Vec<bool>,
        pub created: Vec<String>,
    }

    impl PreviewService {
        /// Signs in a synthetic account with a few private repositories.
        pub fn sign_in_demo(&self) {
            let repo = |name: &str, branch: &str, can_push: bool| WebRepoItem {
                full_name: format!("demo-user/{name}"),
                name: name.to_owned(),
                private: true,
                archived: false,
                disabled: false,
                default_branch: branch.to_owned(),
                can_push,
            };
            let mut state = self.state.borrow_mut();
            state.expired = false;
            state.user = Some(WebAuthUser {
                id: 7,
                login: "demo-user".to_owned(),
                name: Some("Demo User".to_owned()),
            });
            state.repos = vec![
                repo("notes", "trunk", true),
                repo("study-vault", "main", true),
                repo("team-handbook", "main", false),
            ];
            state.skipped_public = 4;
            state.skipped_archived = 1;
        }

        fn answer(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
            let path = req.url.as_str();
            if path.ends_with("/repos/demo/vault") && path.starts_with("https://") {
                return json(
                    200,
                    r#"{"name":"vault","full_name":"demo/vault","private":true,"default_branch":"main","permissions":{"admin":false,"pull":true,"push":true}}"#,
                );
            }
            if !path.starts_with("/api/") {
                return Err(TransportError::new("the preview has no network"));
            }
            let mut state = self.state.borrow_mut();
            if state.unavailable {
                return Ok(HttpResponse {
                    status: 404,
                    headers: Vec::new(),
                    body: b"<!doctype html>".to_vec(),
                });
            }
            let body = std::str::from_utf8(req.body.as_deref().unwrap_or_default()).unwrap_or("");
            if path == "/api/auth/start" {
                return json(
                    200,
                    r#"{"authorize_url":"https://github.com/login/oauth/authorize?client_id=preview&state=synthetic"}"#,
                );
            }
            if state.expired || state.user.is_none() {
                if path == "/api/session" {
                    return json(
                        200,
                        r#"{"authenticated":false,"user":null,"repo":null,"branch":null}"#,
                    );
                }
                if path == "/api/session/logout" {
                    state.logouts.push(body.contains("\"revoke_github\":true"));
                }
                return json(401, r#"{"code":"session_expired"}"#);
            }
            let user = state.user.clone().expect("checked above");
            match (req.method, path.split('?').next().unwrap_or(path)) {
                (Method::Get, "/api/session") => {
                    let (repo, branch) = state
                        .bound
                        .as_ref()
                        .map(|(r, b)| (format!("\"{r}\""), format!("\"{b}\"")))
                        .unwrap_or(("null".into(), "null".into()));
                    json(
                        200,
                        &format!(
                            r#"{{"authenticated":true,"user":{{"id":{},"login":"{}","name":null}},"repo":{repo},"branch":{branch}}}"#,
                            user.id, user.login
                        ),
                    )
                }
                (Method::Get, "/api/github/repos") => {
                    let repos: Vec<String> = state.repos.iter().map(repo_json).collect();
                    json(
                        200,
                        &format!(
                            r#"{{"repos":[{}],"skipped_public":{},"skipped_archived":{},"org_restricted":{}}}"#,
                            repos.join(","),
                            state.skipped_public,
                            state.skipped_archived,
                            state.org_restricted
                        ),
                    )
                }
                (Method::Post, "/api/github/repos") => {
                    let name = field(body, "name").unwrap_or_default();
                    if state.repos.iter().any(|repo| repo.name == name) {
                        return json(422, r#"{"code":"repo_already_exists"}"#);
                    }
                    let repo = WebRepoItem {
                        full_name: format!("{}/{name}", user.login),
                        name: name.clone(),
                        private: true,
                        archived: false,
                        disabled: false,
                        default_branch: "main".to_owned(),
                        can_push: true,
                    };
                    let out = repo_json(&repo);
                    state.created.push(name);
                    state.repos.push(repo);
                    json(201, &out)
                }
                (Method::Post, "/api/session/target") => {
                    state.bound = field(body, "repo").zip(field(body, "branch"));
                    json(200, "{}")
                }
                (Method::Post, "/api/session/logout") => {
                    state.logouts.push(body.contains("\"revoke_github\":true"));
                    state.user = None;
                    state.bound = None;
                    json(200, "{}")
                }
                (Method::Get, vault) if vault.starts_with("/api/github/vault/") => {
                    let etag = req
                        .headers
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("If-None-Match"))
                        .map(|(_, value)| value.clone());
                    if let Some(etag) = etag.filter(|_| vault.contains("/git/ref/heads/")) {
                        Ok(HttpResponse {
                            status: 304,
                            headers: vec![("etag".to_owned(), etag)],
                            body: Vec::new(),
                        })
                    } else {
                        Err(TransportError::new("the preview has no network"))
                    }
                }
                _ => Err(TransportError::new("the preview has no network")),
            }
        }
    }

    impl HttpClient for PreviewService {
        async fn request(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.answer(&req)
        }
    }

    fn json(status: u16, body: &str) -> Result<HttpResponse, TransportError> {
        Ok(HttpResponse {
            status,
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            body: body.as_bytes().to_vec(),
        })
    }

    fn repo_json(repo: &WebRepoItem) -> String {
        format!(
            r#"{{"full_name":"{}","name":"{}","private":{},"archived":{},"disabled":{},"default_branch":"{}","can_push":{}}}"#,
            repo.full_name,
            repo.name,
            repo.private,
            repo.archived,
            repo.disabled,
            repo.default_branch,
            repo.can_push
        )
    }

    /// A string field of a flat JSON object the client wrote. Synthetic values have no escapes.
    fn field(body: &str, key: &str) -> Option<String> {
        let start = body.find(&format!("\"{key}\":\""))? + key.len() + 4;
        let len = body[start..].find('"')?;
        Some(body[start..start + len].to_owned())
    }

    pub(crate) fn ready<F: Future>(future: F) -> F::Output {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => {
                unreachable!("preview operations only use synchronous memory and fixture responses")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_github::{HttpRequest, HttpResponse, Repo, Token, TransportError};
    use core_web::{MemoryCache, WebSession};
    use preview::ready;

    struct NotModified;

    impl HttpClient for NotModified {
        async fn request(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
            assert!(req.url.ends_with("/git/ref/heads/main"));
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("if-none-match") && v == "\"fixture\"")
            );
            Ok(HttpResponse {
                status: 304,
                headers: vec![("etag".to_owned(), "\"fixture\"".to_owned())],
                body: Vec::new(),
            })
        }
    }

    #[test]
    fn unchanged_poll_updates_status_without_rebuilding_the_snapshot() {
        let mut store = WebVaultStore::new(MemoryCache::new());
        let now = crate::demo_now();
        store.load_demo_fixture(now.date());
        store.session = Some(WebSession::new(
            &Repo::parse("demo/vault").unwrap(),
            "main".to_owned(),
            &Token::new("fixture"),
            None,
        ));
        store
            .meta
            .sync_state
            .retarget(core_sync::SyncTarget::new("demo/vault", "main"));
        store.meta.etag = Some("\"fixture\"".to_owned());

        let snapshot = Some((now.date(), store.content_revision()));
        let event = ready(execute(
            &mut store,
            Command::Sync,
            &NotModified,
            now,
            snapshot,
        ));
        assert!(event.result.is_ok());
        assert_eq!(event.status.last_synced, Some(now.unix_timestamp()));
        assert!(event.vault.is_none());

        let tomorrow = now + time::Duration::days(1);
        let event = ready(execute(
            &mut store,
            Command::Sync,
            &NotModified,
            tomorrow,
            snapshot,
        ));
        assert_eq!(event.vault.unwrap().today, Some(tomorrow.date()));
    }

    #[test]
    fn a_cached_boot_publishes_the_files_before_the_index() {
        let now = crate::demo_now();
        let cache = MemoryCache::new();
        const NOTES: usize = 40;
        for number in 0..NOTES {
            let path = format!("Note {number:02}.md");
            let source = format!("# Note {number:02}\n\nBody {number:02}.\n");
            ready(cache.put_file(&path, source.as_bytes())).unwrap();
        }
        let session = WebSession::new(
            &Repo::parse("demo/vault").unwrap(),
            "main".to_owned(),
            &Token::new("fixture"),
            None,
        );
        let session_json = format!(
            "{{\"repo_slug\":\"{}\",\"branch\":\"{}\",\"token\":\"{}\"}}",
            session.repo_slug, session.branch, session.token
        );
        ready(cache.put_meta("session", session_json.as_bytes())).unwrap();
        let mut store = WebVaultStore::new(cache);

        let event = ready(execute(
            &mut store,
            Command::Boot(Ok(None)),
            &NotModified,
            now,
            None,
        ));
        assert!(event.connected, "the cached session is restored");
        let early = event.vault.expect("the first frame publishes the files");
        assert_eq!(
            early.note(&VaultPath::new("Note 00.md").unwrap()),
            Some("# Note 00\n\nBody 00.\n")
        );
        assert_eq!(early.files.len(), NOTES, "every cached file is restored");
        assert_eq!(
            early.tree.children().len(),
            NOTES,
            "the tree follows the files"
        );
        assert!(
            !early.index.is_empty() && early.index.len() < NOTES,
            "the first frame carries a prefix of the index, not the whole vault"
        );

        let event = ready(execute(
            &mut store,
            Command::FinishWarmStart,
            &NotModified,
            now,
            None,
        ));
        assert!(event.result.is_ok());
        let ready_vault = event
            .vault
            .expect("the derived views publish a second snapshot");
        assert_eq!(ready_vault.index.len(), NOTES, "the full index arrived");
        assert_eq!(ready_vault.revision, store.content_revision());
        assert_eq!(
            ready_vault.files.as_ref(),
            store.files.as_ref(),
            "both snapshots share the cached files"
        );
    }
}
