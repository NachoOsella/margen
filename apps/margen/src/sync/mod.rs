//! The GitHub sync panel: sign in, watch the local change count, and run one sync at a time.
//!
//! The window never waits on the network. [`SyncUi`] is a small state machine: it takes an event
//! from a task thread and returns the [`Effect`]s the shell should start, so the panel repaints
//! from memory and every request, disk walk and sync happens on a task thread. The same machine
//! is what the tests drive, without a socket or a vault.
//!
//! Besides the connection, the panel reports the token's pairing scope, creates a branch the
//! target fields name, and shows the active note's version history with a guarded restore. Every
//! one of those requests also runs on a task thread.
//!
//! The credential lives in `.app/local/github.toml` ([`core_config::GITHUB_CREDENTIAL_PATH`]),
//! a reserved tree the sync planner never uploads. Nothing here logs it: every error is passed
//! through [`redact::redacted`] before it reaches the panel, and the credential's own `Debug`
//! redacts the token.
//!
//! # One sync at a time
//!
//! A running sync holds [`Phase::Running`], and [`SyncUi::request_sync`] returns no effect while
//! it does. Signing out, signing in again and changing the target are refused in the same state,
//! so a batch is never built on a credential that changed under it.

mod connect;
mod engine;
mod history;
#[allow(
    dead_code,
    reason = "memory keyring is available for headless integrations"
)]
pub mod keyring;
mod oauth;
mod redact;
pub mod strings;
pub mod view;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_config::{GithubAuthKind, GithubCredential, commands as ids};
use core_github::{DeviceCode, PairingScopeReport, Repo, Token, TokenPoll};

use connect::BranchError;
use core_vault::{LocalFs, Storage, VaultPath};
use history::{HistoryEntry, NoteBytes, RestoreBlocker, RestoreError, Version, VersionError};
use rune::{TextEdit, Tx};
use strings::Label;

use crate::State;
use crate::commands::Command;

pub use engine::{PendingChanges, Progress, SyncSummary};
pub use oauth::{LinkSelection, OAuthFailure, OAuthLinkState, OAuthPhase};

/// The environment variable that overrides the GitHub OAuth app's public client id.
///
/// The Margen GitHub App's public client id ships with the build, so sign-in needs no
/// configuration. This variable stays for development and for a deployment that registers its
/// own App.
pub const CLIENT_ID_VARIABLE: &str = "MARGEN_GITHUB_CLIENT_ID";
const APP_CLIENT_ID_VARIABLE: &str = "MARGEN_GITHUB_APP_CLIENT_ID";

/// The public client id of the Margen GitHub App ([`margen-notes`](https://github.com/settings/apps/margen-notes)).
///
/// A client id is public: the device flow has no client secret, so the app can ship with it and
/// the sign-in button works on a fresh install. `MARGEN_GITHUB_APP_CLIENT_ID` overrides it at
/// build time or in the environment.
const BUNDLED_APP_CLIENT_ID: &str = "Iv23liwbLzieDarKFkEM";
const DEVICE_PAGE: &str = "https://github.com/login/device";
const INSTALL_PAGE: &str = "https://github.com/apps/margen-notes/installations/new";
const NEW_REPO_PAGE: &str = "https://github.com/new";
const NEW_TOKEN_PAGE: &str = "https://github.com/settings/personal-access-tokens/new";
pub const AUTO_PUSH_DEBOUNCE_SECS: f64 = 30.0;
pub const REMOTE_POLL_INTERVAL_SECS: f64 = 60.0;
const RETRY_DELAYS_SECS: [f64; 4] = [30.0, 60.0, 120.0, 300.0];
const REF_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[allow(
    dead_code,
    reason = "the status bar consumes this when it is wired to auto-sync"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncStatus {
    Disconnected,
    Ready,
    Synced,
    Pending(usize),
    Attention,
    Syncing,
    Conflict(usize),
    Offline,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    #[allow(dead_code, reason = "selected by the conflict panel when wired")]
    KeepOriginal,
    KeepConflictCopy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConflictView {
    pub open: bool,
    pub original_path: String,
    pub copy_path: String,
    pub loading: bool,
    pub resolving: bool,
    pub diff: Vec<core_sync::DiffLine>,
    pub original_bytes: Option<Vec<u8>>,
    pub copy_bytes: Option<Vec<u8>>,
    pub error: Option<String>,
    pub notice: Option<String>,
}

/// Scopes the device flow asks for: read and write access to the vault's private repository.
const SCOPES: &[&str] = &["repo"];

/// What the panel is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No token: the panel offers the device flow.
    SignedOut,
    /// Asking GitHub for a device code.
    RequestingCode,
    /// Waiting for the code to be typed at the verification page.
    Awaiting,
    /// Reading the vault's saved connection.
    LoadingLink,
    /// Checking or writing the credential or the target.
    Saving,
    /// Signed in and ready.
    Idle,
    /// A sync is running.
    Running,
    /// The last sync stopped.
    Failed,
}

impl Phase {
    /// Whether a sync is in flight.
    pub fn is_running(self) -> bool {
        self == Self::Running
    }

    /// Whether the device flow or a write is under way.
    pub fn is_waiting(self) -> bool {
        matches!(
            self,
            Self::LoadingLink | Self::RequestingCode | Self::Awaiting | Self::Saving
        )
    }

    /// The state line the panel leads with.
    pub fn title(self) -> &'static str {
        match self {
            Self::SignedOut => Label::StatusDisconnected.text(),
            Self::RequestingCode => Label::ContactingGitHub.text(),
            Self::Awaiting => Label::WaitingAuthorization.text(),
            Self::LoadingLink => Label::LoadingLink.text(),
            Self::Saving => Label::SavingConnection.text(),
            Self::Idle => Label::Connected.text(),
            Self::Running => Label::Syncing.text(),
            Self::Failed => Label::SyncStopped.text(),
        }
    }
}

/// What the pairing-scope check reported, as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// The token has not been checked on this target yet.
    #[default]
    Unknown,
    /// A worker is asking GitHub for the repository permissions and the token's scopes.
    Checking,
    /// The last check finished; the value is safe to describe in the panel.
    Checked(PairingScopeReport),
}

/// The note-history view inside the sync panel.
///
/// The panel shows the commit list, one selected version's diff, and the restore action. The
/// fields are plain data so a task thread can deliver one answer without touching the UI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteHistory {
    /// Whether the panel is showing history instead of the connection.
    pub open: bool,
    /// The note the history belongs to.
    pub path: String,
    /// Whether the commit list request is in flight.
    pub loading: bool,
    /// Commits that touched the note, newest first.
    pub entries: Vec<HistoryEntry>,
    /// A redacted failure for the commit list.
    pub error: Option<String>,
    /// The commit whose version is selected.
    pub selected: Option<String>,
    /// Whether the selected version is being read.
    pub reading: bool,
    /// The selected version's diff and bytes, once loaded.
    pub version: Option<Version>,
    /// A failure while reading the selected version.
    pub version_error: Option<VersionError>,
    /// Whether a restore write is in flight.
    pub restoring: bool,
    /// A redacted notice, such as the commit a restore came from.
    pub notice: Option<String>,
}

impl NoteHistory {
    /// Leaves the history view and forgets everything it loaded.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// The SHA shown in the restore notice, when a version is selected.
    pub fn selected_short(&self) -> Option<&str> {
        self.selected.as_deref().map(history::short_sha)
    }
}

/// The pairing view inside the sync panel: the address Margen Web opens and the QR code.
///
/// Nothing here holds the pairing link or the token. The matrix is built from the stored
/// credential each time the panel paints, so closing the view leaves no copy of the credential
/// behind in the UI state, and the address field stays editable for a local build of Margen Web.
#[derive(Clone, Default, PartialEq)]
pub struct PairingView {
    /// Whether the panel is showing the pairing view instead of the connection.
    pub open: bool,
    /// The address the link opens, editable.
    pub web_url: TextEdit,
    /// A localized, redacted failure.
    pub error: Option<String>,
}

impl std::fmt::Debug for PairingView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingView")
            .field("open", &self.open)
            .field("web_url_len", &self.web_url.text.len())
            .field("error", &self.error)
            .finish()
    }
}

impl PairingView {
    /// A closed view pointing at the default address, or at `MARGEN_WEB_URL` when it is valid.
    fn new() -> Self {
        let configured = std::env::var("MARGEN_WEB_URL").ok();
        let valid = configured
            .as_deref()
            .filter(|url| core_github::validate_base_url(url).is_ok());
        Self {
            open: false,
            web_url: edit_of(valid.unwrap_or(core_github::DEFAULT_MARGEN_WEB_URL)),
            error: None,
        }
    }

    /// Leaves the view and forgets its failure, keeping the address the person typed.
    fn close(&mut self) {
        self.open = false;
        self.error = None;
    }
}

/// How far the local change count has got.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Pending {
    /// Not counted yet.
    #[default]
    Unknown,
    /// A task thread is walking the vault.
    Counting,
    /// The count from the last scan.
    Known(PendingChanges),
    /// The scan failed.
    Failed,
}

/// An event from a task thread, or from a button.
///
/// `Debug` is safe to print: a credential it carries redacts its token.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The device file was read.
    LinkLoaded(Result<GithubCredential, String>),
    /// GitHub issued a device code.
    CodeReceived(DeviceCode),
    /// The device code request failed.
    CodeFailed(String),
    /// GitHub answered one poll.
    Polled(TokenPoll),
    /// A poll request failed.
    PollFailed(String),
    /// The token was verified and written. The credential is the one now on disk, with the
    /// account login, so the live state and the file are replaced together.
    TokenStored(GithubCredential),
    /// The token could not be verified or written.
    TokenStoreFailed(String),
    /// The target was written.
    LinkSaved(Result<(), String>),
    /// The credential file was removed.
    Forgotten(Result<(), String>),
    /// The vault walk finished.
    Scanned(PendingChanges),
    /// The vault walk failed.
    ScanFailed(String),
    /// A sync reached a new step.
    SyncProgress(engine::Progress),
    /// A sync finished.
    Synced(Box<SyncSummary>),
    /// A sync stopped.
    SyncFailed(String),
    RemoteChecked {
        head: Option<String>,
        etag: Option<String>,
        not_modified: bool,
    },
    RemoteCheckFailed(String),
    ConflictLoaded {
        copy_path: String,
        result: Result<engine::ConflictSnapshot, String>,
    },
    ConflictResolved {
        copy_path: String,
        result: Result<(), String>,
    },
    /// A sync stopped because the repository is public and not yet confirmed.
    PublicRepository(String),
    /// The confirmation to upload to a public repository was written.
    PublicConfirmed(Result<(), String>),
    /// The pairing-scope check finished.
    ScopeChecked(Result<PairingScopeReport, String>),
    /// The note's commit list was read.
    HistoryLoaded {
        /// The note the request named, so a stale answer is dropped.
        path: String,
        /// The commits, or a redacted failure.
        result: Result<Vec<HistoryEntry>, String>,
    },
    /// One historical version was read and diffed.
    HistoryVersionLoaded {
        /// The commit the answer belongs to.
        sha: String,
        /// The version, or a redacted failure.
        result: Result<Version, VersionError>,
    },
    /// A version was written back over the note.
    HistoryRestored(Result<(), RestoreError>),
    /// A branch was created on GitHub. The pair is the repository it was created in and the
    /// branch name, in that order.
    BranchCreated(Result<(String, String), BranchError>),
    OAuthUrlReady(OAuthPhase),
    OAuthPickupPending,
    OAuthSignedIn {
        user: core_github::User,
        credential_ref: String,
        scopes: Vec<String>,
    },
    OAuthReposLoaded(core_github::PrivateRepoList),
    OAuthRepoCreated(core_github::RepoInfo),
    OAuthLinked {
        credential: GithubCredential,
        folder: Option<PathBuf>,
    },
    OAuthSignedOut,
    OAuthFailed(OAuthFailure),
    OAuthRuntimeReconnect {
        credential_ref: String,
        generation: u64,
    },
}

