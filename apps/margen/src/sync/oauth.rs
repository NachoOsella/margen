//! Desktop OAuth handoffs and refreshable GitHub requests.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_github::{
    AuthServiceClient, CreateRepoRequest, DesktopHandoff, DesktopPickupPoll, GithubClient,
    GithubError, HttpClient, HttpRequest, HttpResponse, OAuthTokenBundle, PrivateRepoList,
    RepoInfo, ReqwestHttp, Token, TransportError, User,
};
use tokio::sync::Mutex;

use super::keyring::{OsSecretStore, SecretStore, StoredOAuthSecret};
use super::{Effect, Event, Phase, SyncUi, Worker, blocking, engine, http};

pub fn auth_service_url() -> Result<String, String> {
    let url = std::env::var("MARGEN_AUTH_SERVICE_URL")
        .ok()
        .or_else(|| option_env!("MARGEN_AUTH_SERVICE_URL").map(str::to_owned))
        .unwrap_or_else(|| core_github::DEFAULT_AUTH_SERVICE_URL.to_owned());
    core_github::validate_service_url(&url).map_err(|error| error.to_string())?;
    Ok(url)
}

pub fn random_verifier() -> Result<String, String> {
    let entropy = core_ai::oauth::OAuthEntropy::random().map_err(|_| "System RNG unavailable")?;
    Ok(encode_verifier(entropy.verifier))
}

fn encode_verifier(bytes: [u8; 32]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bits = 0u16;
    let mut count = 0;
    let mut encoded = String::with_capacity(43);
    for byte in bytes {
        bits = (bits << 8) | u16::from(byte);
        count += 8;
        while count >= 6 {
            count -= 6;
            encoded.push(ALPHABET[usize::from((bits >> count) & 63)].into());
        }
    }
    encoded.push(ALPHABET[usize::from((bits << (6 - count)) & 63)].into());
    encoded
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthFailure {
    Declined,
    Expired,
    NeedsReconnect,
    TargetSwitchBlocked,
    RulesetBlocked,
    OrgOAuthRestricted,
    Keyring(String),
    Remote(String),
    Local(String),
}

impl fmt::Display for OAuthFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Declined => "GitHub authorization was declined",
            Self::Expired => "GitHub sign-in expired",
            Self::NeedsReconnect => "Reconnect GitHub to continue syncing",
            Self::TargetSwitchBlocked => "The vault has pending edits. Review them before changing the GitHub account or target.",
            Self::RulesetBlocked => "A GitHub ruleset prevents updating this branch",
            Self::OrgOAuthRestricted => "GitHub organization policy restricts access",
            Self::Keyring(message) | Self::Remote(message) | Self::Local(message) => message,
        })
    }
}

impl From<GithubError> for OAuthFailure {
    fn from(error: GithubError) -> Self {
        match error {
            GithubError::Unauthorized { .. } => Self::NeedsReconnect,
            GithubError::RulesetBlocked => Self::RulesetBlocked,
            GithubError::OrgOAuthRestricted => Self::OrgOAuthRestricted,
            other => Self::Remote(other.to_string()),
        }
    }
}

const REFRESH_LEEWAY_SECS: u64 = 120;

#[derive(Default)]
pub struct RefreshCoordinator(Mutex<()>);

pub(super) static DESKTOP_REFRESH: RefreshCoordinator = RefreshCoordinator(Mutex::const_new(()));
pub(super) static DESKTOP_STORE: OsSecretStore = OsSecretStore;

impl RefreshCoordinator {
    pub async fn resolve<H: HttpClient>(
        &self,
        store: &dyn SecretStore,
        auth: &AuthServiceClient<H>,
        key: &str,
        failed_access_token: Option<&str>,
        now: u64,
    ) -> Result<StoredOAuthSecret, OAuthFailure> {
        let _lock = self.0.lock().await;
        let secret = store
            .load(key)
            .map_err(OAuthFailure::Keyring)?
            .ok_or(OAuthFailure::NeedsReconnect)?;
        if secret.access_token.is_empty() {
            return Err(OAuthFailure::NeedsReconnect);
        }
        let expired = secret.is_expired(now, REFRESH_LEEWAY_SECS);
        let still_failed = failed_access_token.is_some_and(|failed| failed == secret.access_token);
        if !still_failed
            && (!expired || failed_access_token.is_some() && !secret.is_expired(now, 0))
        {
            return Ok(secret);
        }
        let refresh = secret
            .refresh_token
            .as_deref()
            .filter(|_| secret.refresh_expires_at.is_none_or(|expiry| expiry > now));
        let Some(refresh) = refresh else {
            // Expiry leeway alone must not reject a still-valid, nonrenewable token.
            if failed_access_token.is_none() && !secret.is_expired(now, 0) {
                return Ok(secret);
            }
            return Err(OAuthFailure::NeedsReconnect);
        };
        let bundle = auth.refresh_desktop_tokens(&Token::new(refresh)).await?;
        if bundle
            .user
            .as_ref()
            .is_some_and(|user| Some(user.id) != secret.account_id)
        {
            return Err(OAuthFailure::NeedsReconnect);
        }
        let mut rotated = secret_from_bundle(bundle, now);
        rotated.account_id = secret.account_id;
        rotated.login = rotated.login.or(secret.login);
        if rotated.scopes.is_empty() {
            rotated.scopes = secret.scopes;
        }
        if rotated.refresh_token.is_none() {
            rotated.refresh_token = secret.refresh_token;
            rotated.refresh_expires_at = secret.refresh_expires_at;
        }
        store.save(key, &rotated).map_err(OAuthFailure::Keyring)?;
        Ok(rotated)
    }

