//! The GitHub sync panel: sign in, watch the local change count, and run one sync at a time.
//!
//! The window never waits on the network. [`SyncUi`] is a small state machine: it takes an event
//! from a task thread and returns the [`Effect`]s the shell should start, so the panel repaints
//! from memory and every request, disk walk and sync happens on a task thread. The same machine
//! is what the tests drive, without a socket or a vault.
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

mod engine;
mod redact;
pub mod view;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_config::{GithubCredential, commands as ids};
use core_github::{DeviceCode, Token, TokenPoll};
use core_vault::{LocalFs, Storage, VaultPath};
use rune::{TextEdit, Tx};

use crate::State;
use crate::commands::Command;

pub use engine::{PendingChanges, SyncSummary};

/// The environment variable holding the GitHub OAuth app's public client id.
///
/// The device flow needs one. A client id is not secret, but it belongs to the person running the
/// build rather than to the repository, so it is read from the environment instead of being
/// committed.
pub const CLIENT_ID_VARIABLE: &str = "MARGEN_GITHUB_CLIENT_ID";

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
    /// Writing the credential or the target.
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
        matches!(self, Self::RequestingCode | Self::Awaiting | Self::Saving)
    }

    /// The state line the panel leads with.
    pub fn title(self) -> &'static str {
        match self {
            Self::SignedOut => "Not connected",
            Self::RequestingCode => "Contacting GitHub",
            Self::Awaiting => "Waiting for authorization",
            Self::Saving => "Saving",
            Self::Idle => "Connected",
            Self::Running => "Syncing",
            Self::Failed => "Sync stopped",
        }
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

impl Pending {
    /// The panel's line under the account.
    pub fn describe(&self) -> String {
        match self {
            Self::Unknown => "Local changes are not counted yet".to_owned(),
            Self::Counting => "Counting local changes".to_owned(),
            Self::Known(changes) => changes.describe(),
            Self::Failed => "Local changes could not be counted".to_owned(),
        }
    }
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
    /// A sync finished.
    Synced(Box<SyncSummary>),
    /// A sync stopped.
    SyncFailed(String),
    /// A sync stopped because the repository is public and not yet confirmed.
    PublicRepository(String),
    /// The confirmation to upload to a public repository was written.
    PublicConfirmed(Result<(), String>),
}

/// Work the shell starts after [`SyncUi::apply`] returns.
///
/// Nothing below runs on the UI thread; each one becomes a task-thread request.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Ask GitHub for a device code.
    RequestCode,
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
    /// Remember that this vault may upload to the named public repository.
    ConfirmPublic(String),
}