/// Work the shell starts after [`SyncUi::apply`] returns.
///
/// Nothing below runs on the UI thread; each one becomes a task-thread request.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Ask GitHub for a device code.
    RequestCode,
    StartOAuthLogin,
    PollOAuthPickup,
    ListOAuthRepos {
        credential_ref: String,
        account_id: u64,
    },
    CreateOAuthPrivateRepo {
        credential_ref: String,
        account_id: u64,
        name: String,
        description: Option<String>,
    },
    LinkOAuthTarget {
        selection: Box<LinkSelection>,
        folder: Option<PathBuf>,
    },
    SignOutOAuth {
        revoke_github: bool,
    },
    /// Poll the current device code once, `after` seconds from now.
    Poll {
        /// Seconds to wait first.
        after: u64,
    },
    /// Verify the token, then write the credential.
    Store(GithubCredential),
    /// Write the credential, keeping the token it already has.
    Save(GithubCredential),
    /// Remove the credential file.
    Forget,
    /// Walk the vault and count local changes.
    Scan,
    /// Run one sync session.
    Sync(GithubCredential),
    CheckRemote {
        credential: GithubCredential,
        etag: Option<String>,
    },
    #[allow(dead_code, reason = "requested by the conflict panel when wired")]
    LoadConflict {
        original_path: String,
        copy_path: String,
    },
    #[allow(dead_code, reason = "requested by the conflict panel when wired")]
    ResolveConflict {
        choice: ConflictChoice,
        original_path: String,
        copy_path: String,
        expected_original_bytes: NoteBytes,
        copy_bytes: NoteBytes,
    },
    /// Remember that this vault may upload to the named public repository.
    ConfirmPublic(String),
    /// Check the token's pairing scope against the target repository.
    CheckScope,
    /// List the commits that touched the note at `path`.
    NoteHistory {
        /// Vault-relative note path.
        path: String,
    },
    /// Read one commit's version and diff it against `current`.
    HistoryVersion {
        /// Vault-relative note path.
        path: String,
        /// The commit to read.
        sha: String,
        /// The note text the panel diffed against.
        current: NoteBytes,
    },
    /// Write a historical version over the note.
    RestoreVersion {
        /// Vault-relative note path.
        path: String,
        /// The bytes the editor last saved, which the file must still hold.
        expected: NoteBytes,
        /// The historical bytes to write.
        content: NoteBytes,
    },
    /// Create the branch the target fields name, at the default branch's head.
    CreateBranch {
        /// `owner/name` from the repository field.
        repository: String,
        /// The branch to create.
        branch: String,
    },
}

/// The sync panel's state.
pub struct SyncUi {
    /// Whether the panel is on screen.
    pub open: bool,
    /// The state machine's current phase.
    pub phase: Phase,
    pub oauth: OAuthLinkState,
    /// The OAuth picker's text inputs, mirrored into [`OAuthLinkState`].
    pub oauth_fields: OAuthFields,
    /// The GitHub link: repository, branch, account and token.
    credential: GithubCredential,
    /// Local changes waiting to be pushed.
    pub pending: Pending,
    /// The redacted error to show.
    pub error: Option<String>,
    /// A notice about a connection action.
    pub notice: Option<String>,
    last_summary: Option<SyncSummary>,
    progress: engine::Progress,
    /// The public repository waiting for the person's confirmation.
    pub public_repository: Option<String>,
    /// What the pairing-scope check reported for the stored token.
    pub scope: Scope,
    /// A redacted failure from the scope check.
    pub scope_error: Option<String>,
    /// Whether the branch-creation request is in flight.
    pub creating_branch: bool,
    /// The note-history view inside the panel.
    pub history: NoteHistory,
    /// The pairing view inside the panel.
    pub pairing: PairingView,
    /// Set when the last sync changed files in the vault, so the app reloads its tree and index.
    refresh_wanted: bool,
    /// Unresolved conflict copies reported by sync.
    pub copies: Vec<String>,
    pub conflict: ConflictView,
    pub auto_sync: bool,
    clock: f64,
    idle_push_at: Option<f64>,
    next_poll_at: f64,
    last_etag: Option<String>,
    last_remote_head: Option<String>,
    poll_in_flight: bool,
    discard_poll: bool,
    remote_sync_pending: bool,
    retry_count: usize,
    backoff_until: f64,
    scan_wanted: bool,
    offline: bool,
    sync_error: Option<String>,
    /// The code the person types at GitHub's device authorization page.
    pub user_code: Option<String>,
    code_copied: bool,
    /// Repository field, committed on Return.
    pub repository_field: TextEdit,
    /// Branch field, committed on Return.
    pub branch_field: TextEdit,
    pub pat_field: TextEdit,
    /// The clock the last-sync line is relative to.
    pub now: u64,
    /// The device code being polled. Its own `Debug` redacts the secret half.
    code: Option<DeviceCode>,
    /// Seconds between polls, raised when GitHub asks to slow down.
    interval: u64,
    /// Rejects answers that belonged to an earlier code request, even after a retry.
    auth_attempt: u64,
    /// Where the credential file lives.
    root: Option<PathBuf>,
    /// Whether this run may read the network or write the vault.
    persist: bool,
    previous_focus: Option<String>,
    worker: Worker,
}

impl Default for SyncUi {
    fn default() -> Self {
        Self::new()
    }
}

/// The editable inputs of the OAuth link flow. Typing writes through to [`OAuthLinkState`];
/// [`SyncUi::sync_oauth_fields`] rebuilds an input when the state changed underneath it.
#[derive(Default)]
pub struct OAuthFields {
    pub query: TextEdit,
    pub branch: TextEdit,
    pub repo_name: TextEdit,
    pub repo_description: TextEdit,
    /// The destination folder typed for Open from GitHub.
    pub folder: TextEdit,
    /// Whether the create-a-private-repository form is expanded.
    pub create_open: bool,
}

impl SyncUi {
    /// Brings the OAuth inputs back in line with the link state after a reset or a selection.
    pub fn sync_oauth_fields(&mut self) {
        let oauth = &self.oauth;
        let fields = &mut self.oauth_fields;
        for (edit, value) in [
            (&mut fields.query, &oauth.repo_query),
            (&mut fields.branch, &oauth.selected_branch),
            (&mut fields.repo_name, &oauth.new_repo_name),
            (&mut fields.repo_description, &oauth.new_repo_description),
        ] {
            if edit.text != *value {
                *edit = edit_of(value);
            }
        }
        if matches!(oauth.phase, OAuthPhase::Idle | OAuthPhase::NeedsReconnect) {
            fields.create_open = false;
            if !fields.folder.text.is_empty() {
                fields.folder = TextEdit::default();
            }
        }
    }
}

fn edit_of(value: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.replace_text(value);
    edit
}

impl SyncUi {
    /// An empty panel with no vault attached.
    pub fn new() -> Self {
        let credential = GithubCredential::default();
        Self {
            open: false,
            phase: Phase::SignedOut,
            oauth: OAuthLinkState::default(),
            oauth_fields: OAuthFields::default(),
            repository_field: edit_of(&credential.repository),
            branch_field: edit_of(&credential.branch),
            pat_field: TextEdit::default().secure(),
            credential,
            pending: Pending::Unknown,
            error: None,
            notice: None,
            last_summary: None,
            progress: engine::Progress::ReadingVault,
            public_repository: None,
            scope: Scope::Unknown,
            scope_error: None,
            creating_branch: false,
            history: NoteHistory::default(),
            pairing: PairingView::new(),
            refresh_wanted: false,
            copies: Vec::new(),
            conflict: ConflictView::default(),
            auto_sync: true,
            clock: 0.0,
            idle_push_at: None,
            next_poll_at: 0.0,
            last_etag: None,
            last_remote_head: None,
            poll_in_flight: false,
            discard_poll: false,
            remote_sync_pending: false,
            retry_count: 0,
            backoff_until: 0.0,
            scan_wanted: false,
            offline: false,
            sync_error: None,
            user_code: None,
            code_copied: false,
            now: engine::unix_now(),
            code: None,
            interval: 5,
            auth_attempt: 0,
            root: None,
            persist: false,
            previous_focus: None,
            worker: Worker::default(),
        }
    }

    /// The worker that delivers task-thread events to `State::poll_sync`.
    pub fn worker(&self) -> Worker {
        self.worker.clone()
    }

    /// Points the panel at a vault and asks the task thread for the stored link.
    ///
    /// `persist` is false for headless runs and tests: nothing is read, written or fetched, and
    /// the panel shows only what the caller sets.
    pub fn attach(&mut self, root: PathBuf, persist: bool) {
        self.root = Some(root.clone());
        self.persist = persist;
        self.auth_attempt += 1;
        self.worker.oauth.reset(self.auth_attempt);
        self.oauth = OAuthLinkState::default();
        self.worker = self.worker.fresh();
        self.poll_in_flight = false;
        self.idle_push_at = None;
        self.set_credential(GithubCredential::default());
        self.phase = if persist {
            Phase::LoadingLink
        } else {
            Phase::SignedOut
        };
        self.pat_field.replace_text("");
        self.clear_code();
        self.pending = Pending::Unknown;
        self.scan_wanted = false;
        self.refresh_wanted = false;
        self.error = None;
        self.notice = None;
        self.copies.clear();
        self.conflict = ConflictView::default();
        self.public_repository = None;
        self.history.close();
        self.pairing.close();
        self.scope = Scope::Unknown;
        self.scope_error = None;
        self.creating_branch = false;
        if !persist {
            return;
        }
        spawn_load(self.worker.clone(), root);
    }

    /// The vault the panel belongs to.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Whether the vault can sync: a token and a repository are both set.
    pub fn is_linked(&self) -> bool {
        self.credential.is_linked() && !self.credential.repository.is_empty()
    }

    #[allow(dead_code, reason = "used by the desktop OAuth view when wired")]
    pub fn github_auth_kind(&self) -> GithubAuthKind {
        self.credential.auth_kind
    }

    /// The account login, when GitHub reported one.
    pub fn login(&self) -> Option<&str> {
        self.credential.login.as_deref()
    }

    /// `owner/name`, as stored.
    pub fn repository(&self) -> &str {
        &self.credential.repository
    }

    /// The branch, as stored.
    pub fn branch(&self) -> &str {
        &self.credential.branch
    }

    /// When the last sync finished, in seconds since the epoch.
    pub fn last_synced_at(&self) -> Option<u64> {
        self.credential.last_synced_at
    }

    /// Marks the panel open and counts the local changes.
    pub fn opened(&mut self, now: u64) -> Vec<Effect> {
        self.open = true;
        self.now = now;
        if self.root.is_none() || self.phase == Phase::LoadingLink {
            return vec![];
        }
        if !matches!(self.pending, Pending::Known(_)) {
            self.pending = Pending::Counting;
        }
        let mut effects = vec![Effect::Scan];
        if self.can_check_pairing_scope() && !matches!(self.scope, Scope::Checked(_)) {
            // The scope only moves with the token or the target, so a known answer stays.
            self.scope = Scope::Checking;
            self.scope_error = None;
            effects.push(Effect::CheckScope);
        }
        effects
    }