    pub(super) async fn store_pickup(
        &self,
        store: &dyn SecretStore,
        bundle: OAuthTokenBundle,
        user: &User,
        active: impl FnOnce() -> bool,
    ) -> Result<Option<String>, OAuthFailure> {
        let _lock = self.0.lock().await;
        if !active() {
            return Ok(None);
        }
        let key = super::keyring::credential_ref_for_account(user.id);
        let mut secret = secret_from_bundle(bundle, super::engine::unix_now());
        secret.account_id = Some(user.id);
        secret.login = Some(user.login.clone());
        store.save(&key, &secret).map_err(OAuthFailure::Keyring)?;
        Ok(Some(key))
    }

    pub(super) async fn delete(
        &self,
        store: &dyn SecretStore,
        key: &str,
    ) -> Result<(), OAuthFailure> {
        let _lock = self.0.lock().await;
        store.delete(key).map_err(OAuthFailure::Keyring)
    }
}

fn secret_from_bundle(bundle: OAuthTokenBundle, now: u64) -> StoredOAuthSecret {
    StoredOAuthSecret {
        access_token: bundle.access_token.expose().to_owned(),
        refresh_token: bundle.refresh_token.map(|token| token.expose().to_owned()),
        expires_at: bundle.expires_in.map(|ttl| now.saturating_add(ttl)),
        refresh_expires_at: bundle
            .refresh_token_expires_in
            .map(|ttl| now.saturating_add(ttl)),
        account_id: bundle.user.as_ref().map(|user| user.id),
        login: bundle.user.map(|user| user.login),
        scopes: bundle.scopes,
    }
}

/// Retry the rejected HTTP request, not an entire sync that may already have changed files.
pub(super) struct OAuthHttp<'a, H> {
    pub http: H,
    pub auth: Option<AuthServiceClient<H>>,
    pub store: &'a dyn SecretStore,
    pub coordinator: &'a RefreshCoordinator,
    pub credential_ref: Option<&'a str>,
    pub account_id: Option<u64>,
    cached: Mutex<Option<StoredOAuthSecret>>,
    reconnect: AtomicBool,
}

impl<'a, H> OAuthHttp<'a, H> {
    pub fn new(
        http: H,
        auth: Option<AuthServiceClient<H>>,
        store: &'a dyn SecretStore,
        coordinator: &'a RefreshCoordinator,
        credential_ref: Option<&'a str>,
        account_id: Option<u64>,
    ) -> Self {
        Self {
            http,
            auth,
            store,
            coordinator,
            credential_ref,
            account_id,
            cached: Mutex::default(),
            reconnect: AtomicBool::new(false),
        }
    }

    pub fn needs_reconnect(&self) -> bool {
        self.reconnect.load(Ordering::Relaxed)
    }

    fn transport_failure(&self, error: OAuthFailure) -> TransportError {
        if error == OAuthFailure::NeedsReconnect {
            self.reconnect.store(true, Ordering::Relaxed);
        }
        TransportError::new(error.to_string())
    }
}

impl<H: HttpClient> HttpClient for &OAuthHttp<'_, H> {
    async fn request(&self, mut request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let Some(key) = self.credential_ref else {
            return self.http.request(request).await;
        };
        if !request.url.starts_with("https://api.github.com/") {
            return Err(TransportError::new(
                "Refused to send an OAuth credential to a different origin",
            ));
        }
        if self.needs_reconnect() {
            return Err(self.transport_failure(OAuthFailure::NeedsReconnect));
        }
        let auth = self
            .auth
            .as_ref()
            .expect("authentication service for OAuth request");
        let mut cached = self.cached.lock().await;
        let now = super::engine::unix_now();
        if cached
            .as_ref()
            .is_none_or(|secret| secret.is_expired(now, 0))
        {
            *cached = Some(
                self.coordinator
                    .resolve(self.store, auth, key, None, now)
                    .await
                    .map_err(|error| self.transport_failure(error))?,
            );
        }
        let secret = cached.as_ref().expect("resolved credential");
        if secret.account_id != self.account_id {
            return Err(self.transport_failure(OAuthFailure::NeedsReconnect));
        }
        authorize(&mut request, &secret.access_token);
        let response = self
            .http
            .request(request.clone())
            .await
            .map_err(|_| TransportError::new("GitHub request failed"))?;
        if response.status != 401 {
            return Ok(response);
        }
        let rotated = self
            .coordinator
            .resolve(
                self.store,
                auth,
                key,
                Some(&secret.access_token),
                super::engine::unix_now(),
            )
            .await
            .map_err(|error| self.transport_failure(error))?;
        if rotated.account_id != self.account_id {
            return Err(self.transport_failure(OAuthFailure::NeedsReconnect));
        }
        authorize(&mut request, &rotated.access_token);
        *cached = Some(rotated);
        let retried = self
            .http
            .request(request)
            .await
            .map_err(|_| TransportError::new("GitHub request failed"))?;
        if retried.status == 401 {
            self.reconnect.store(true, Ordering::Relaxed);
        }
        Ok(retried)
    }
}