/// The sync panel's state.
pub struct SyncUi {
    /// Whether the panel is on screen.
    pub open: bool,
    /// The state machine's current phase.
    pub phase: Phase,
    /// The GitHub link: repository, branch, account and token.
    credential: GithubCredential,
    /// Local changes waiting to be pushed.
    pub pending: Pending,
    /// The redacted error to show.
    pub error: Option<String>,
    /// The last result line.
    pub notice: Option<String>,
    /// The public repository waiting for the person's confirmation.
    pub public_repository: Option<String>,
    /// Set when the last sync changed files in the vault, so the app reloads its tree and index.
    refresh_wanted: bool,
    /// Conflict copies from the last sync.
    pub copies: Vec<String>,
    /// The code the person types at [`SyncUi::verification_uri`].
    pub user_code: Option<String>,
    /// The page where the code is entered.
    pub verification_uri: Option<String>,
    /// Repository field, committed on Return.
    pub repository_field: TextEdit,
    /// Branch field, committed on Return.
    pub branch_field: TextEdit,
    /// The clock the last-sync line is relative to.
    pub now: u64,
    /// The device code being polled. Its own `Debug` redacts the secret half.
    code: Option<DeviceCode>,
    /// Seconds between polls, raised when GitHub asks to slow down.
    interval: u64,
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
            repository_field: edit_of(&credential.repository),
            branch_field: edit_of(&credential.branch),
            credential,
            pending: Pending::Unknown,
            error: None,
            notice: None,
            public_repository: None,
            refresh_wanted: false,
            copies: Vec::new(),
            user_code: None,
            verification_uri: None,
            now: engine::unix_now(),
            code: None,
            interval: 5,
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
        self.pending = Pending::Unknown;
        self.error = None;
        self.notice = None;
        self.copies.clear();
        self.public_repository = None;
        if !persist {
            self.phase = Phase::SignedOut;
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
        if !matches!(self.pending, Pending::Known(_)) {
            self.pending = Pending::Counting;
        }
        vec![Effect::Scan]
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
                vec![Effect::Scan]
            }
            Event::LinkLoaded(Err(message)) => {
                self.fail(message);
                vec![]
            }
            Event::CodeReceived(code) => {
                self.interval = code.interval.max(5);
                self.user_code = Some(code.user_code.clone());
                self.verification_uri = Some(code.verification_uri.clone());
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
            Event::TokenStored(credential) => {
                self.set_credential(credential);
                self.phase = Phase::Idle;
                self.notice = Some("Signed in".to_owned());
                self.error = None;
                self.pending = Pending::Counting;
                vec![Effect::Scan]
            }
            Event::TokenStoreFailed(message) => {
                self.phase = Phase::SignedOut;
                self.fail(message);
                vec![]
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
                    Ok(()) => self.error = None,
                    Err(message) => self.fail(message),
                }
                vec![]
            }
            Event::Forgotten(Ok(())) => {
                self.set_credential(GithubCredential::default());
                self.phase = Phase::SignedOut;
                self.pending = Pending::Unknown;
                self.copies.clear();
                self.notice = Some("Signed out".to_owned());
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
                self.fail(message);
                vec![]
            }
            Event::Synced(summary) => {
                let summary = *summary;
                self.phase = Phase::Idle;
                self.credential.last_synced_at = Some(summary.finished_at);
                self.refresh_wanted = summary.downloaded > 0
                    || summary.deleted_locally > 0
                    || !summary.copies.is_empty();
                self.copies = summary.copies.clone();
                self.notice = Some(summary.describe());
                self.error = None;
                self.now = engine::unix_now();
                self.pending = Pending::Counting;
                let mut effects = vec![Effect::Scan];
                if self.persist {
                    effects.push(Effect::Save(self.credential.clone()));
                }
                effects
            }
            Event::PublicRepository(repository) => {
                self.phase = Phase::Failed;
                self.public_repository = Some(repository);
                self.notice = None;
                self.error = Some(
                    "The repository is public, so anyone could read these notes. Nothing was sent."
                        .to_owned(),
                );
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
                self.fail(message);
                self.pending = Pending::Counting;
                vec![Effect::Scan]
            }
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
                self.fail("the code expired before it was authorized; ask for a new one");
                vec![]
            }
            TokenPoll::Denied => {
                self.clear_code();
                self.phase = Phase::SignedOut;
                self.fail("the authorization was declined");
                vec![]
            }
            TokenPoll::Authorized { token, scope, .. } => {
                self.clear_code();
                self.phase = Phase::Saving;
                let credential = GithubCredential {
                    token: token.expose().to_owned(),
                    scopes: scope.split_whitespace().map(str::to_owned).collect(),
                    login: None,
                    ..self.credential.clone()
                };
                vec![Effect::Store(credential)]
            }
        }
    }

    /// Starts the device flow. Refused while a sync runs or a write is under way.
    pub fn request_sign_in(&mut self) -> Vec<Effect> {
        if self.phase.is_running() || self.phase.is_waiting() {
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
        if let Err(message) = client_id() {
            self.phase = Phase::SignedOut;
            self.fail(message);
            return vec![];
        }
        self.phase = Phase::RequestingCode;
        vec![Effect::RequestCode]
    }

    /// Gives up on the code and goes back to the signed-out panel.
    pub fn cancel_sign_in(&mut self) -> Vec<Effect> {
        if self.phase != Phase::Awaiting && self.phase != Phase::RequestingCode {
            return vec![];
        }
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
    /// An empty repository field means the person has not set a target yet and nothing changes.
    /// An invalid one is reported and leaves the stored target alone.
    fn capture_target(&mut self) -> Result<(), String> {
        let repository = self.repository_field.text.trim().to_owned();
        let branch = self.branch_field.text.trim().to_owned();
        if repository.is_empty() {
            return Ok(());
        }
        parse_target(&repository, &branch)?;
        self.credential.repository = repository;
        self.credential.branch = branch;
        Ok(())
    }

    /// Runs one sync. A second request while one is running does nothing.
    pub fn request_sync(&mut self) -> Vec<Effect> {
        if self.phase.is_running() || self.phase.is_waiting() {
            return vec![];
        }
        // A target typed but not committed still counts: the person pressed Sync, not Return.
        if let Err(message) = self.capture_target() {
            self.phase = Phase::Failed;
            self.fail(message);
            return vec![];
        }
        if !self.credential.is_linked() {
            self.phase = Phase::SignedOut;
            self.fail("sign in with GitHub first");
            return vec![];
        }
        self.phase = Phase::Running;
        self.public_repository = None;
        self.error = None;
        self.notice = Some("Syncing".to_owned());
        vec![Effect::Sync(self.credential.clone())]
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
        if self.phase.is_running() {
            return vec![];
        }
        self.phase = Phase::Saving;
        vec![Effect::Forget]
    }

    /// Applies the repository and branch fields, writing the device file.
    pub fn save_target(&mut self) -> Vec<Effect> {
        if self.phase.is_running() {
            return vec![];
        }
        if self.repository_field.text.trim().is_empty() {
            self.fail("set the repository to owner/name before syncing");
            return vec![];
        }
        if let Err(message) = self.capture_target() {
            self.fail(message);
            return vec![];
        }
        self.error = None;
        self.notice = Some("Repository saved".to_owned());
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

    /// Takes the events that arrived since the last frame.
    pub fn take_events(&self) -> Vec<Event> {
        self.worker.take()
    }

    /// Whether the last sync changed local files; reading it clears it.
    pub(crate) fn take_refresh(&mut self) -> bool {
        std::mem::take(&mut self.refresh_wanted)
    }

    /// Refreshes the clock the last-sync line is relative to.
    pub fn tick(&mut self, now: u64) {
        self.now = now;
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
            scopes: vec!["repo".to_owned()],
            token: "preview-token".to_owned(),
            last_synced_at: Some(now.saturating_sub(420)),
        });
        self.phase = Phase::Idle;
        self.pending = Pending::Known(PendingChanges {
            added: 1,
            modified: 2,
            deleted: 0,
        });
        self.notice = Some("2 sent, 1 received, 1 conflict copy kept".to_owned());
        self.copies = vec![
            "Pitches/Local LLMs make note-taking private again (conflict 2026-11-30).md".to_owned(),
        ];
        self.now = now;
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
        self.verification_uri = Some("https://github.com/login/device".to_owned());
        self.notice = None;
        self.copies.clear();
    }

    fn set_credential(&mut self, credential: GithubCredential) {
        self.repository_field = edit_of(&credential.repository);
        self.branch_field = edit_of(&credential.branch);
        self.credential = credential;
    }

    fn clear_code(&mut self) {
        self.code = None;
        self.user_code = None;
        self.verification_uri = None;
    }

    /// Stores a redacted failure.
    fn fail(&mut self, message: impl Into<String>) {
        let secrets = [self.credential.token.as_str()];
        self.error = Some(redact::redacted(message, &secrets));
    }
}