    /// Hands a task-thread event to the machine and returns the work it wants next.
    ///
    /// Every message is redacted with the stored token before it is kept, so a remote error that
    /// quotes the request cannot paint a credential.
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::LinkLoaded(Ok(credential)) => {
                let linked = credential.is_linked();
                self.set_credential(credential);
                self.pending = Pending::Counting;
                // A stored token with no repository still signs in: the panel shows the target
                // fields, and only the sync button waits for both.
                self.phase = if linked {
                    Phase::Idle
                } else {
                    Phase::SignedOut
                };
                let mut effects = vec![Effect::Scan];
                if self.can_check_pairing_scope() && self.open {
                    // The panel opened before the credential file was read; check its scope now.
                    self.scope = Scope::Checking;
                    self.scope_error = None;
                    effects.push(Effect::CheckScope);
                }
                effects
            }
            Event::LinkLoaded(Err(message)) => {
                self.phase = Phase::SignedOut;
                self.fail(message);
                vec![]
            }
            Event::CodeReceived(code) => {
                self.interval = code.interval.max(5);
                self.user_code = Some(code.user_code.clone());
                self.code = Some(code);
                self.phase = Phase::Awaiting;
                self.error = None;
                vec![Effect::Poll {
                    after: self.interval,
                }]
            }
            Event::CodeFailed(message) => {
                self.clear_code();
                self.phase = Phase::SignedOut;
                self.fail(message);
                vec![]
            }
            // A poll that lands after Cancel or after the panel gave up must not sign the vault in
            // behind the person's back.
            Event::Polled(_) if self.phase != Phase::Awaiting => vec![],
            Event::Polled(poll) => self.polled(poll),
            Event::PollFailed(message) => {
                self.clear_code();
                self.phase = Phase::SignedOut;
                self.fail(message);
                vec![]
            }
            Event::TokenStored(mut credential) => {
                credential.login = credential
                    .login
                    .take()
                    .map(|login| redact_with(&credential, login));
                self.set_credential(credential);
                self.public_repository = None;
                self.phase = Phase::Idle;
                self.notice = None;
                self.error = None;
                self.pending = Pending::Counting;
                let mut effects = vec![Effect::Scan];
                if self.can_check_pairing_scope() {
                    self.scope = Scope::Checking;
                    effects.push(Effect::CheckScope);
                }
                effects
            }
            Event::TokenStoreFailed(message) => {
                self.phase = if self.credential.is_linked() {
                    Phase::Idle
                } else {
                    Phase::SignedOut
                };
                self.fail(message);
                self.pending = Pending::Counting;
                let mut effects = vec![Effect::Scan];
                if self.is_linked() {
                    self.scope = Scope::Checking;
                    self.scope_error = None;
                    effects.push(Effect::CheckScope);
                }
                effects
            }
            Event::LinkSaved(result) => {
                if self.phase == Phase::Saving {
                    self.phase = if self.credential.is_linked() {
                        Phase::Idle
                    } else {
                        Phase::SignedOut
                    };
                }
                match result {
                    Ok(()) => {
                        self.error = None;
                        if self.scope == Scope::Checking && self.can_check_pairing_scope() {
                            return vec![Effect::CheckScope];
                        }
                    }
                    Err(message) => self.fail(message),
                }
                vec![]
            }
            Event::Forgotten(Ok(())) => {
                self.idle_push_at = None;
                self.set_credential(GithubCredential::default());
                self.phase = Phase::SignedOut;
                self.pending = Pending::Unknown;
                self.copies.clear();
                self.public_repository = None;
                self.notice = Some(Label::SignedOut.text().to_owned());
                self.error = None;
                vec![]
            }
            Event::Forgotten(Err(message)) => {
                // The file is still there, so the credential stays usable and the panel says so.
                self.phase = Phase::Idle;
                self.fail(message);
                vec![]
            }
            Event::Scanned(changes) => {
                self.pending = Pending::Known(changes);
                vec![]
            }
            Event::ScanFailed(message) => {
                self.pending = Pending::Failed;
                if self.error.is_none() {
                    self.fail(message);
                }
                vec![]
            }
            Event::SyncProgress(progress) => {
                if self.phase == Phase::Running {
                    self.progress = progress;
                }
                vec![]
            }
            Event::Synced(summary) => {
                let mut summary = *summary;
                self.phase = Phase::Idle;
                self.credential.last_synced_at = Some(summary.finished_at);
                self.refresh_wanted |= summary.downloaded > 0
                    || summary.deleted_locally > 0
                    || !summary.copies.is_empty();
                for copy in &summary.copies {
                    if !self.copies.contains(copy) {
                        self.copies.push(copy.clone());
                    }
                }
                if self.last_remote_head != summary.head {
                    self.last_etag = None;
                }
                self.last_remote_head = summary.head.clone();
                self.reset_backoff();
                self.sync_error = None;
                for warning in &mut summary.warnings {
                    if let engine::SyncWarning::Detail(message) = warning {
                        *message = self.redact(std::mem::take(message));
                    }
                }
                self.notice = None;
                self.last_summary = Some(summary);
                self.error = None;
                self.now = engine::unix_now();
                self.pending = Pending::Counting;
                self.scan_wanted = false;
                let mut effects = vec![Effect::Scan];
                if self.persist {
                    effects.push(Effect::Save(self.credential.clone()));
                }
                effects
            }
            Event::PublicRepository(repository) => {
                self.phase = Phase::Failed;
                self.scope = Scope::Checked(PairingScopeReport::PublicRepository);
                self.public_repository = Some(repository);
                self.notice = None;
                self.error = Some(Label::PublicRepoWarning.text().to_owned());
                self.pending = Pending::Counting;
                vec![Effect::Scan]
            }
            Event::PublicConfirmed(Ok(())) => {
                self.public_repository = None;
                self.request_sync()
            }
            Event::PublicConfirmed(Err(message)) => {
                self.fail(message);
                vec![]
            }
            Event::SyncFailed(message) => {
                self.phase = Phase::Failed;
                if self.record_sync_failure(message) && self.auto_sync {
                    self.idle_push_at.get_or_insert(self.backoff_until);
                }
                self.pending = Pending::Counting;
                vec![Effect::Scan]
            }
            Event::RemoteChecked {
                head,
                etag,
                not_modified,
            } => {
                if self.finish_poll() {
                    return vec![];
                }
                self.last_etag = etag;
                if self.retry_count > 0 {
                    self.clear_sync_error();
                }
                self.reset_backoff();
                if !not_modified && head.is_some() && head != self.last_remote_head {
                    self.last_remote_head = head;
                    self.remote_sync_pending = true;
                    if self.can_auto_sync() {
                        return self.start_sync_effects();
                    }
                }
                vec![]
            }
            Event::RemoteCheckFailed(message) => {
                if !self.finish_poll() && self.record_sync_failure(message) {
                    self.next_poll_at = self.backoff_until;
                }
                vec![]
            }
            Event::ConflictLoaded { copy_path, result } => {
                if self.conflict.loading && self.conflict.copy_path == copy_path {
                    self.conflict.loading = false;
                    match result {
                        Ok(snapshot) => {
                            self.conflict.original_bytes = Some(snapshot.original);
                            self.conflict.copy_bytes = Some(snapshot.copy);
                            self.conflict.diff = snapshot.diff;
                        }
                        Err(message) => self.conflict.error = Some(self.redact(message)),
                    }
                }
                vec![]
            }
            Event::ConflictResolved { copy_path, result } => {
                match result {
                    Ok(()) => {
                        self.copies.retain(|copy| copy != &copy_path);
                        if self.conflict.copy_path == copy_path {
                            self.conflict = ConflictView::default();
                        }
                        self.refresh_wanted = true;
                        self.clear_sync_error();
                        self.note_local_change(self.clock);
                        self.pending = Pending::Counting;
                        self.scan_wanted = false;
                        return vec![Effect::Scan];
                    }
                    Err(message) if self.conflict.copy_path == copy_path => {
                        self.conflict.resolving = false;
                        self.conflict.error = Some(self.redact(message));
                    }
                    Err(_) => {}
                }
                vec![]
            }
            Event::ScopeChecked(result) => {
                match result {
                    Ok(report) => {
                        let report = match report {
                            // A scope name is not a credential, but a header that echoed one
                            // must not paint it.
                            PairingScopeReport::BroadClassicScopes(scopes) => {
                                PairingScopeReport::BroadClassicScopes(
                                    scopes.into_iter().map(|scope| self.redact(scope)).collect(),
                                )
                            }
                            other => other,
                        };
                        self.scope = Scope::Checked(report);
                        self.scope_error = None;
                    }
                    Err(message) => {
                        self.scope = Scope::Unknown;
                        self.scope_error = Some(self.redact(message));
                    }
                }
                vec![]
            }
            Event::HistoryLoaded { path, result } => {
                // A late answer for a note the panel no longer shows must not replace the list.
                if !self.history.open || self.history.path != path {
                    return vec![];
                }
                self.history.loading = false;
                match result {
                    Ok(entries) => {
                        self.history.entries = entries;
                        self.history.error = None;
                    }
                    Err(message) => {
                        self.history.entries.clear();
                        self.history.error = Some(format!(
                            "{}: {}",
                            strings::label(Label::HistoryFailed),
                            self.redact(message)
                        ));
                    }
                }
                vec![]
            }
            Event::HistoryVersionLoaded { sha, result } => {
                if !self.history.open || self.history.selected.as_deref() != Some(sha.as_str()) {
                    return vec![];
                }
                self.history.reading = false;
                match result {
                    Ok(version) => {
                        self.history.version = Some(version);
                        self.history.version_error = None;
                    }
                    Err(error) => {
                        self.history.version = None;
                        self.history.version_error = Some(self.redact_version(error));
                    }
                }
                vec![]
            }
            Event::HistoryRestored(result) => {
                self.history.restoring = false;
                match result {
                    Ok(()) => {
                        let sha = self.history.selected_short().unwrap_or_default().to_owned();
                        self.history.selected = None;
                        self.history.version = None;
                        self.history.version_error = None;
                        self.history.notice = Some(strings::restored(&sha));
                        self.history.error = None;
                        self.refresh_wanted = true;
                    }
                    Err(error) => {
                        if error == RestoreError::Changed {
                            // The clean tab still holds the older bytes; reload the file the user
                            // actually has instead of leaving a stale buffer on screen.
                            self.refresh_wanted = true;
                        }
                        self.history.error = Some(self.redact_restore(error));
                    }
                }
                vec![]
            }
            Event::BranchCreated(result) => {
                self.creating_branch = false;
                match result {
                    Ok((_, branch)) if self.credential.uses_keyring() => {
                        // Branch creation does not approve moving the vault's sync target.
                        self.notice = Some(strings::branch_created(&branch));
                        self.error = None;
                    }
                    Ok((repository, branch)) => {
                        let moved = self.credential.repository != repository;
                        self.credential.repository = repository.clone();
                        self.credential.branch = branch.clone();
                        self.repository_field = edit_of(&repository);
                        self.branch_field = edit_of(&branch);
                        self.notice = Some(strings::branch_created(&branch));
                        self.error = None;
                        self.history.close();
                        self.reset_target_sync();
                        if moved {
                            self.scope = Scope::Checking;
                            self.scope_error = None;
                        }
                        if self.persist {
                            return vec![Effect::Save(self.credential.clone())];
                        }
                    }
                    Err(error) => {
                        self.notice = None;
                        self.error = Some(self.redact_branch(error));
                    }
                }
                vec![]
            }
            oauth @ (Event::OAuthUrlReady(_)
            | Event::OAuthPickupPending
            | Event::OAuthSignedIn { .. }
            | Event::OAuthReposLoaded(_)
            | Event::OAuthRepoCreated(_)
            | Event::OAuthLinked { .. }
            | Event::OAuthSignedOut
            | Event::OAuthFailed(_)
            | Event::OAuthRuntimeReconnect { .. }) => self.apply_oauth(oauth),
        }
    }

    fn polled(&mut self, poll: TokenPoll) -> Vec<Effect> {
        match poll {
            TokenPoll::Pending => vec![Effect::Poll {
                after: self.interval,
            }],
            TokenPoll::SlowDown { interval } => {
                self.interval = match interval {
                    Some(interval) => interval.max(5),
                    None => self.interval + 5,
                };
                vec![Effect::Poll {
                    after: self.interval,
                }]
            }
            TokenPoll::Expired => {
                self.clear_code();
                self.phase = Phase::SignedOut;
                self.fail(Label::CodeExpired.text());
                vec![]
            }
            TokenPoll::Denied => {
                self.clear_code();
                self.phase = Phase::SignedOut;
                self.fail(Label::AuthorizationDeclined.text());
                vec![]
            }
            TokenPoll::Authorized { token, scope, .. } => {
                self.clear_code();
                self.phase = Phase::Saving;
                let credential = GithubCredential {
                    token: token.expose().to_owned(),
                    scopes: scope
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|part| !part.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    auth_kind: GithubAuthKind::DeviceFlow,
                    account_id: None,
                    credential_ref: None,
                    login: None,
                    ..self.credential.clone()
                };
                vec![Effect::Store(credential)]
            }
        }
    }

    /// Verifies and stores a pasted token without starting OAuth device flow.
    #[allow(dead_code, reason = "called by the PAT field when the panel is wired")]
    pub fn submit_pat(&mut self) -> Vec<Effect> {
        let token = self.pat_field.text.trim().to_owned();
        self.pat_field.replace_text("");
        if self.credential.uses_keyring() || self.phase.is_running() || self.phase.is_waiting() {
            return vec![];
        }
        if token.is_empty() {
            self.fail(strings::label(Label::PatRequired));
            return vec![];
        }
        let mut credential = self.credential.clone();
        if !self.repository_field.text.trim().is_empty() {
            credential.repository = self.repository_field.text.trim().to_owned();
        }
        if !self.branch_field.text.trim().is_empty() {
            credential.branch = self.branch_field.text.trim().to_owned();
        } else if credential.branch.is_empty() {
            credential.branch = GithubCredential::default().branch;
        }
        if let Err(message) = parse_target(&credential.repository, &credential.branch) {
            self.fail(message);
            return vec![];
        }
        if self.credential.repository != credential.repository
            || self.credential.branch != credential.branch
        {
            credential.last_synced_at = None;
        }
        self.oauth_cancel();
        credential.auth_kind = GithubAuthKind::FineGrainedPat;
        credential.account_id = None;
        credential.credential_ref = None;
        credential.token = token;
        credential.login = None;
        credential.scopes.clear();
        self.phase = Phase::Saving;
        self.clear_sync_error();
        self.error = None;
        self.notice = None;
        vec![Effect::Store(credential)]
    }

    /// Starts the device flow. Refused while a sync runs or a write is under way.
    pub fn request_sign_in(&mut self) -> Vec<Effect> {
        if self.credential.uses_keyring() || self.phase.is_running() || self.phase.is_waiting() {
            return vec![];
        }
        self.error = None;
        self.notice = None;
        // Keep the target the person typed: the flow stores the whole link when it succeeds.
        if let Err(message) = self.capture_target() {
            self.phase = Phase::SignedOut;
            self.fail(message);
            return vec![];
        }
        self.oauth_cancel();
        self.phase = Phase::RequestingCode;
        vec![Effect::RequestCode]
    }

    /// Gives up on the code and goes back to the signed-out panel.
    pub fn cancel_sign_in(&mut self) -> Vec<Effect> {
        if self.phase != Phase::Awaiting && self.phase != Phase::RequestingCode {
            return vec![];
        }
        self.auth_attempt += 1;
        self.clear_code();
        self.phase = Phase::SignedOut;
        self.error = None;
        vec![]
    }

    /// The code a poll should use, cloned so the stored one survives the request.
    pub fn poll_code(&self) -> Option<DeviceCode> {
        self.code.clone()
    }

    /// Copies a valid repository and branch from the fields into the link.
    ///
    /// An empty or invalid field leaves the stored target alone.
    fn capture_target(&mut self) -> Result<(), String> {
        let repository = self.repository_field.text.trim().to_owned();
        let branch = self.branch_field.text.trim().to_owned();
        parse_target(&repository, &branch)?;
        let repository_moved = self.credential.repository != repository;
        let target_moved = repository_moved || self.credential.branch != branch;
        self.credential.repository = repository;
        self.credential.branch = branch;
        if target_moved {
            // Another repository or branch has its own history and remote ref.
            self.credential.last_synced_at = None;
            self.history.close();
            self.reset_target_sync();
            self.public_repository = None;
        }
        if repository_moved {
            // Another repository has its own scopes.
            self.scope = Scope::Checking;
            self.scope_error = None;
        }
        Ok(())
    }

    /// Runs one sync. A second request while one is running does nothing.
    pub fn request_sync(&mut self) -> Vec<Effect> {
        if !self.can_start_sync() {
            return vec![];
        }
        if !self.credential.is_linked() {
            self.phase = Phase::SignedOut;
            self.fail(Label::SignInFirst.text());
            return vec![];
        }
        if self.oauth.reconnect_required {
            self.fail(OAuthFailure::NeedsReconnect.to_string());
            return vec![];
        }
        // Only the legacy flow accepts target fields without separate link review.
        if !self.credential.uses_keyring()
            && let Err(message) = self.capture_target()
        {
            self.phase = Phase::Failed;
            self.fail(message);
            return vec![];
        }
        self.reset_backoff();
        self.idle_push_at = None;
        self.public_repository = None;
        self.start_sync_effects()
    }

    fn can_start_sync(&self) -> bool {
        !self.phase.is_running()
            && !self.phase.is_waiting()
            && !self.conflict.resolving
            && !self.history.restoring
            && !self.creating_branch
    }

    fn start_sync(&mut self) -> Effect {
        self.phase = Phase::Running;
        self.discard_poll = self.poll_in_flight;
        self.remote_sync_pending = false;
        self.sync_error = None;
        self.error = None;
        self.notice = None;
        self.progress = engine::Progress::ReadingVault;
        Effect::Sync(self.credential.clone())
    }

    fn start_sync_effects(&mut self) -> Vec<Effect> {
        vec![self.start_sync()]
    }

    /// The person confirmed uploading to the public repository the last sync refused.
    pub fn confirm_public(&mut self) -> Vec<Effect> {
        match &self.public_repository {
            Some(repository) if !self.phase.is_running() => {
                vec![Effect::ConfirmPublic(repository.clone())]
            }
            _ => vec![],
        }
    }

    /// Removes the credential. Refused while a sync runs.
    pub fn request_sign_out(&mut self) -> Vec<Effect> {
        if self.credential.uses_keyring() {
            return self.oauth_sign_out(false);
        }
        if self.phase.is_running() || self.phase.is_waiting() {
            return vec![];
        }
        self.oauth_cancel();
        self.pairing.close();
        self.phase = Phase::Saving;
        vec![Effect::Forget]
    }

    /// Applies the repository and branch fields, writing the device file.
    pub fn save_target(&mut self) -> Vec<Effect> {
        if self.phase.is_running()
            || self.phase.is_waiting()
            || !self.credential.is_linked()
            || self.credential.uses_keyring()
        {
            return vec![];
        }
        if let Err(message) = self.capture_target() {
            self.fail(message);
            return vec![];
        }
        self.error = None;
        self.notice = Some(Label::RepoSaved.text().to_owned());
        if !self.persist {
            return vec![];
        }
        self.phase = Phase::Saving;
        vec![Effect::Save(self.credential.clone())]
    }

    /// Counts the local changes again.
    pub fn rescan(&mut self) -> Vec<Effect> {
        if self.root.is_none() {
            return vec![];
        }
        self.pending = Pending::Counting;
        vec![Effect::Scan]
    }

    /// Creates the branch the target fields name.
    ///
    /// The branch is read from the field, not from the stored target, so a person can type a new
    /// name and create it before saving. The worker builds it at the repository's default branch
    /// head; an existing branch or an empty repository is reported in the panel.
    pub fn request_create_branch(&mut self) -> Vec<Effect> {
        if self.phase.is_running() || self.phase.is_waiting() || self.creating_branch {
            return vec![];
        }
        let repository = self.repository_field.text.trim().to_owned();
        let branch = self.branch_field.text.trim().to_owned();
        if branch.is_empty() {
            self.fail("set the branch to create");
            return vec![];
        }
        if let Err(message) = parse_target(&repository, &branch) {
            self.fail(message);
            return vec![];
        }
        if self.credential.uses_keyring()
            && !self.credential.repository.eq_ignore_ascii_case(&repository)
        {
            self.fail("Link the repository before creating a branch");
            return vec![];
        }
        if !self.credential.is_linked() {
            self.fail("sign in with GitHub first");
            return vec![];
        }
        self.creating_branch = true;
        self.error = None;
        self.notice = Some(strings::creating_branch(&branch));
        self.history.close();
        vec![Effect::CreateBranch { repository, branch }]
    }

    /// Whether the panel offers a branch-creation action for the typed branch.
    pub fn can_create_branch(&self) -> bool {
        let branch = self.branch_field.text.trim();
        self.is_linked()
            && !self.phase.is_running()
            && !self.creating_branch
            && !branch.is_empty()
            && branch != self.credential.branch
    }

    /// Opens the note-history view, keeping the connection below it.
    ///
    /// A path is required: the command and the panel both pass the active note. Without a link
    /// or a note the view explains why in the active language and starts no request.
    pub fn open_history(&mut self, path: Option<String>) -> Vec<Effect> {
        self.pairing.close();
        self.history = NoteHistory {
            open: true,
            ..NoteHistory::default()
        };
        if !self.is_linked() {
            self.history.error = Some(strings::label(Label::HistoryNeedsLink).to_owned());
            return vec![];
        }
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            self.history.error = Some(strings::label(Label::HistoryNeedsNote).to_owned());
            return vec![];
        };
        self.history.path = path.clone();
        self.history.loading = true;
        vec![Effect::NoteHistory { path }]
    }

    /// Leaves the history view. The commit list and its selected version are dropped.
    pub fn close_history(&mut self) {
        self.history.close();
    }

    /// Whether the panel may offer the pairing QR code.
    ///
    /// Only a fine-grained token that can push to this private repository may travel to a
    /// browser, and only while nothing else is running or waiting on GitHub.
    pub fn can_pair_browser(&self) -> bool {
        self.can_check_pairing_scope()
            && !self
                .credential
                .scopes
                .iter()
                .flat_map(|scope| scope.split(|c: char| c == ',' || c.is_whitespace()))
                .any(|scope| scope.eq_ignore_ascii_case("repo"))
            && !self.phase.is_running()
            && !self.phase.is_waiting()
            && matches!(
                self.scope,
                Scope::Checked(PairingScopeReport::SafeSingleRepo)
            )
    }

    fn can_check_pairing_scope(&self) -> bool {
        self.is_linked() && !self.credential.uses_keyring()
    }

    /// Opens the pairing view. A credential or phase that may not pair leaves it closed.
    pub fn open_pairing(&mut self) -> bool {
        if !self.can_pair_browser() {
            return false;
        }
        self.history.close();
        self.pairing.open = true;
        self.pairing.error = None;
        true
    }

    /// Leaves the pairing view and forgets the QR code it showed.
    pub fn close_pairing(&mut self) {
        self.pairing.close();
    }

    /// The QR matrix for the current link.
    ///
    /// The link is built here and dropped here: nothing keeps the address or the token, and the
    /// failure is a localized line that cannot quote either.
    pub fn pairing_qr(&self) -> Result<core_github::QrMatrix, String> {
        if !self.can_pair_browser() {
            return Err(strings::label(Label::PairRequiresSafeScope).to_owned());
        }
        let repo = Repo::parse(self.credential.repository.trim())
            .map_err(|_| strings::label(Label::PairRequiresSafeScope).to_owned())?;
        let payload = core_github::PairingPayload {
            token: Token::new(self.credential.token.clone()),
            repo,
            branch: self.credential.branch.trim().to_owned(),
        };
        let url = payload
            .to_url(self.pairing.web_url.text.trim())
            .map_err(|_| strings::label(Label::PairInvalidUrl).to_owned())?;
        core_github::QrMatrix::encode(&url)
            .map_err(|_| strings::label(Label::PairCodeFailed).to_owned())
    }

    /// Selects one commit's version, starting a worker read. A version already being read or a
    /// restore in flight refuses a second selection.
    pub fn begin_version(&mut self, sha: &str) -> Option<String> {
        if !self.history.open || self.history.reading || self.history.restoring {
            return None;
        }
        if !self.history.entries.iter().any(|entry| entry.sha == sha) {
            return None;
        }
        self.history.selected = Some(sha.to_owned());
        self.history.reading = true;
        self.history.version = None;
        self.history.version_error = None;
        self.history.notice = None;
        Some(self.history.path.clone())
    }

    /// The selected historical bytes, when a restore can start.
    pub fn begin_restore(&mut self) -> Option<(String, NoteBytes)> {
        if !self.history.open || self.history.reading || !self.can_start_sync() {
            return None;
        }
        let version = self.history.version.as_ref()?;
        let path = self.history.path.clone();
        let content = version.content.clone();
        self.history.restoring = true;
        self.history.error = None;
        self.history.notice = None;
        Some((path, content))
    }

    /// Records a failure while reading a version, in the active language.
    pub fn fail_version(&mut self, message: String) {
        self.history.reading = false;
        self.history.version = None;
        self.history.version_error = Some(VersionError::Blocked(self.redact(message)));
    }

    /// Records a failure for a restore, in the active language.
    pub fn fail_restore(&mut self, message: String) {
        self.history.restoring = false;
        self.history.error = Some(self.redact(message));
    }

    /// Takes the events that arrived since the last frame.
    pub fn take_events(&self) -> Vec<Event> {
        self.worker.take(self.auth_attempt)
    }

    /// Whether the last sync changed local files; reading it clears it.
    pub(crate) fn take_refresh(&mut self) -> bool {
        std::mem::take(&mut self.refresh_wanted)
    }

    #[allow(
        dead_code,
        reason = "called by the auto-sync toggle when the panel is wired"
    )]
    pub fn set_auto_sync(&mut self, enabled: bool) {
        self.auto_sync = enabled;
        if !enabled {
            self.idle_push_at = None;
        }
    }

    #[allow(dead_code, reason = "called by the status bar when wired")]
    pub fn status_summary(&self) -> SyncStatus {
        if !self.is_linked() {
            SyncStatus::Disconnected
        } else if self.phase.is_running() {
            SyncStatus::Syncing
        } else if !self.copies.is_empty() {
            SyncStatus::Conflict(self.copies.len())
        } else if self.offline {
            SyncStatus::Offline
        } else if self.error.is_some() || self.phase == Phase::Failed {
            SyncStatus::Error
        } else if let Pending::Known(changes) = &self.pending
            && changes.total() > 0
        {
            SyncStatus::Pending(changes.total())
        } else if self
            .last_summary
            .as_ref()
            .is_some_and(|summary| !summary.warnings.is_empty())
        {
            SyncStatus::Attention
        } else if self.last_synced_at().is_none() {
            SyncStatus::Ready
        } else {
            SyncStatus::Synced
        }
    }

    /// Records a saved change and coalesces scans while a walk is already in flight.
    pub fn note_local_change(&mut self, now_secs: f64) {
        if self.is_linked() {
            self.clock = now_secs;
            self.scan_wanted = true;
            if self.auto_sync {
                self.idle_push_at = Some(now_secs + AUTO_PUSH_DEBOUNCE_SECS);
            }
        }
    }

    fn take_scheduled_scan(&mut self) -> bool {
        self.is_linked()
            && self.can_start_sync()
            && self.pending != Pending::Counting
            && std::mem::take(&mut self.scan_wanted)
    }

    fn can_auto_sync(&self) -> bool {
        self.auto_sync
            && self.is_linked()
            && self.can_start_sync()
            && !self.oauth.reconnect_required
            && self.public_repository.is_none()
    }

    /// Returns the next scheduler deadline on the same clock as `tick`.
    pub fn next_auto_sync_at(&self, window_focused: bool) -> Option<f64> {
        if !self.can_auto_sync() {
            return None;
        }
        let mut due = self.idle_push_at;
        if self.remote_sync_pending {
            due = Some(due.map_or(self.clock, |push| push.min(self.clock)));
        }
        if window_focused && !self.poll_in_flight {
            due = Some(due.map_or(self.next_poll_at, |push| push.min(self.next_poll_at)));
        }
        due.map(|due| due.max(self.backoff_until))
    }

    /// Starts at most one worker request; only polling needs window focus.
    pub fn tick(&mut self, now_secs: f64, window_focused: bool) -> Vec<Effect> {
        self.clock = now_secs;
        if !self.can_auto_sync() || now_secs < self.backoff_until {
            return vec![];
        }
        if self.idle_push_at.is_some_and(|due| due <= now_secs) {
            self.idle_push_at = None;
            return self.start_sync_effects();
        }
        if self.remote_sync_pending {
            return self.start_sync_effects();
        }
        if window_focused && !self.poll_in_flight && now_secs >= self.next_poll_at {
            self.next_poll_at = now_secs + REMOTE_POLL_INTERVAL_SECS;
            self.poll_in_flight = true;
            return vec![Effect::CheckRemote {
                credential: self.credential.clone(),
                etag: self.last_etag.clone(),
            }];
        }
        vec![]
    }

    /// A last sync for queued local work, without waiting for the debounce or backoff.
    pub fn sync_on_close(&mut self) -> Option<Effect> {
        let pending = matches!(&self.pending, Pending::Known(changes) if changes.total() > 0);
        if self.is_linked()
            && self.can_start_sync()
            && !self.oauth.reconnect_required
            && self.public_repository.is_none()
            && (pending || self.idle_push_at.is_some())
        {
            self.idle_push_at = None;
            Some(self.start_sync())
        } else {
            None
        }
    }

    fn finish_poll(&mut self) -> bool {
        self.poll_in_flight = false;
        std::mem::take(&mut self.discard_poll)
    }

    fn reset_target_sync(&mut self) {
        self.last_etag = None;
        self.last_remote_head = None;
        self.next_poll_at = 0.0;
        self.discard_poll = self.poll_in_flight;
        self.remote_sync_pending = false;
        self.clear_sync_error();
        self.last_summary = None;
        self.idle_push_at = None;
        self.reset_backoff();
    }

    fn reset_backoff(&mut self) {
        if self.retry_count > 0 && self.next_poll_at == self.backoff_until {
            self.next_poll_at = self.clock + REMOTE_POLL_INTERVAL_SECS;
        }
        self.retry_count = 0;
        self.backoff_until = 0.0;
        self.offline = false;
    }

    fn record_sync_failure(&mut self, message: String) -> bool {
        let detail = message.strip_prefix("GitHub: ").unwrap_or(&message);
        let detail = detail.to_ascii_lowercase();
        self.offline = [
            "github request failed:",
            "network ",
            "offline",
            "connection ",
        ]
        .into_iter()
        .any(|prefix| detail.starts_with(prefix));
        let transient = self.offline
            || detail
                .strip_prefix("github returned ")
                .and_then(|response| response.split_once(':'))
                .and_then(|(status, _)| status.parse::<u16>().ok())
                .is_some_and(|status| status == 429 || (500..600).contains(&status))
            || (detail.starts_with("github denied access:") && detail.contains("rate limit"));
        let message = self.redact(message);
        self.sync_error = Some(message.clone());
        self.error = Some(message);
        if transient {
            self.backoff_until = self.clock + RETRY_DELAYS_SECS[self.retry_count];
            self.retry_count = (self.retry_count + 1).min(RETRY_DELAYS_SECS.len() - 1);
        } else {
            self.reset_backoff();
        }
        transient
    }

    fn clear_sync_error(&mut self) {
        if let Some(error) = self.sync_error.take()
            && self.error.as_ref() == Some(&error)
        {
            self.error = None;
            if self.phase == Phase::Failed {
                self.phase = Phase::Idle;
            }
        }
    }

    #[allow(dead_code, reason = "called by the conflict panel when wired")]
    pub fn inspect_conflict(&mut self, copy_path: String) -> Vec<Effect> {
        if self.conflict.resolving {
            return vec![];
        }
        let original_path = engine::original_path_for_conflict(&copy_path);
        self.conflict = ConflictView {
            open: true,
            copy_path: copy_path.clone(),
            ..ConflictView::default()
        };
        let Some(original_path) = original_path else {
            self.conflict.error = Some(strings::label(Label::InvalidConflictCopy).to_owned());
            return vec![];
        };
        self.conflict.original_path = original_path.clone();
        self.conflict.loading = true;
        vec![Effect::LoadConflict {
            original_path,
            copy_path,
        }]
    }

    #[allow(dead_code, reason = "called by the conflict panel when wired")]
    pub fn resolve_conflict(&mut self, choice: ConflictChoice) -> Vec<Effect> {
        if !self.conflict.open || self.conflict.loading || !self.can_start_sync() {
            return vec![];
        }
        let (Some(original), Some(copy)) =
            (&self.conflict.original_bytes, &self.conflict.copy_bytes)
        else {
            return vec![];
        };
        self.conflict.resolving = true;
        self.conflict.error = None;
        self.conflict.notice = None;
        vec![Effect::ResolveConflict {
            choice,
            original_path: self.conflict.original_path.clone(),
            copy_path: self.conflict.copy_path.clone(),
            expected_original_bytes: NoteBytes::new(original.clone()),
            copy_bytes: NoteBytes::new(copy.clone()),
        }]
    }

    #[allow(dead_code, reason = "called by the conflict panel when wired")]
    pub fn close_conflict(&mut self) {
        if !self.conflict.resolving {
            self.conflict = ConflictView::default();
        }
    }

    /// A connected panel for a headless snapshot or a layout test.
    ///
    /// Nothing here touches disk or the network: the token is a placeholder, and a headless run
    /// never writes it because [`SyncUi::attach`] was called with `persist == false`.
    pub fn preview_demo(&mut self) {
        let now = engine::unix_now();
        self.set_credential(GithubCredential {
            repository: "margen/notes".to_owned(),
            branch: "main".to_owned(),
            login: Some("octocat".to_owned()),
            token: "preview-token".to_owned(),
            last_synced_at: Some(now.saturating_sub(420)),
            ..GithubCredential::default()
        });
        self.phase = Phase::Idle;
        self.pending = Pending::Known(PendingChanges {
            added: 1,
            modified: 2,
            deleted: 0,
        });
        self.copies = vec![
            "Pitches/Local LLMs make note-taking private again (conflict 2026-11-30).md".to_owned(),
        ];
        self.last_summary = Some(SyncSummary {
            uploaded: 145,
            downloaded: 41,
            copies: self.copies.clone(),
            warnings: vec![engine::SyncWarning::Plan(
                core_sync::Warning::FileTooLarge {
                    path: core_vault::VaultPath::new("Assets/example.pdf")
                        .expect("a synthetic path"),
                    size: core_sync::MAX_SYNC_BYTES + 1,
                },
            )],
            finished_at: now.saturating_sub(420),
            ..SyncSummary::default()
        });
        self.scope = Scope::Checked(PairingScopeReport::SafeSingleRepo);
        self.now = now;
    }

    /// A pairing view for a headless snapshot or a layout test.
    ///
    /// Nothing is written and no link is kept: the QR code is built at paint time from the
    /// placeholder credential [`SyncUi::preview_demo`] installs.
    pub fn preview_pairing(&mut self) {
        self.preview_demo();
        self.open_pairing();
    }

    /// A panel waiting for the device code, for a headless snapshot.
    pub fn preview_device_code(&mut self) {
        self.set_credential(GithubCredential {
            repository: "margen/notes".to_owned(),
            branch: "main".to_owned(),
            ..GithubCredential::default()
        });
        self.phase = Phase::Awaiting;
        self.user_code = Some("1A2B-3C4D".to_owned());
        self.notice = None;
        self.copies.clear();
    }

    fn set_credential(&mut self, credential: GithubCredential) {
        self.repository_field = edit_of(&credential.repository);
        self.branch_field = edit_of(&credential.branch);
        self.credential = credential;
        self.reset_target_sync();
        self.history.close();
        self.pairing.close();
        self.scope = Scope::Unknown;
        self.scope_error = None;
        self.creating_branch = false;
    }

    fn clear_code(&mut self) {
        self.code = None;
        self.user_code = None;
        self.code_copied = false;
    }

    /// Replaces every occurrence of the stored token with the redaction placeholder.
    fn redact(&self, message: impl Into<String>) -> String {
        let secrets = [self.credential.token.as_str()];
        redact::redacted(message, &secrets)
    }

    fn redact_version(&self, error: VersionError) -> VersionError {
        match error {
            VersionError::Remote(message) => VersionError::Remote(self.redact(message)),
            other => other,
        }
    }

    fn redact_restore(&self, error: RestoreError) -> String {
        match error {
            RestoreError::Local(message) => {
                strings::restore_error(&RestoreError::Local(self.redact(message)))
            }
            RestoreError::Changed => strings::restore_error(&RestoreError::Changed),
        }
    }

    fn redact_branch(&self, error: BranchError) -> String {
        let error = match error {
            BranchError::Remote(message) => BranchError::Remote(self.redact(message)),
            other => other,
        };
        strings::branch_error(&error)
    }

    /// Stores a redacted failure.
    fn fail(&mut self, message: impl Into<String>) {
        self.error = Some(self.redact(message));
    }
}