fn authorize(request: &mut HttpRequest, token: &str) {
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
    request
        .headers
        .push(("Authorization".into(), format!("Bearer {token}")));
}

#[derive(Clone, Default, PartialEq, Eq)]
pub enum OAuthPhase {
    #[default]
    Idle,
    ConsentReview,
    Starting,
    WaitingForBrowser {
        authorize_url: String,
        handoff_id: String,
    },
    LoadingRepos,
    SelectingRepo,
    CreatingRepo,
    ReviewingLink,
    Linking,
    SigningOut,
    NeedsReconnect,
    Failed(OAuthFailure),
}

impl fmt::Debug for OAuthPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WaitingForBrowser { .. } => f.write_str("WaitingForBrowser { <redacted> }"),
            Self::Failed(failure) => f.debug_tuple("Failed").field(failure).finish(),
            Self::Idle => f.write_str("Idle"),
            Self::ConsentReview => f.write_str("ConsentReview"),
            Self::Starting => f.write_str("Starting"),
            Self::LoadingRepos => f.write_str("LoadingRepos"),
            Self::SelectingRepo => f.write_str("SelectingRepo"),
            Self::CreatingRepo => f.write_str("CreatingRepo"),
            Self::ReviewingLink => f.write_str("ReviewingLink"),
            Self::Linking => f.write_str("Linking"),
            Self::SigningOut => f.write_str("SigningOut"),
            Self::NeedsReconnect => f.write_str("NeedsReconnect"),
        }
    }
}

#[derive(Default)]
#[allow(
    dead_code,
    reason = "fields and filtering are consumed by the OAuth view when wired"
)]
pub struct OAuthLinkState {
    pub phase: OAuthPhase,
    pub account: Option<User>,
    pub credential_ref: Option<String>,
    pub repos: Vec<RepoInfo>,
    pub skipped_public: usize,
    pub skipped_archived: usize,
    pub org_restricted: bool,
    pub repo_query: String,
    pub selected_repo: Option<RepoInfo>,
    pub selected_branch: String,
    pub advanced_open: bool,
    pub new_repo_name: String,
    pub new_repo_description: String,
    pub open_from_github_mode: bool,
    pub show_pat_fallback: bool,
    pub pending_switch_warning: bool,
    pub failure: Option<OAuthFailure>,
    pub(super) browser_pending: bool,
    pub(super) choose_account: bool,
    pub(super) open_folder: Option<PathBuf>,
    pub(super) reconnect_required: bool,
}

impl OAuthLinkState {
    #[allow(dead_code, reason = "used by the OAuth repository picker when wired")]
    pub fn filtered_repos(&self) -> Vec<&RepoInfo> {
        let query = self.repo_query.trim().to_lowercase();
        self.repos
            .iter()
            .filter(|repo| repo.full_name.to_lowercase().contains(&query))
            .collect()
    }

    pub(super) fn editing_link(&self) -> bool {
        matches!(self.phase, OAuthPhase::Linking | OAuthPhase::SigningOut)
    }

    pub(super) fn select(&mut self, repo: RepoInfo) {
        self.selected_branch.clone_from(&repo.default_branch);
        self.selected_repo = Some(repo);
        self.pending_switch_warning = false;
        self.failure = None;
        self.phase = OAuthPhase::ReviewingLink;
    }