/// Checks `owner/name` and a branch name before they are stored.
fn parse_target(repository: &str, branch: &str) -> Result<(), String> {
    if repository.trim().is_empty() {
        return Err("set the repository to owner/name before syncing".to_owned());
    }
    let invalid = || "the repository is written as owner/name, for example margen/notes".to_owned();
    if !repository.contains('/') || core_github::Repo::parse(repository).is_err() {
        return Err(invalid());
    }
    if branch.trim().is_empty() {
        return Err("set the branch to sync".to_owned());
    }
    Ok(())
}

/// The OAuth client id, from the environment.
fn client_id() -> Result<String, String> {
    match std::env::var(CLIENT_ID_VARIABLE) {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_owned()),
        _ => Err(format!(
            "GitHub sign-in needs an OAuth app client id; set {CLIENT_ID_VARIABLE} before starting Margen"
        )),
    }
}

/// The commands the panel adds to the palette and the hotkeys.
pub fn commands() -> Vec<Command> {
    vec![Command::new(
        ids::SYNC,
        "GitHub: Open the sync panel",
        |state, tx| state.open_sync_panel(tx),
    )]
}

impl State {
    /// Adds the sync events to the shell's poll. Returns whether anything changed.
    pub(crate) fn poll_sync(&mut self) -> bool {
        let mut changed = false;
        for event in self.sync_ui.take_events() {
            changed = true;
            for effect in self.sync_ui.apply(event) {
                self.run_sync_effect(effect);
            }
        }
        self.sync_ui.tick(engine::unix_now());
        if self.sync_ui.take_refresh() {
            self.refresh_after_sync();
        }
        changed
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
        tx.focus("sync:primary", true);
    }