/// Checks `owner/name` and a branch name before they are stored.
fn parse_target(repository: &str, branch: &str) -> Result<(), String> {
    if repository.trim().is_empty() {
        return Err(Label::RepoRequired.text().to_owned());
    }
    if core_github::Repo::parse(repository).is_err() {
        return Err(Label::RepoInvalid.text().to_owned());
    }
    if branch.trim().is_empty() {
        return Err(Label::BranchRequired.text().to_owned());
    }
    Ok(())
}

/// Public client ID only. A configured GitHub App uses its installed permissions, not OAuth scopes.
///
/// An explicit environment value wins, then the value compiled into the binary, then the legacy
/// OAuth App, and finally the public App client id that ships with Margen.
fn resolve_client_id(
    app_env: Option<&str>,
    app_bundled: Option<&str>,
    oauth_env: Option<&str>,
    oauth_bundled: Option<&str>,
) -> (String, bool) {
    fn non_empty(value: Option<&str>) -> Option<String> {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    }
    if let Some(id) = non_empty(app_env).or_else(|| non_empty(app_bundled)) {
        return (id, true);
    }
    if let Some(id) = non_empty(oauth_env).or_else(|| non_empty(oauth_bundled)) {
        return (id, false);
    }
    (BUNDLED_APP_CLIENT_ID.to_owned(), true)
}