    pub(super) fn fail(&mut self, failure: OAuthFailure) {
        self.pending_switch_warning = failure == OAuthFailure::TargetSwitchBlocked;
        self.phase = match &failure {
            OAuthFailure::NeedsReconnect => OAuthPhase::NeedsReconnect,
            OAuthFailure::TargetSwitchBlocked => OAuthPhase::ReviewingLink,
            _ => OAuthPhase::Failed(failure.clone()),
        };
        self.failure = Some(failure);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSelection {
    pub credential_ref: String,
    pub repo: RepoInfo,
    pub branch: String,
    pub account: User,
    pub allow_target_change: bool,
    pub remote_first: bool,
}

#[derive(Default)]
pub(super) struct LoginAttempt {
    id: AtomicU64,
    handoff: std::sync::Mutex<Option<(DesktopHandoff, Instant)>>,
}

impl LoginAttempt {
    fn is_current(&self, attempt: u64) -> bool {
        self.id.load(Ordering::Acquire) == attempt
    }

    pub fn reset(&self, attempt: u64) {
        self.id.store(attempt, Ordering::Release);
        self.handoff.lock().unwrap().take();
    }
}

impl SyncUi {
    fn reset_oauth(&mut self) {
        self.auth_attempt += 1;
        self.worker.oauth.reset(self.auth_attempt);
        let reconnect_required = self.oauth.reconnect_required;
        self.oauth = OAuthLinkState {
            reconnect_required,
            ..OAuthLinkState::default()
        };
    }

    pub(super) fn oauth_consent(&mut self, remote_first: bool) {
        if self.phase.is_waiting() || self.oauth.editing_link() || self.creating_branch {
            return;
        }
        self.reset_oauth();
        self.pairing.close();
        self.oauth.phase = OAuthPhase::ConsentReview;
        self.oauth.open_from_github_mode = remote_first;
    }

    pub(super) fn oauth_start(&mut self) -> Vec<Effect> {
        if self.oauth.phase != OAuthPhase::ConsentReview || self.phase.is_waiting() {
            return vec![];
        }
        self.oauth.phase = OAuthPhase::Starting;
        vec![Effect::StartOAuthLogin]
    }

    pub(super) fn oauth_cancel(&mut self) {
        if !self.oauth.editing_link() {
            self.reset_oauth();
            if self.oauth.reconnect_required {
                self.oauth.phase = OAuthPhase::NeedsReconnect;
            }
        }
    }

    pub(super) fn oauth_link_effect(
        &mut self,
        folder: Option<PathBuf>,
        allow_target_change: bool,
    ) -> Option<Effect> {
        if self.oauth.phase != OAuthPhase::ReviewingLink
            || !self.can_start_sync()
            || folder.is_some() != self.oauth.open_from_github_mode
        {
            return None;
        }
        let repo = self.oauth.selected_repo.clone()?;
        let branch = self.oauth.selected_branch.trim().to_owned();
        let account = self.oauth.account.clone()?;
        let credential_ref = self.oauth.credential_ref.clone()?;
        if let Err(message) = super::parse_target(&repo.full_name, &branch) {
            self.oauth.failure = Some(OAuthFailure::Local(message));
            return None;
        }
        self.oauth.phase = OAuthPhase::Linking;
        self.phase = Phase::Saving;
        Some(Effect::LinkOAuthTarget {
            selection: Box::new(LinkSelection {
                credential_ref,
                repo,
                branch,
                account,
                allow_target_change,
                remote_first: folder.is_some(),
            }),
            folder,
        })
    }

    pub(super) fn oauth_sign_out(&mut self, revoke_github: bool) -> Vec<Effect> {
        if !self.credential.uses_keyring() || !self.can_start_sync() {
            return vec![];
        }
        self.reset_oauth();
        self.phase = Phase::Saving;
        self.oauth.phase = OAuthPhase::SigningOut;
        vec![Effect::SignOutOAuth { revoke_github }]
    }

    pub(super) fn apply_oauth(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::OAuthUrlReady(OAuthPhase::WaitingForBrowser {
                mut authorize_url,
                handoff_id,
            }) if self.oauth.phase == OAuthPhase::Starting => {
                if self.oauth.choose_account
                    && authorize_url.starts_with("https://github.com/login/oauth/authorize?")
                    && !authorize_url.split_once('?').is_some_and(|(_, query)| {
                        query.split('&').any(|part| part.starts_with("prompt="))
                    })
                {
                    authorize_url.push_str("&prompt=select_account");
                }
                self.oauth.phase = OAuthPhase::WaitingForBrowser {
                    authorize_url,
                    handoff_id,
                };
                self.oauth.browser_pending = true;
                vec![Effect::PollOAuthPickup]
            }
            Event::OAuthPickupPending
                if matches!(self.oauth.phase, OAuthPhase::WaitingForBrowser { .. }) =>
            {
                vec![Effect::PollOAuthPickup]
            }
            Event::OAuthSignedIn {
                user,
                credential_ref,
                scopes: _,
            } if matches!(self.oauth.phase, OAuthPhase::WaitingForBrowser { .. }) => {
                self.oauth.account = Some(user.clone());
                self.oauth.credential_ref = Some(credential_ref.clone());
                self.oauth.phase = OAuthPhase::LoadingRepos;
                vec![Effect::ListOAuthRepos {
                    credential_ref,
                    account_id: user.id,
                }]
            }
            Event::OAuthReposLoaded(PrivateRepoList {
                repos,
                skipped_public,
                skipped_archived,
                org_restricted,
            }) if self.oauth.phase == OAuthPhase::LoadingRepos => {
                self.oauth.repos = repos;
                self.oauth.skipped_public = skipped_public;
                self.oauth.skipped_archived = skipped_archived;
                self.oauth.org_restricted = org_restricted;
                let prior = self.oauth.account.as_ref().and_then(|account| {
                    (!self.oauth.open_from_github_mode
                        && self.credential.account_id == Some(account.id))
                    .then(|| {
                        self.oauth.repos.iter().find(|repo| {
                            repo.full_name
                                .eq_ignore_ascii_case(&self.credential.repository)
                        })
                    })
                    .flatten()
                    .cloned()
                });
                if let Some(repo) = prior {
                    self.oauth.select(repo);
                    self.oauth
                        .selected_branch
                        .clone_from(&self.credential.branch);
                } else {
                    self.oauth.phase = OAuthPhase::SelectingRepo;
                }
                vec![]
            }
            Event::OAuthRepoCreated(repo) if self.oauth.phase == OAuthPhase::CreatingRepo => {
                self.oauth.repos.push(repo.clone());
                self.oauth.select(repo);
                vec![]
            }
            Event::OAuthLinked { credential, folder } => {
                self.oauth = OAuthLinkState::default();
                self.phase = if self.credential.is_linked() {
                    Phase::Idle
                } else {
                    Phase::SignedOut
                };
                if let Some(folder) = folder {
                    self.oauth.open_folder = Some(folder);
                    vec![]
                } else {
                    self.apply(Event::TokenStored(credential))
                }
            }
            Event::OAuthSignedOut => {
                self.oauth = OAuthLinkState::default();
                self.apply(Event::Forgotten(Ok(())))
            }
            Event::OAuthFailed(failure) => {
                if failure == OAuthFailure::NeedsReconnect
                    && self.credential.uses_keyring()
                    && (self.oauth.phase == OAuthPhase::SigningOut
                        || self.oauth.credential_ref == self.credential.credential_ref)
                {
                    self.oauth.reconnect_required = true;
                }
                if self.oauth.editing_link() {
                    self.phase = if self.credential.is_linked() {
                        Phase::Idle
                    } else {
                        Phase::SignedOut
                    };
                }
                self.oauth.fail(failure);
                vec![]
            }
            Event::OAuthRuntimeReconnect {
                credential_ref,
                generation,
            } => {
                if self.credential.credential_ref.as_deref() == Some(&credential_ref)
                    && generation == self.worker.credential.generation()
                {
                    self.oauth.reconnect_required = true;
                    if matches!(
                        self.oauth.phase,
                        OAuthPhase::Idle | OAuthPhase::NeedsReconnect
                    ) {
                        self.oauth.fail(OAuthFailure::NeedsReconnect);
                    }
                }
                vec![]
            }
            _ => vec![],
        }
    }
}

fn auth_client(http: ReqwestHttp) -> Result<AuthServiceClient<ReqwestHttp>, OAuthFailure> {
    Ok(AuthServiceClient::new(
        http,
        auth_service_url().map_err(OAuthFailure::Local)?,
    )?)
}

pub(super) fn desktop_http<'a>(
    credential_ref: Option<&'a str>,
    account_id: Option<u64>,
) -> Result<OAuthHttp<'a, ReqwestHttp>, OAuthFailure> {
    let http = http().map_err(OAuthFailure::Remote)?;
    let auth = credential_ref
        .map(|_| auth_client(http.clone()))
        .transpose()?;
    Ok(OAuthHttp::new(
        http,
        auth,
        &DESKTOP_STORE,
        &DESKTOP_REFRESH,
        credential_ref,
        account_id,
    ))
}