    /// Hides the panel and returns focus to where it was.
    pub fn close_sync_panel(&mut self, tx: &mut Tx) {
        if !self.sync_ui.open {
            return;
        }
        self.sync_ui.open = false;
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
        for effect in self.sync_ui.request_sign_in() {
            self.run_sync_effect(effect);
        }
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

    /// Starts the work one effect names, unless this run must not touch disk or network.
    pub(crate) fn run_sync_effect(&mut self, effect: Effect) {
        if !self.persist {
            return;
        }
        if matches!(effect, Effect::Scan) && !self.sync_ui.open {
            // A scan only feeds the panel; skip it while the panel is closed.
            return;
        }
        let Some(root) = self.sync_ui.root().map(Path::to_path_buf) else {
            return;
        };
        let worker = self.sync_ui.worker();
        match effect {
            Effect::RequestCode => spawn_request_code(worker),
            Effect::Poll { after } => {
                if let Some(code) = self.sync_ui.poll_code() {
                    spawn_poll(worker, code, after);
                }
            }
            Effect::Store(credential) => spawn_store(worker, root, credential),
            Effect::Save(credential) => spawn_save(worker, root, credential),
            Effect::Forget => spawn_forget(worker, root),
            Effect::Scan => spawn_scan(worker, root, self.sync_ui.credential.clone()),
            Effect::Sync(credential) => spawn_sync(worker, root, credential),
            Effect::ConfirmPublic(repository) => spawn_confirm_public(worker, root, repository),
        }
    }
}

/// Task-thread events, shared with the panel the same way the vault loader is.
#[derive(Clone, Default)]
pub struct Worker {
    inner: Arc<Mutex<WorkerInner>>,
    credential: CredentialGate,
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
    events: Vec<Event>,
}

impl Worker {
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

    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut self.inner.lock().unwrap().events)
    }

    fn deliver(&self, event: Event) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            inner.events.push(event);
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

fn request_code_task(client_id: String) -> Result<DeviceCode, String> {
    let flow = core_github::DeviceFlow::new(http()?, client_id);
    match blocking(async { flow.request_code(SCOPES).await })? {
        Ok(code) => Ok(code),
        Err(error) => Err(error.to_string()),
    }
}

fn poll_task(client_id: String, code: DeviceCode) -> Result<TokenPoll, String> {
    let flow = core_github::DeviceFlow::new(http()?, client_id);
    match blocking(async { flow.poll(&code).await })? {
        Ok(poll) => Ok(poll),
        Err(error) => Err(error.to_string()),
    }
}

fn sync_task(run: &engine::Run, token: Token) -> Result<SyncSummary, engine::SyncFailure> {
    let http = http().map_err(engine::SyncFailure::Local)?;
    blocking(engine::sync(http, token, run)).map_err(engine::SyncFailure::Local)?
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

fn spawn_request_code(worker: Worker) {
    let client_id = match client_id() {
        Ok(client_id) => client_id,
        Err(message) => {
            worker.deliver(Event::CodeFailed(message));
            return;
        }
    };
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-code", move || {
        task.deliver(match request_code_task(client_id) {
            Ok(code) => Event::CodeReceived(code),
            Err(message) => Event::CodeFailed(message),
        });
    });
    if let Err(error) = result {
        worker.deliver(Event::CodeFailed(error.to_string()));
    }
}

fn spawn_poll(worker: Worker, code: DeviceCode, after: u64) {
    let client_id = match client_id() {
        Ok(client_id) => client_id,
        Err(message) => {
            worker.deliver(Event::CodeFailed(message));
            return;
        }
    };
    let task = worker.clone();
    let result = rune::task::spawn_after(
        "margen-sync-poll",
        std::time::Duration::from_secs(after.max(1)),
        move || {
            task.deliver(match poll_task(client_id, code) {
                Ok(poll) => Event::Polled(poll),
                Err(message) => Event::PollFailed(message),
            });
        },
    );
    if let Err(error) = result {
        worker.deliver(Event::PollFailed(error.to_string()));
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
    let token = Token::new(credential.token.clone());
    match engine::account(http, token).await {
        Ok(login) => {
            let mut stored = credential.clone();
            stored.login = Some(login);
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
    let token = Token::new(credential.token.clone());
    let task = worker.clone();
    let result = rune::task::spawn("margen-sync-run", move || {
        let event = match sync_task(&run, token) {
            Ok(summary) => Event::Synced(Box::new(summary)),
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