fn client_id() -> (String, bool) {
    let app_env = std::env::var(APP_CLIENT_ID_VARIABLE).ok();
    let oauth_env = std::env::var(CLIENT_ID_VARIABLE).ok();
    resolve_client_id(
        app_env.as_deref(),
        option_env!("MARGEN_GITHUB_APP_CLIENT_ID"),
        oauth_env.as_deref(),
        option_env!("MARGEN_GITHUB_CLIENT_ID"),
    )
}

/// The commands the panel adds to the palette and the hotkeys.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(ids::SYNC, "GitHub: Open the sync panel", |state, tx| {
            state.open_sync_panel(tx)
        }),
        Command::new("sync:history", "GitHub: Note history", |state, tx| {
            state.open_note_history(tx)
        })
        .when(|state| state.sync_ui.is_linked() && state.active_path().is_some()),
    ]
}

#[allow(dead_code, reason = "used by the desktop OAuth view when wired")]
impl State {
    pub fn sync_oauth_open_consent(&mut self) {
        self.sync_ui.oauth_consent(false);
    }

    pub fn sync_oauth_start_login(&mut self) {
        for effect in self.sync_ui.oauth_start() {
            self.run_sync_effect(effect);
        }
    }

    pub fn sync_oauth_cancel(&mut self) {
        self.sync_ui.oauth_cancel();
    }

    pub fn sync_oauth_switch_account(&mut self) {
        let remote_first = self.sync_ui.oauth.open_from_github_mode;
        self.sync_ui.oauth_consent(remote_first);
        if self.sync_ui.oauth.phase == OAuthPhase::ConsentReview {
            self.sync_ui.oauth.choose_account = true;
        }
    }

    pub fn sync_oauth_refresh_repos(&mut self) {
        let oauth = &mut self.sync_ui.oauth;
        if oauth.editing_link()
            || matches!(
                oauth.phase,
                OAuthPhase::LoadingRepos | OAuthPhase::CreatingRepo | OAuthPhase::NeedsReconnect
            )
        {
            return;
        }
        let Some((credential_ref, account)) =
            oauth.credential_ref.clone().zip(oauth.account.as_ref())
        else {
            return;
        };
        let account_id = account.id;
        oauth.phase = OAuthPhase::LoadingRepos;
        oauth.failure = None;
        self.run_sync_effect(Effect::ListOAuthRepos {
            credential_ref,
            account_id,
        });
    }

    pub fn sync_oauth_select_repo(&mut self, full_name: &str) {
        let oauth = &mut self.sync_ui.oauth;
        if matches!(
            oauth.phase,
            OAuthPhase::SelectingRepo | OAuthPhase::ReviewingLink
        ) && let Some(repo) = oauth
            .repos
            .iter()
            .find(|repo| repo.full_name.eq_ignore_ascii_case(full_name))
            .cloned()
        {
            let changed = self.sync_ui.credential.is_linked()
                && (!self
                    .sync_ui
                    .credential
                    .same_target(&repo.full_name, &repo.default_branch)
                    || self.sync_ui.credential.account_id
                        != oauth.account.as_ref().map(|account| account.id));
            oauth.select(repo);
            oauth.pending_switch_warning = changed
                && matches!(&self.sync_ui.pending, Pending::Known(changes) if changes.total() > 0);
        }
    }

    pub fn sync_oauth_create_private_repo(&mut self) {
        let oauth = &mut self.sync_ui.oauth;
        if !matches!(
            oauth.phase,
            OAuthPhase::SelectingRepo | OAuthPhase::ReviewingLink
        ) {
            return;
        }
        let Some((credential_ref, account)) =
            oauth.credential_ref.clone().zip(oauth.account.as_ref())
        else {
            return;
        };
        let name = oauth.new_repo_name.trim().to_owned();
        let description = oauth.new_repo_description.trim();
        let account_id = account.id;
        let description = (!description.is_empty()).then(|| description.to_owned());
        oauth.phase = OAuthPhase::CreatingRepo;
        self.run_sync_effect(Effect::CreateOAuthPrivateRepo {
            credential_ref,
            account_id,
            name,
            description,
        });
    }