async fn pickup<H: HttpClient>(
    auth: &AuthServiceClient<H>,
    http: H,
    handoff: &DesktopHandoff,
    store: &dyn SecretStore,
    coordinator: &RefreshCoordinator,
    active: impl FnOnce() -> bool,
) -> Result<Option<Event>, OAuthFailure> {
    match auth.poll_desktop_pickup(handoff).await? {
        DesktopPickupPoll::Pending => Ok(Some(Event::OAuthPickupPending)),
        DesktopPickupPoll::Declined => Err(OAuthFailure::Declined),
        DesktopPickupPoll::Expired => Err(OAuthFailure::Expired),
        DesktopPickupPoll::Ready(bundle) => {
            let user = match &bundle.user {
                Some(user) => user.clone(),
                None => {
                    GithubClient::new(http, bundle.access_token.clone())
                        .user()
                        .await?
                }
            };
            let scopes = bundle.scopes.clone();
            let reference = coordinator
                .store_pickup(store, bundle, &user, active)
                .await?;
            Ok(reference.map(|credential_ref| Event::OAuthSignedIn {
                user,
                credential_ref,
                scopes,
            }))
        }
    }
}

pub(super) fn spawn_job(
    worker: Worker,
    attempt: u64,
    root: Option<PathBuf>,
    credential: core_config::GithubCredential,
    effect: Effect,
) {
    let task = worker.clone();
    let delay = if effect == Effect::PollOAuthPickup {
        Duration::from_secs(2)
    } else {
        Duration::ZERO
    };
    let result = rune::task::spawn_after("margen-sync-oauth", delay, move || {
        if !task.oauth.is_current(attempt) {
            return;
        }
        let result = blocking(run_job(
            &task,
            attempt,
            root.as_deref(),
            &credential,
            effect,
        ))
        .map_err(OAuthFailure::Local)
        .and_then(|result| result);
        let terminal = !matches!(
            result,
            Ok(Some(Event::OAuthUrlReady(_) | Event::OAuthPickupPending))
        );
        if terminal && task.oauth.is_current(attempt) {
            let mut handoff = task.oauth.handoff.lock().unwrap();
            if task.oauth.is_current(attempt) {
                handoff.take();
            }
        }
        match result {
            Ok(Some(event)) => task.deliver_event(Some(attempt), event),
            Err(failure) => task.deliver_event(Some(attempt), Event::OAuthFailed(failure)),
            Ok(None) => {}
        }
    });
    if let Err(error) = result {
        worker.deliver_event(
            Some(attempt),
            Event::OAuthFailed(OAuthFailure::Local(error.to_string())),
        );
    }
}