    pub fn sync_oauth_confirm_link(&mut self, allow_target_change: bool) {
        if self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| tab.editor.dirty || tab.editor.in_flight != 0 || tab.editor.conflict)
        {
            self.sync_ui.oauth.failure = Some(OAuthFailure::Local(
                "Save the open notes before changing the GitHub link".into(),
            ));
            return;
        }
        if let Some(effect) = self.sync_ui.oauth_link_effect(None, allow_target_change) {
            self.run_sync_effect(effect);
        }
    }

    pub fn sync_oauth_start_open_from_github(&mut self) {
        self.sync_ui.oauth_consent(true);
    }

    pub fn sync_oauth_finish_open_from_github(&mut self, folder: PathBuf) {
        if let Some(effect) = self.sync_ui.oauth_link_effect(Some(folder), false) {
            self.run_sync_effect(effect);
        }
    }

    pub fn sync_oauth_reconnect(&mut self) {
        self.sync_oauth_open_consent();
    }

    pub fn sync_oauth_sign_out(&mut self, revoke_github: bool) {
        for effect in self.sync_ui.oauth_sign_out(revoke_github) {
            self.run_sync_effect(effect);
        }
    }
}

impl State {
    /// Adds the sync events to the shell's poll. Returns whether anything changed.
    pub(crate) fn poll_sync(&mut self) -> bool {
        let mut changed = false;
        for event in self.sync_ui.take_events() {
            if (matches!(&event, Event::CodeReceived(_) | Event::CodeFailed(_))
                && self.sync_ui.phase != Phase::RequestingCode)
                || (matches!(&event, Event::PollFailed(_)) && self.sync_ui.phase != Phase::Awaiting)
            {
                continue;
            }
            changed = true;
            for effect in self.sync_ui.apply(event) {
                self.run_sync_effect(effect);
            }
        }
        self.sync_ui.now = engine::unix_now();
        self.sync_ui.sync_oauth_fields();
        if self.sync_ui.take_refresh() {
            self.refresh_after_sync();
        }
        changed
    }

    /// Runs the scheduler from the shell's monotonic frame clock after collecting worker events.
    pub(crate) fn poll_sync_at(&mut self, now: f64, window_focused: bool, tx: &mut Tx) -> bool {
        self.sync_ui.clock = now;
        let previous = self.sync_ui.phase;
        let mut changed = self.poll_sync();
        self.open_oauth_browser(tx);
        if let Some(folder) = self.sync_ui.oauth.open_folder.take() {
            self.switch_vault(folder, tx);
        }
        if self.sync_ui.open && previous.is_waiting() && previous != self.sync_ui.phase {
            self.focus_sync_panel(tx);
        }
        if self.persist {
            for effect in self.sync_ui.tick(now, window_focused) {
                self.run_sync_effect(effect);
                changed = true;
            }
            if self.sync_ui.take_scheduled_scan() {
                self.rescan_sync();
                changed = true;
            }
            if let Some(due) = self.sync_ui.next_auto_sync_at(window_focused) {
                tx.wake_at(due);
            }
        }
        changed
    }

    fn open_oauth_browser(&mut self, tx: &mut Tx) {
        if !std::mem::take(&mut self.sync_ui.oauth.browser_pending) {
            return;
        }
        let OAuthPhase::WaitingForBrowser { authorize_url, .. } = &self.sync_ui.oauth.phase else {
            return;
        };
        let attempt = self.sync_ui.auth_attempt;
        let result = tx.open_url_then(authorize_url, move |state: &mut State, result, _| {
            if result.is_err() {
                state.oauth_browser_failed(attempt);
            }
        });
        if result.is_err() {
            self.oauth_browser_failed(attempt);
        }
    }

    fn oauth_browser_failed(&mut self, attempt: u64) {
        if self.sync_ui.auth_attempt == attempt
            && matches!(
                self.sync_ui.oauth.phase,
                OAuthPhase::WaitingForBrowser { .. }
            )
        {
            self.sync_ui.oauth_cancel();
            self.sync_ui.oauth.fail(OAuthFailure::Local(
                "Could not open GitHub in the browser".into(),
            ));
        }
    }

    /// Shows the panel and focuses its primary action.
    pub fn open_sync_panel(&mut self, tx: &mut Tx) {
        self.more_menu = None;
        self.tab_menu = None;
        if self.sync_ui.open {
            return;
        }
        let effects = self.sync_ui.opened(engine::unix_now());
        self.sync_ui.previous_focus = tx
            .focused()
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        for effect in effects {
            self.run_sync_effect(effect);
        }
        self.focus_sync_panel(tx);
    }

    fn focus_sync_panel(&self, tx: &mut Tx) {
        let key = match self.sync_ui.phase {
            Phase::SignedOut
                if self.sync_ui.root().is_some() && self.sync_ui.oauth.show_pat_fallback =>
            {
                "sync:repository"
            }
            Phase::SignedOut if self.sync_ui.root().is_some() => "sync:oauth:start",
            Phase::LoadingLink | Phase::Saving => "sync:close",
            Phase::RequestingCode => "sync:cancel",
            Phase::Awaiting => "sync:open-page",
            _ => "sync:primary",
        };
        tx.focus(key, true);
    }

    fn open_sync_url(&mut self, url: &'static str, tx: &mut Tx) {
        let attempt = self.sync_ui.auth_attempt;
        let phase = self.sync_ui.phase;
        let result = tx.open_url_then(url, move |state: &mut State, result, _| {
            if result.is_err()
                && state.sync_ui.open
                && state.sync_ui.phase == phase
                && state.sync_ui.auth_attempt == attempt
            {
                state.sync_ui.fail(strings::fill(Label::BrowserFailed, url));
            }
        });
        if result.is_err() {
            self.sync_ui.fail(strings::fill(Label::BrowserFailed, url));
        }
    }

    fn copy_device_code(&mut self, tx: &mut Tx) {
        let Some(code) = self.sync_ui.user_code.clone() else {
            return;
        };
        let attempt = self.sync_ui.auth_attempt;
        tx.copy_then(code, move |state: &mut State, result, _| {
            if state.sync_ui.phase == Phase::Awaiting && state.sync_ui.auth_attempt == attempt {
                state.sync_ui.code_copied = result.is_ok();
                if result.is_err() {
                    state.sync_ui.fail(Label::CopyFailed.text());
                }
            }
        });
    }

    /// Hides the panel and returns focus to where it was.
    pub fn close_sync_panel(&mut self, tx: &mut Tx) {
        if !self.sync_ui.open {
            return;
        }
        self.sync_ui.open = false;
        self.sync_ui.close_pairing();
        let target = self
            .sync_ui
            .previous_focus
            .take()
            .unwrap_or_else(|| crate::pane_viewport(self.active_pane));
        tx.focus(target, true);
    }

    /// Starts a sync from the panel or the palette.
    pub fn sync_now(&mut self, tx: &mut Tx) {
        let effects = self.sync_ui.request_sync();
        if effects.is_empty() && self.sync_ui.phase == Phase::Failed {
            self.sync_ui.open = true;
            tx.focus("sync:primary", true);
        }
        for effect in effects {
            self.run_sync_effect(effect);
        }
    }

    /// Starts or continues the device flow.
    pub fn sign_in_github(&mut self) {
        if !self.persist || self.sync_ui.root().is_none() {
            return;
        }
        for effect in self.sync_ui.request_sign_in() {
            self.run_sync_effect(effect);
        }
    }

    /// Validates and saves a pasted Fine-Grained PAT from the sign-in panel.
    #[allow(dead_code, reason = "called by sync/view.rs in Wave 4")]
    pub fn submit_github_pat(&mut self) {
        if !self.persist || self.sync_ui.root().is_none() {
            return;
        }
        for effect in self.sync_ui.submit_pat() {
            self.run_sync_effect(effect);
        }
    }

    /// Enables or pauses background auto-sync scheduling.
    #[allow(dead_code, reason = "called by sync/view.rs in Wave 4")]
    pub fn set_auto_sync(&mut self, enabled: bool) {
        self.sync_ui.set_auto_sync(enabled);
    }

    /// Loads diff bytes for a conflict copy so the panel can inspect both sides.
    #[allow(dead_code, reason = "called by sync/view.rs in Wave 4")]
    pub fn inspect_sync_conflict(&mut self, copy_path: String) {
        for effect in self.sync_ui.inspect_conflict(copy_path) {
            self.run_sync_effect(effect);
        }
    }

    /// Resolves the open conflict copy cleanly without losing displaced content.
    #[allow(dead_code, reason = "called by sync/view.rs in Wave 4")]
    pub fn resolve_sync_conflict(&mut self, choice: ConflictChoice) {
        for effect in self.sync_ui.resolve_conflict(choice) {
            self.run_sync_effect(effect);
        }
    }

    /// Closes the conflict resolution view back to the connection pane.
    #[allow(dead_code, reason = "called by sync/view.rs in Wave 4")]
    pub fn close_sync_conflict(&mut self) {
        self.sync_ui.close_conflict();
    }

    /// Forgets the stored token, unless a sync is running.
    pub fn sign_out_github(&mut self) {
        for effect in self.sync_ui.request_sign_out() {
            self.run_sync_effect(effect);
        }
    }

    /// Applies the repository and branch fields.
    pub fn save_sync_target(&mut self) {
        for effect in self.sync_ui.save_target() {
            self.run_sync_effect(effect);
        }
    }

    /// Re-counts the local changes.
    pub fn rescan_sync(&mut self) {
        for effect in self.sync_ui.rescan() {
            self.run_sync_effect(effect);
        }
    }

    /// Opens the panel on the active note's version history.
    pub fn open_note_history(&mut self, tx: &mut Tx) {
        let path = self.active_path().map(str::to_owned);
        if !self.sync_ui.open {
            self.open_sync_panel(tx);
        }
        for effect in self.sync_ui.open_history(path) {
            self.run_sync_effect(effect);
        }
        tx.focus("sync:history-back", true);
    }

    /// Leaves the history view and returns to the connection.
    pub fn close_note_history(&mut self, tx: &mut Tx) {
        self.sync_ui.close_history();
        tx.focus("sync:history", true);
    }

    /// Reads one commit's version of the open note and diffs it against the editor's text.
    pub fn select_history_commit(&mut self, sha: &str) {
        let Some(path) = self.sync_ui.begin_version(sha) else {
            return;
        };
        let current = match self.active_note_bytes(&path) {
            Ok(current) => current,
            Err(message) => {
                self.sync_ui.fail_version(message);
                return;
            }
        };
        self.run_sync_effect(Effect::HistoryVersion {
            path,
            sha: sha.to_owned(),
            current,
        });
    }

    /// Writes the selected version back, refusing while the open tab has unsaved changes.
    ///
    /// The editor's last saved bytes are the expected base, so the storage layer refuses when the
    /// file changed on disk in the meantime. A clean tab reloads from the vault once the write
    /// lands, and the file it replaced stays in the vault's trash.
    pub fn restore_history_version(&mut self) {
        let path = self.sync_ui.history.path.clone();
        let open = self.active_tab().and_then(|tab| {
            tab.note.as_ref().map(|note| {
                let clean = !tab.editor.dirty && !tab.editor.conflict && tab.editor.in_flight == 0;
                (note.path.as_str(), clean)
            })
        });
        if let Some(blocker) = history::restore_blocker(&path, open) {
            let message = match blocker {
                RestoreBlocker::NoNote => strings::label(Label::RestoreNeedsNote),
                RestoreBlocker::DifferentNote => strings::label(Label::RestoreOtherNote),
                RestoreBlocker::UnsavedChanges => strings::label(Label::RestoreUnsaved),
            };
            self.sync_ui.fail_restore(message.to_owned());
            return;
        }
        let expected = match self.active_tab() {
            Some(tab) => NoteBytes::new(tab.editor.saved.as_bytes().to_vec()),
            None => {
                self.sync_ui
                    .fail_restore(strings::label(Label::RestoreNeedsNote).to_owned());
                return;
            }
        };
        let Some((path, content)) = self.sync_ui.begin_restore() else {
            return;
        };
        self.run_sync_effect(Effect::RestoreVersion {
            path,
            expected,
            content,
        });
    }

    /// Creates the branch the panel's fields name.
    pub fn create_sync_branch(&mut self) {
        for effect in self.sync_ui.request_create_branch() {
            self.run_sync_effect(effect);
        }
    }

    /// The open note's whole source, including its frontmatter, when it is the requested note.
    fn active_note_bytes(&self, path: &str) -> Result<NoteBytes, String> {
        let tab = self
            .active_tab()
            .ok_or_else(|| strings::label(Label::RestoreNeedsNote).to_owned())?;
        let note = tab
            .note
            .as_ref()
            .ok_or_else(|| strings::label(Label::RestoreNeedsNote).to_owned())?;
        if note.path != path {
            return Err(strings::label(Label::RestoreOtherNote).to_owned());
        }
        Ok(NoteBytes::new(tab.editor.source().into_bytes()))
    }

    /// Flushes queued auto-sync changes cleanly on close with a bounded wait so exit never stalls.
    pub(crate) fn flush_sync_blocking(&mut self) {
        if !self.persist {
            return;
        }
        let Some(root) = self.sync_ui.root().map(Path::to_path_buf) else {
            return;
        };
        let Some(Effect::Sync(credential)) = self.sync_ui.sync_on_close() else {
            return;
        };
        let Ok(repo) = core_github::Repo::parse(&credential.repository) else {
            return;
        };
        let run = engine::Run {
            root,
            repo,
            branch: credential.branch.clone(),
            device: engine::device_name(),
            now: std::time::SystemTime::now(),
        };
        let sync_credential = credential.clone();
        let worker = self.sync_ui.worker();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new()
            .name("margen-sync-flush".to_owned())
            .spawn(move || {
                let _ = done_tx.send(sync_task(&worker, &run, &sync_credential, |_| {}));
            })
            .is_ok()
            && let Ok(result) = done_rx.recv_timeout(std::time::Duration::from_secs(3))
        {
            let event = match result {
                Ok(summary) => Event::Synced(Box::new(summary)),
                Err(engine::SyncFailure::PublicRepository(repository)) => {
                    Event::PublicRepository(repository)
                }
                Err(failure) => Event::SyncFailed(redact_with(&credential, failure.to_string())),
            };
            let _ = self.sync_ui.apply(event);
        }
    }

    /// Starts the work one effect names, unless this run must not touch disk or network.
    pub(crate) fn run_sync_effect(&mut self, effect: Effect) {
        if !self.persist {
            return;
        }
        let root = self.sync_ui.root().map(Path::to_path_buf);
        let worker = self.sync_ui.worker();
        if matches!(
            effect,
            Effect::StartOAuthLogin
                | Effect::PollOAuthPickup
                | Effect::ListOAuthRepos { .. }
                | Effect::CreateOAuthPrivateRepo { .. }
                | Effect::LinkOAuthTarget { .. }
                | Effect::SignOutOAuth { .. }
        ) {
            oauth::spawn_job(
                worker,
                self.sync_ui.auth_attempt,
                root,
                self.sync_ui.credential.clone(),
                effect,
            );
            return;
        }
        let Some(root) = root else { return };
        match effect {
            Effect::RequestCode => spawn_request_code(worker, self.sync_ui.auth_attempt),
            Effect::Poll { after } => {
                if let Some(code) = self.sync_ui.poll_code() {
                    spawn_poll(worker, self.sync_ui.auth_attempt, code, after);
                }
            }
            Effect::Store(credential) => spawn_store(worker, root, credential),
            Effect::Save(credential) => spawn_save(worker, root, credential),
            Effect::Forget => spawn_forget(worker, root),
            Effect::Scan => spawn_scan(worker, root, self.sync_ui.credential.clone()),
            Effect::Sync(credential) => spawn_sync(worker, root, credential),
            Effect::CheckRemote { credential, etag } => {
                spawn_remote_check(worker, credential, etag)
            }
            Effect::LoadConflict {
                original_path,
                copy_path,
            } => spawn_load_conflict(worker, root, original_path, copy_path),
            effect @ Effect::ResolveConflict { .. } => spawn_resolve_conflict(worker, root, effect),
            Effect::ConfirmPublic(repository) => spawn_confirm_public(worker, root, repository),
            Effect::CheckScope => spawn_scope(worker, self.sync_ui.credential.clone()),
            Effect::NoteHistory { path } => {
                spawn_history(worker, self.sync_ui.credential.clone(), path)
            }
            Effect::HistoryVersion { path, sha, current } => {
                spawn_version(worker, self.sync_ui.credential.clone(), path, sha, current)
            }
            Effect::RestoreVersion {
                path,
                expected,
                content,
            } => spawn_restore(worker, root, path, expected, content),
            Effect::CreateBranch { repository, branch } => {
                spawn_create_branch(worker, self.sync_ui.credential.clone(), repository, branch)
            }
            _ => unreachable!("OAuth effects are dispatched separately"),
        }
    }
}

/// Task-thread events, shared with the panel the same way the vault loader is.
#[derive(Clone, Default)]
pub struct Worker {
    inner: Arc<Mutex<WorkerInner>>,
    credential: CredentialGate,
    oauth: Arc<oauth::LoginAttempt>,
}

/// Serialises every write and removal of the credential file.
///
/// Sign-out bumps the generation under the lock. A write that was started before it carries an
/// older generation and is dropped, so a late save cannot bring the file back.
#[derive(Clone, Default)]
pub struct CredentialGate {
    generation: Arc<Mutex<u64>>,
}

impl CredentialGate {
    /// The generation a write started now belongs to.
    pub fn generation(&self) -> u64 {
        *self.generation.lock().unwrap()
    }

    /// Writes the credential unless a sign-out happened since `generation` was read.
    pub fn write(
        &self,
        generation: u64,
        root: &Path,
        credential: &GithubCredential,
    ) -> Result<bool, String> {
        let current = self.generation.lock().unwrap();
        if *current != generation {
            return Ok(false);
        }
        engine::write_credential(root, credential).map(|()| true)
    }

    fn link_oauth(
        &self,
        root: &Path,
        secret: &keyring::StoredOAuthSecret,
        selection: &LinkSelection,
    ) -> Result<GithubCredential, OAuthFailure> {
        let started = self.generation();
        let credential = engine::oauth_link(root, secret, selection)?;
        let mut generation = self.generation.lock().unwrap();
        if *generation != started {
            return Err(OAuthFailure::Local(
                "The GitHub link changed during review".into(),
            ));
        }
        engine::write_credential(root, &credential).map_err(OAuthFailure::Local)?;
        *generation += 1;
        Ok(credential)
    }

    /// Removes the credential file and supersedes every write started before.
    pub fn forget(&self, root: &Path) -> Result<(), String> {
        let mut current = self.generation.lock().unwrap();
        *current += 1;
        engine::forget_credential(root)
    }
}

#[derive(Default)]
struct WorkerInner {
    waker: Option<rune::Waker>,
    events: Vec<(Option<u64>, Event)>,
}

impl Worker {
    fn fresh(&self) -> Self {
        let worker = Self::default();
        let waker = self.inner.lock().unwrap().waker.clone();
        worker.inner.lock().unwrap().waker = waker;
        worker
    }

    /// The waker Rune hands the app in `setup`, so a delivered event reaches the next frame.
    pub fn set_waker(&self, waker: rune::Waker) {
        let pending = {
            let mut inner = self.inner.lock().unwrap();
            inner.waker = Some(waker);
            !inner.events.is_empty()
        };
        if pending {
            self.wake();
        }
    }

    fn take(&self, auth_attempt: u64) -> Vec<Event> {
        std::mem::take(&mut self.inner.lock().unwrap().events)
            .into_iter()
            .filter_map(|(attempt, event)| {
                attempt.is_none_or(|id| id == auth_attempt).then_some(event)
            })
            .collect()
    }

    fn deliver(&self, event: Event) {
        self.deliver_event(None, event);
    }

    fn deliver_event(&self, auth_attempt: Option<u64>, event: Event) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            inner.events.push((auth_attempt, event));
            inner.waker.clone()
        };
        if let Some(waker) = waker {
            waker();
        }
    }

    fn wake(&self) {
        let waker = self.inner.lock().unwrap().waker.clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}

/// Runs a future to completion on a task thread with the runtime `reqwest` needs.
#[cfg(not(target_arch = "wasm32"))]
fn blocking<F: std::future::Future>(work: F) -> Result<F::Output, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("no async runtime for GitHub: {error}"))?;
    Ok(runtime.block_on(work))
}

/// The web build has no native transport yet, so the panel reports that instead of freezing.
#[cfg(target_arch = "wasm32")]
fn blocking<F: std::future::Future>(_work: F) -> Result<F::Output, String> {
    Err("GitHub sync needs the desktop app".to_owned())
}

/// A client per request batch. Building one costs a TLS configuration, not a connection.
#[cfg(not(target_arch = "wasm32"))]
fn http() -> Result<core_github::ReqwestHttp, String> {
    core_github::ReqwestHttp::new().map_err(|error| error.to_string())
}

fn request_code_task(client_id: String, github_app: bool) -> Result<DeviceCode, String> {
    let flow = core_github::DeviceFlow::new(http()?, client_id);
    let scopes = if github_app { &[] } else { SCOPES };
    match blocking(async { flow.request_code(scopes).await })? {
        Ok(code) => Ok(code),
        Err(error) => Err(error.to_string()),
    }
}

fn poll_task(client_id: String, code: &DeviceCode) -> Result<TokenPoll, String> {
    let flow = core_github::DeviceFlow::new(http()?, client_id);
    match blocking(async { flow.poll(code).await })? {
        Ok(poll) => Ok(poll),
        Err(error) => Err(error.to_string()),
    }
}

fn sync_task(
    worker: &Worker,
    run: &engine::Run,
    credential: &GithubCredential,
    progress: impl FnMut(engine::Progress),
) -> Result<SyncSummary, engine::SyncFailure> {
    let token = Token::new(credential.token.clone());
    let result = if credential.uses_keyring() {
        with_runtime_http(worker, credential, |http| {
            blocking(engine::sync_with_policy(http, token, run, true, progress))
        })
        .and_then(|result| result)
    } else {
        http().and_then(|http| blocking(engine::sync(http, token, run, progress)))
    };
    result.map_err(engine::SyncFailure::Local)?
}

fn with_runtime_http<T>(
    worker: &Worker,
    credential: &GithubCredential,
    run: impl FnOnce(&oauth::OAuthHttp<'_, core_github::ReqwestHttp>) -> T,
) -> Result<T, String> {
    let reference = credential
        .credential_ref
        .as_deref()
        .filter(|_| credential.uses_keyring());
    let transport = oauth::desktop_http(reference, credential.account_id)
        .map_err(|failure| failure.to_string())?;
    let generation = worker.credential.generation();
    let result = run(&transport);
    if transport.needs_reconnect()
        && let Some(reference) = reference
    {
        worker.deliver(Event::OAuthRuntimeReconnect {
            credential_ref: reference.to_owned(),
            generation,
        });
    }
    Ok(result)
}

/// Redacts a task-thread message with the token that produced it.
fn redact_with(credential: &GithubCredential, message: impl Into<String>) -> String {
    redact::redacted(message, &[credential.token.as_str()])
}

fn spawn_load(worker: Worker, root: PathBuf) {
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-link", move || {
        task.deliver(Event::LinkLoaded(engine::read_credential(&root)));
    });
    if let Err(error) = result {
        worker.deliver(Event::LinkLoaded(Err(error.to_string())));
    }
}

fn spawn_request_code(worker: Worker, attempt: u64) {
    let (client_id, github_app) = client_id();
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-code", move || {
        let event = match request_code_task(client_id, github_app) {
            Ok(code) => Event::CodeReceived(code),
            Err(message) => Event::CodeFailed(message),
        };
        task.deliver_event(Some(attempt), event);
    });
    if let Err(error) = result {
        worker.deliver_event(Some(attempt), Event::CodeFailed(error.to_string()));
    }
}

fn spawn_poll(worker: Worker, attempt: u64, code: DeviceCode, after: u64) {
    let (client_id, _) = client_id();
    let task = worker.clone();
    let result = rune::task::spawn_after(
        "margen-sync-poll",
        std::time::Duration::from_secs(after.max(1)),
        move || {
            let event = match poll_task(client_id, &code) {
                Ok(poll) => Event::Polled(poll),
                Err(message) => Event::PollFailed(redact::redacted(
                    message,
                    &[&code.device_code, &code.user_code],
                )),
            };
            task.deliver_event(Some(attempt), event);
        },
    );
    if let Err(error) = result {
        worker.deliver_event(Some(attempt), Event::PollFailed(error.to_string()));
    }
}

/// Verifies the token, then writes the credential. The event carries the written credential, so
/// the panel never holds a token the file does not, or the reverse.
async fn store_token<H: core_github::HttpClient>(
    http: H,
    gate: &CredentialGate,
    generation: u64,
    root: &Path,
    credential: GithubCredential,
) -> Event {
    let Ok(repo) = core_github::Repo::parse(&credential.repository) else {
        return Event::TokenStoreFailed("expected a repository in owner/name format".to_owned());
    };
    let token = Token::new(credential.token.clone());
    match engine::account(http, token, &repo).await {
        Ok(login) => {
            let mut stored = credential.clone();
            stored.login = Some(redact_with(&credential, login));
            match gate.write(generation, root, &stored) {
                Ok(true) => Event::TokenStored(stored),
                Ok(false) => Event::TokenStoreFailed("signed out while signing in".to_owned()),
                Err(message) => Event::TokenStoreFailed(redact_with(&credential, message)),
            }
        }
        Err(failure) => Event::TokenStoreFailed(redact_with(&credential, failure.to_string())),
    }
}