async fn run_job(
    worker: &Worker,
    attempt: u64,
    root: Option<&Path>,
    credential: &core_config::GithubCredential,
    effect: Effect,
) -> Result<Option<Event>, OAuthFailure> {
    let event = match effect {
        Effect::StartOAuthLogin => {
            let auth = auth_client(http().map_err(OAuthFailure::Remote)?)?;
            let started = Instant::now();
            let handoff = auth
                .start_desktop_login(random_verifier().map_err(OAuthFailure::Local)?)
                .await?;
            let deadline = started + Duration::from_secs(handoff.expires_in.min(900));
            let phase = OAuthPhase::WaitingForBrowser {
                authorize_url: handoff.authorize_url.clone(),
                handoff_id: handoff.handoff_id.clone(),
            };
            let mut slot = worker.oauth.handoff.lock().unwrap();
            if !worker.oauth.is_current(attempt) {
                return Ok(None);
            }
            *slot = Some((handoff, deadline));
            Event::OAuthUrlReady(phase)
        }
        Effect::PollOAuthPickup => {
            let Some((handoff, deadline)) = worker.oauth.handoff.lock().unwrap().clone() else {
                return Ok(None);
            };
            if Instant::now() >= deadline {
                return Err(OAuthFailure::Expired);
            }
            let http = http().map_err(OAuthFailure::Remote)?;
            let auth = auth_client(http.clone())?;
            let result = pickup(
                &auth,
                http,
                &handoff,
                &DESKTOP_STORE,
                &DESKTOP_REFRESH,
                || worker.oauth.is_current(attempt) && Instant::now() < deadline,
            )
            .await?;
            if Instant::now() >= deadline
                && matches!(result, None | Some(Event::OAuthPickupPending))
            {
                return Err(OAuthFailure::Expired);
            }
            return Ok(result);
        }
        Effect::ListOAuthRepos {
            credential_ref,
            account_id,
        } => {
            let transport = desktop_http(Some(&credential_ref), Some(account_id))?;
            let result = super::connect::list_private_repos(&transport).await;
            if transport.needs_reconnect() {
                return Err(OAuthFailure::NeedsReconnect);
            }
            Event::OAuthReposLoaded(result?)
        }
        Effect::CreateOAuthPrivateRepo {
            credential_ref,
            account_id,
            name,
            description,
        } => {
            let transport = desktop_http(Some(&credential_ref), Some(account_id))?;
            let result = super::connect::create_private_repo(
                &transport,
                &CreateRepoRequest { name, description },
            )
            .await;
            if transport.needs_reconnect() {
                return Err(OAuthFailure::NeedsReconnect);
            }
            Event::OAuthRepoCreated(result?)
        }
        Effect::LinkOAuthTarget { selection, folder } => {
            let root = folder
                .as_deref()
                .or(root)
                .ok_or_else(|| OAuthFailure::Local("Choose a vault folder".into()))?;
            let transport =
                desktop_http(Some(&selection.credential_ref), Some(selection.account.id))?;
            let checked = super::connect::verify_private_repo(
                &transport,
                &selection.repo.full_name,
                &selection.branch,
            )
            .await;
            if transport.needs_reconnect() {
                return Err(OAuthFailure::NeedsReconnect);
            }
            let mut selection = *selection;
            let checked = checked?;
            if !checked
                .full_name
                .eq_ignore_ascii_case(&selection.repo.full_name)
            {
                return Err(OAuthFailure::Local(
                    "The repository changed during review; select it again".into(),
                ));
            }
            selection.repo = checked;
            let secret = DESKTOP_STORE
                .load(&selection.credential_ref)
                .map_err(OAuthFailure::Keyring)?
                .ok_or(OAuthFailure::NeedsReconnect)?;
            if !worker.oauth.is_current(attempt) {
                return Ok(None);
            }
            let linked = worker.credential.link_oauth(root, &secret, &selection)?;
            Event::OAuthLinked {
                credential: linked,
                folder,
            }
        }
        Effect::SignOutOAuth { revoke_github } => {
            let root = root.ok_or_else(|| OAuthFailure::Local("No vault is open".into()))?;
            let key = credential
                .credential_ref
                .as_deref()
                .ok_or(OAuthFailure::NeedsReconnect)?;
            if revoke_github {
                let auth = auth_client(http().map_err(OAuthFailure::Remote)?)?;
                DESKTOP_REFRESH
                    .resolve(&DESKTOP_STORE, &auth, key, None, engine::unix_now())
                    .await?;
                let _lock = DESKTOP_REFRESH.0.lock().await;
                let secret = DESKTOP_STORE
                    .load(key)
                    .map_err(OAuthFailure::Keyring)?
                    .ok_or(OAuthFailure::NeedsReconnect)?;
                if secret.account_id != credential.account_id {
                    return Err(OAuthFailure::NeedsReconnect);
                }
                auth.revoke_desktop_grant(&Token::new(secret.access_token))
                    .await?;
                DESKTOP_STORE.delete(key).map_err(OAuthFailure::Keyring)?;
            } else {
                DESKTOP_REFRESH.delete(&DESKTOP_STORE, key).await?;
            }
            worker
                .credential
                .forget(root)
                .map_err(OAuthFailure::Local)?;
            Event::OAuthSignedOut
        }
        _ => unreachable!("only OAuth jobs use this worker"),
    };
    Ok(Some(event))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::{Value, json};

    use super::*;
    use crate::sync::keyring::MemorySecretStore;

    fn response(status: u16, body: Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: vec![],
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    fn initial_secret() -> StoredOAuthSecret {
        StoredOAuthSecret {
            access_token: "old-access".into(),
            refresh_token: Some("old-refresh".into()),
            expires_at: None,
            refresh_expires_at: None,
            account_id: Some(42),
            login: Some("octocat".into()),
            scopes: vec!["repo".into()],
        }
    }

    #[derive(Default)]
    struct RefreshApi {
        refreshes: AtomicUsize,
        requests: AtomicUsize,
        revoked: bool,
    }

    impl HttpClient for &RefreshApi {
        async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            if request.url.ends_with("/desktop/refresh") {
                let body: Value = serde_json::from_slice(&request.body.unwrap()).unwrap();
                assert_eq!(body["refresh_token"], "old-refresh");
                self.refreshes.fetch_add(1, Ordering::Relaxed);
                tokio::task::yield_now().await;
                return Ok(if self.revoked {
                    response(
                        401,
                        json!({"error": "invalid_grant", "detail": "old-refresh"}),
                    )
                } else {
                    response(
                        200,
                        json!({"access_token": "new-access", "refresh_token": "new-refresh", "expires_in": 600}),
                    )
                });
            }
            assert_eq!(request.url, "https://api.github.com/user");
            self.requests.fetch_add(1, Ordering::Relaxed);
            let authorization = request
                .headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("authorization"))
                .unwrap();
            Ok(if authorization.1 == "Bearer new-access" {
                response(200, json!({"id": 42, "login": "octocat"}))
            } else {
                assert_eq!(authorization.1, "Bearer old-access");
                response(401, json!({"message": "old-access"}))
            })
        }
    }

    #[test]
    fn pkce_verifiers_are_os_random_and_base64url_without_padding() {
        assert_eq!(
            encode_verifier([255; 32]),
            URL_SAFE_NO_PAD.encode([255; 32])
        );
        let verifiers: std::collections::BTreeSet<_> =
            (0..16).map(|_| random_verifier().unwrap()).collect();
        assert_eq!(verifiers.len(), 16);
        for verifier in verifiers {
            assert_eq!(verifier.len(), 43);
            assert_eq!(URL_SAFE_NO_PAD.decode(verifier).unwrap().len(), 32);
        }
    }

    #[tokio::test]
    async fn concurrent_rejections_refresh_only_once_and_persist_both_rotated_tokens() {
        let api = RefreshApi::default();
        let auth = AuthServiceClient::new(&api, "http://localhost").unwrap();
        let store = MemorySecretStore::default();
        store.save("ref", &initial_secret()).unwrap();
        let coordinator = RefreshCoordinator::default();
        let (a, b) = tokio::join!(
            coordinator.resolve(&store, &auth, "ref", Some("old-access"), 500),
            coordinator.resolve(&store, &auth, "ref", Some("old-access"), 500),
        );
        let rotated = a.unwrap();
        assert_eq!(rotated, b.unwrap());
        assert_eq!(rotated.access_token, "new-access");
        assert_eq!(rotated.refresh_token.as_deref(), Some("new-refresh"));
        assert_eq!(store.load("ref").unwrap(), Some(rotated));
        assert_eq!(api.refreshes.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn a_github_rejection_retries_the_request_with_the_rotated_access_token() {
        let api = RefreshApi::default();
        let auth = AuthServiceClient::new(&api, "http://localhost").unwrap();
        let store = MemorySecretStore::default();
        store.save("ref", &initial_secret()).unwrap();
        let coordinator = RefreshCoordinator::default();
        let http = OAuthHttp::new(
            &api,
            Some(auth),
            &store,
            &coordinator,
            Some("ref"),
            Some(42),
        );
        let client = GithubClient::new(&http, Token::new(""));
        assert_eq!(client.user().await.unwrap().id, 42);
        assert!(!http.needs_reconnect());
        assert_eq!(api.requests.load(Ordering::Relaxed), 2);
        assert_eq!(api.refreshes.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn access_expiring_within_leeway_is_refreshed_before_a_github_request() {
        let api = RefreshApi::default();
        let auth = AuthServiceClient::new(&api, "http://localhost").unwrap();
        let store = MemorySecretStore::default();
        let mut secret = initial_secret();
        secret.expires_at = Some(engine::unix_now() + 60);
        store.save("ref", &secret).unwrap();
        let coordinator = RefreshCoordinator::default();
        let http = OAuthHttp::new(
            &api,
            Some(auth),
            &store,
            &coordinator,
            Some("ref"),
            Some(42),
        );
        assert_eq!(
            GithubClient::new(&http, Token::new(""))
                .user()
                .await
                .unwrap()
                .id,
            42
        );
        assert_eq!(api.requests.load(Ordering::Relaxed), 1);
        assert_eq!(api.refreshes.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn revoked_refresh_requires_reconnect_and_keeps_the_link() {
        let api = RefreshApi {
            revoked: true,
            ..RefreshApi::default()
        };
        let auth = AuthServiceClient::new(&api, "http://localhost").unwrap();
        let store = MemorySecretStore::default();
        let secret = initial_secret();
        let key = super::super::keyring::credential_ref_for_account(42);
        store.save(&key, &secret).unwrap();
        let root = tempfile::tempdir().unwrap();
        let link = core_config::GithubCredential {
            auth_kind: core_config::GithubAuthKind::OAuthKeyring,
            credential_ref: Some(key.clone()),
            account_id: Some(42),
            repository: "octocat/notes".into(),
            ..Default::default()
        };
        engine::write_credential(root.path(), &link).unwrap();
        std::fs::write(root.path().join("Pending.md"), "queued edit").unwrap();
        let coordinator = RefreshCoordinator::default();
        let http = OAuthHttp::new(&api, Some(auth), &store, &coordinator, Some(&key), Some(42));
        let client = GithubClient::new(&http, Token::new(""));
        let error = client.user().await.unwrap_err();
        assert!(http.needs_reconnect());
        assert!(error.to_string().contains("Reconnect"));
        assert!(!error.to_string().contains("old-"));
        assert_eq!(store.load(&key).unwrap(), Some(secret));
        assert_eq!(engine::read_credential(root.path()).unwrap(), link);
        assert_eq!(
            std::fs::read_to_string(root.path().join("Pending.md")).unwrap(),
            "queued edit"
        );
    }

    #[derive(Clone, Copy)]
    struct PickupApi(u16);

    impl HttpClient for PickupApi {
        async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            if request.url.ends_with("/auth/start") {
                let body: Value = serde_json::from_slice(&request.body.unwrap()).unwrap();
                assert_eq!(
                    body["handoff_challenge"],
                    core_github::s256_challenge(&"v".repeat(43))
                );
                return Ok(response(
                    200,
                    json!({"handoff_id": "handoff", "authorize_url": "https://github.com/login/oauth/authorize", "expires_in": 300}),
                ));
            }
            assert!(request.url.ends_with("/desktop/pickup"));
            let body: Value = serde_json::from_slice(&request.body.unwrap()).unwrap();
            assert_eq!(body["handoff_verifier"], "v".repeat(43));
            Ok(response(
                self.0,
                json!({"access_token": "first-access", "refresh_token": "first-refresh", "scope": "repo", "user": {"id": 42, "login": "octocat"}}),
            ))
        }
    }

    #[tokio::test]
    async fn pickup_stores_secrets_only_in_keyring_before_the_vault_is_linked() {
        let root = tempfile::tempdir().unwrap();
        let store = MemorySecretStore::default();
        let coordinator = RefreshCoordinator::default();
        let api = PickupApi(200);
        let auth = AuthServiceClient::new(api, "http://localhost").unwrap();
        let handoff = auth.start_desktop_login("v".repeat(43)).await.unwrap();
        let event = pickup(&auth, api, &handoff, &store, &coordinator, || true)
            .await
            .unwrap();
        let Some(Event::OAuthSignedIn {
            credential_ref,
            user,
            scopes,
        }) = event
        else {
            panic!("expected an account")
        };
        assert!(
            !root
                .path()
                .join(core_config::GITHUB_CREDENTIAL_PATH)
                .exists()
        );
        let secret = store.load(&credential_ref).unwrap().unwrap();
        assert_eq!(secret.access_token, "first-access");
        assert_eq!(secret.refresh_token.as_deref(), Some("first-refresh"));
        let repo: RepoInfo = serde_json::from_value(json!({"name": "notes", "full_name": "octocat/notes", "private": true, "default_branch": "journal"})).unwrap();
        let selection = LinkSelection {
            credential_ref,
            repo,
            branch: "journal".into(),
            account: user,
            allow_target_change: false,
            remote_first: false,
        };
        let link = super::super::CredentialGate::default()
            .link_oauth(root.path(), &secret, &selection)
            .unwrap();
        assert_eq!(link.branch, "journal");
        assert_eq!(link.scopes, scopes);
        let file =
            std::fs::read_to_string(root.path().join(core_config::GITHUB_CREDENTIAL_PATH)).unwrap();
        assert!(!file.contains("token"));
        assert!(!file.contains("first-"));
    }

    #[tokio::test]
    async fn pending_declined_expired_and_cancelled_handoffs_do_not_store_credentials() {
        let store = MemorySecretStore::default();
        let coordinator = RefreshCoordinator::default();
        for (status, expected) in [
            (202, Ok(Some(Event::OAuthPickupPending))),
            (403, Err(OAuthFailure::Declined)),
            (410, Err(OAuthFailure::Expired)),
            (200, Ok(None)),
        ] {
            let api = PickupApi(status);
            let auth = AuthServiceClient::new(api, "http://localhost").unwrap();
            let handoff = auth.start_desktop_login("v".repeat(43)).await.unwrap();
            let result = pickup(&auth, api, &handoff, &store, &coordinator, || false).await;
            assert_eq!(result, expected);
        }
        assert_eq!(store.load("gh-oauth-42").unwrap(), None);
    }
}