fn spawn_store(worker: Worker, root: PathBuf, credential: GithubCredential) {
    let task = worker.clone();
    let gate = worker.credential.clone();
    let generation = gate.generation();
    let result = rune::task::spawn("margen-sync-token", move || {
        let event = match http().and_then(|http| {
            blocking(store_token(
                http,
                &gate,
                generation,
                &root,
                credential.clone(),
            ))
        }) {
            Ok(event) => event,
            Err(message) => Event::TokenStoreFailed(redact_with(&credential, message)),
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::TokenStoreFailed(error.to_string()));
    }
}

fn spawn_save(worker: Worker, root: PathBuf, credential: GithubCredential) {
    let task = worker.clone();
    let gate = worker.credential.clone();
    let generation = gate.generation();
    let result = rune::task::spawn("margen-sync-save", move || {
        let saved = gate
            .write(generation, &root, &credential)
            .map(|_| ())
            .map_err(|message| redact_with(&credential, message));
        task.deliver(Event::LinkSaved(saved));
    });
    if let Err(error) = result {
        worker.deliver(Event::LinkSaved(Err(error.to_string())));
    }
}

fn spawn_forget(worker: Worker, root: PathBuf) {
    let task = worker.clone();
    let gate = worker.credential.clone();
    let result = rune::task::spawn("margen-sync-forget", move || {
        task.deliver(Event::Forgotten(gate.forget(&root)));
    });
    if let Err(error) = result {
        worker.deliver(Event::Forgotten(Err(error.to_string())));
    }
}

fn spawn_scan(worker: Worker, root: PathBuf, credential: GithubCredential) {
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-scan", move || {
        let event = match scan(&root, &credential) {
            Ok(changes) => Event::Scanned(changes),
            Err(message) => Event::ScanFailed(redact_with(&credential, message)),
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::ScanFailed(error.to_string()));
    }
}

fn spawn_sync(worker: Worker, root: PathBuf, credential: GithubCredential) {
    let Ok(repo) = core_github::Repo::parse(&credential.repository) else {
        worker.deliver(Event::SyncFailed(
            "the repository is written as owner/name".to_owned(),
        ));
        return;
    };
    let run = engine::Run {
        root,
        repo,
        branch: credential.branch.clone(),
        device: engine::device_name(),
        now: std::time::SystemTime::now(),
    };
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-run", move || {
        let event = match sync_task(&task, &run, &credential, |progress| {
            task.deliver(Event::SyncProgress(progress));
        }) {
            Ok(mut summary) => {
                for warning in &mut summary.warnings {
                    if let engine::SyncWarning::Detail(message) = warning {
                        *message = redact_with(&credential, std::mem::take(message));
                    }
                }
                Event::Synced(Box::new(summary))
            }
            Err(engine::SyncFailure::PublicRepository(repository)) => {
                Event::PublicRepository(repository)
            }
            Err(failure) => Event::SyncFailed(redact_with(&credential, failure.to_string())),
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::SyncFailed(error.to_string()));
    }
}

async fn check_remote<H: core_github::HttpClient>(
    http: H,
    credential: &GithubCredential,
    etag: Option<&str>,
) -> Result<Event, core_github::GithubError> {
    let repo = Repo::parse(&credential.repository)?;
    let client = core_github::GithubClient::new(http, Token::new(credential.token.clone()));
    let response = match client.get_ref(&repo, &credential.branch, etag).await {
        Ok(response) => response,
        Err(core_github::GithubError::EmptyRepository { .. }) => {
            return Ok(Event::RemoteChecked {
                head: None,
                etag: None,
                not_modified: false,
            });
        }
        Err(error) => return Err(error),
    };
    Ok(Event::RemoteChecked {
        not_modified: response.git_ref.is_none(),
        head: response
            .git_ref
            .map(|reference| reference.commit_sha().to_owned()),
        etag: response.etag,
    })
}

fn spawn_remote_check(worker: Worker, credential: GithubCredential, etag: Option<String>) {
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-ref", move || {
        let checked = with_runtime_http(&task, &credential, |http| {
            blocking(async {
                let check = check_remote(http, &credential, etag.as_deref());
                if credential.uses_keyring() {
                    // The transport bounds each request. Do not cancel a refresh between
                    // rotating the token and storing its replacement.
                    check.await
                } else {
                    tokio::time::timeout(REF_REQUEST_TIMEOUT, check)
                        .await
                        .map_err(|_| "GitHub request failed: remote check timed out".to_owned())?
                }
                .map_err(|error| error.to_string())
            })?
        })
        .and_then(|result| result);
        task.deliver(
            checked.unwrap_or_else(|message| {
                Event::RemoteCheckFailed(redact_with(&credential, message))
            }),
        );
    });
    if let Err(error) = result {
        worker.deliver(Event::RemoteCheckFailed(error.to_string()));
    }
}

fn spawn_load_conflict(worker: Worker, root: PathBuf, original_path: String, copy_path: String) {
    let task = worker.clone();
    let path = copy_path.clone();
    let result = rune::task::spawn("margen-sync-conflict", move || {
        let result = engine::load_conflict(&root, &original_path, &path);
        task.deliver(Event::ConflictLoaded {
            copy_path: path,
            result,
        });
    });
    if let Err(error) = result {
        worker.deliver(Event::ConflictLoaded {
            copy_path,
            result: Err(error.to_string()),
        });
    }
}

fn spawn_resolve_conflict(worker: Worker, root: PathBuf, effect: Effect) {
    let Effect::ResolveConflict {
        choice,
        original_path,
        copy_path,
        expected_original_bytes,
        copy_bytes,
    } = effect
    else {
        unreachable!("the worker only executes a resolution here");
    };
    let task = worker.clone();
    let path = copy_path.clone();
    let result = rune::task::spawn("margen-sync-resolve", move || {
        let result = engine::resolve_conflict(
            &root,
            choice,
            &original_path,
            &path,
            expected_original_bytes.as_bytes(),
            copy_bytes.as_bytes(),
        );
        task.deliver(Event::ConflictResolved {
            copy_path: path,
            result,
        });
    });
    if let Err(error) = result {
        worker.deliver(Event::ConflictResolved {
            copy_path,
            result: Err(error.to_string()),
        });
    }
}

fn spawn_confirm_public(worker: Worker, root: PathBuf, repository: String) {
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-confirm", move || {
        task.deliver(Event::PublicConfirmed(engine::confirm_public(
            &root,
            &repository,
        )));
    });
    if let Err(error) = result {
        worker.deliver(Event::PublicConfirmed(Err(error.to_string())));
    }
}

fn spawn_scope(worker: Worker, credential: GithubCredential) {
    let Ok(repo) = Repo::parse(&credential.repository) else {
        worker.deliver(Event::ScopeChecked(Err(
            "the repository is written as owner/name".to_owned(),
        )));
        return;
    };
    let token = Token::new(credential.token.clone());
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-scope", move || {
        let event = match flatten(
            http().and_then(|http| blocking(connect::check_scope(http, token, &repo))),
        ) {
            Ok(report) => Event::ScopeChecked(Ok(report)),
            Err(message) => Event::ScopeChecked(Err(redact_with(&credential, message))),
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::ScopeChecked(Err(error.to_string())));
    }
}

fn spawn_history(worker: Worker, credential: GithubCredential, path: String) {
    let Ok(repo) = Repo::parse(&credential.repository) else {
        worker.deliver(Event::HistoryLoaded {
            path,
            result: Err("the repository is written as owner/name".to_owned()),
        });
        return;
    };
    let token = Token::new(credential.token.clone());
    let branch = credential.branch.clone();
    let request_path = path.clone();
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-history", move || {
        let loaded = flatten(
            with_runtime_http(&task, &credential, |http| {
                blocking(history::list_commits(
                    http,
                    token,
                    &repo,
                    &branch,
                    &request_path,
                ))
            })
            .and_then(|result| result),
        );
        let event = match loaded {
            Ok(entries) => Event::HistoryLoaded {
                path: request_path,
                result: Ok(entries),
            },
            Err(message) => Event::HistoryLoaded {
                path: request_path,
                result: Err(redact_with(&credential, message)),
            },
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::HistoryLoaded {
            path,
            result: Err(error.to_string()),
        });
    }
}

fn spawn_version(
    worker: Worker,
    credential: GithubCredential,
    path: String,
    sha: String,
    current: NoteBytes,
) {
    let Ok(repo) = Repo::parse(&credential.repository) else {
        worker.deliver(Event::HistoryVersionLoaded {
            sha,
            result: Err(VersionError::Remote(
                "the repository is written as owner/name".to_owned(),
            )),
        });
        return;
    };
    let token = Token::new(credential.token.clone());
    let loaded_sha = sha.clone();
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-version", move || {
        let loaded = flatten_error(
            with_runtime_http(&task, &credential, |http| {
                blocking(history::version_at(
                    http,
                    token,
                    &repo,
                    &path,
                    &loaded_sha,
                    &current,
                ))
            })
            .and_then(|result| result),
            VersionError::Remote,
        );
        let event = match loaded {
            Ok(version) => Event::HistoryVersionLoaded {
                sha: loaded_sha,
                result: Ok(version),
            },
            Err(error) => Event::HistoryVersionLoaded {
                sha: loaded_sha,
                result: Err(redact_version(error, &credential)),
            },
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::HistoryVersionLoaded {
            sha,
            result: Err(VersionError::Remote(error.to_string())),
        });
    }
}

fn spawn_restore(
    worker: Worker,
    root: PathBuf,
    path: String,
    expected: NoteBytes,
    content: NoteBytes,
) {
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-restore", move || {
        task.deliver(Event::HistoryRestored(history::restore(
            &root,
            &path,
            expected.as_bytes(),
            content.as_bytes(),
        )));
    });
    if let Err(error) = result {
        worker.deliver(Event::HistoryRestored(Err(RestoreError::Local(
            error.to_string(),
        ))));
    }
}

fn spawn_create_branch(
    worker: Worker,
    credential: GithubCredential,
    repository: String,
    branch: String,
) {
    let Ok(repo) = Repo::parse(&repository) else {
        worker.deliver(Event::BranchCreated(Err(BranchError::Remote(
            "the repository is written as owner/name".to_owned(),
        ))));
        return;
    };
    let token = Token::new(credential.token.clone());
    let requested = branch.clone();
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-branch", move || {
        let created = flatten_error(
            with_runtime_http(&task, &credential, |http| {
                blocking(connect::create_branch(http, token, &repo, &requested))
            })
            .and_then(|result| result),
            BranchError::Remote,
        );
        let event = match created {
            Ok(name) => Event::BranchCreated(Ok((repository, name))),
            Err(error) => Event::BranchCreated(Err(redact_branch(error, &credential))),
        };
        task.deliver(event);
    });
    if let Err(error) = result {
        worker.deliver(Event::BranchCreated(Err(BranchError::Remote(
            error.to_string(),
        ))));
    }
}

/// Collapses a runtime failure and a call failure into one answer.
fn flatten<T>(outcome: Result<Result<T, String>, String>) -> Result<T, String> {
    match outcome {
        Ok(inner) => inner,
        Err(message) => Err(message),
    }
}

/// Like [`flatten`], for a call whose own failure type is not a string.
fn flatten_error<T, E>(
    outcome: Result<Result<T, E>, String>,
    wrapper: impl FnOnce(String) -> E,
) -> Result<T, E> {
    match outcome {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error),
        Err(message) => Err(wrapper(message)),
    }
}

fn redact_version(error: VersionError, credential: &GithubCredential) -> VersionError {
    match error {
        VersionError::Remote(message) => VersionError::Remote(redact_with(credential, message)),
        other => other,
    }
}

fn redact_branch(error: BranchError, credential: &GithubCredential) -> BranchError {
    match error {
        BranchError::Remote(message) => BranchError::Remote(redact_with(credential, message)),
        other => other,
    }
}

/// Counts the local changes off the UI thread.
fn scan(root: &Path, credential: &GithubCredential) -> Result<PendingChanges, String> {
    let fs = LocalFs::open(root).map_err(|error| format!("{}: {error}", root.display()))?;
    let ignore_path = VaultPath::new(core_sync::SYNCIGNORE_PATH).expect("the ignore path is valid");
    let ignore = match crate::vault::block_on(fs.read_to_string(&ignore_path)) {
        Ok(source) => core_sync::SyncIgnore::parse(&source)
            .map_err(|error| format!("{}: {error}", ignore_path.as_str()))?,
        Err(core_vault::VaultError::NotFound { .. }) => core_sync::SyncIgnore::empty(),
        Err(error) => return Err(format!("{}: {error}", ignore_path.as_str())),
    };
    let listing = engine::collect_local(root, &ignore)?;
    let blobs = listing
        .files
        .into_iter()
        .map(|(path, content)| (path, core_sync::blob_sha(&content)))
        .collect::<BTreeMap<_, _>>();
    let state = read_state_for_scan(&fs)?;
    let target =
        core_sync::SyncTarget::new(credential.repository.clone(), credential.branch.clone());
    Ok(engine::count_pending(&blobs, &state, &target, &ignore))
}

fn read_state_for_scan(fs: &LocalFs) -> Result<core_sync::SyncState, String> {
    let path = VaultPath::new(core_sync::SYNC_STATE_PATH).expect("the state path is valid");
    match crate::vault::block_on(fs.read_to_string(&path)) {
        Ok(source) => core_sync::SyncState::from_json(&source)
            .map_err(|error| format!("{}: {error}", path.as_str())),
        Err(core_vault::VaultError::NotFound { .. }) => Ok(core_sync::SyncState::new()),
        Err(error) => Err(format!("{}: {error}", path.as_str())),
    }
}

#[cfg(test)]
mod tests;
