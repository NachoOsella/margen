//! GitHub sign-in through the same-origin session service: the sign-in screens' state and the
//! actions behind them.
//!
//! The GitHub token never reaches this module. The service keeps it encrypted and the browser
//! only holds a cookie it cannot read, so the state here is the account, the repository list and
//! what the user has chosen so far.

use core_github::Repo;
use core_web::{WebAuthStatus, WebAuthUser, WebRepoItem, WebRepoList};
use rune::{TextEdit, Tx};

use crate::{
    WebAppState,
    engine::{Action, AuthUpdate, Command, Issue},
};

/// Repository rows the picker draws at once; a longer match list asks for a narrower search.
pub(crate) const PICKER_ROWS: usize = 40;

/// Whether this address serves the session API.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Service {
    /// Nothing has answered yet; sign-in is offered and fails clearly if unavailable.
    #[default]
    Unknown,
    Available,
    /// The old Pages route: only the token form and QR pairing work here.
    Unavailable,
}

/// A session-service request in flight, so its button can show progress and ignore repeats.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthBusy {
    Status,
    Start,
    Repos,
    Create,
}

/// Something the user asked to switch away from while edits or reviews were queued.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchIntent {
    Repository,
    Account,
}

#[derive(Default)]
pub(crate) struct AuthUi {
    pub service: Service,
    pub busy: Option<AuthBusy>,
    /// The signed-in GitHub account, once the service reported one.
    pub user: Option<WebAuthUser>,
    /// The repository and branch the service session is already bound to, if any.
    pub bound: Option<(String, String)>,
    /// The account's usable private repositories; `None` until the first list arrives.
    pub repos: Option<WebRepoList>,
    pub filter: TextEdit,
    pub selected: Option<WebRepoItem>,
    pub branch: TextEdit,
    pub advanced: bool,
    pub creating: bool,
    pub new_name: TextEdit,
    pub new_description: TextEdit,
    /// The final confirmation before linking.
    pub review: bool,
    /// The fine-grained token form is expanded.
    pub token_form: bool,
    /// A connected user is choosing a different repository.
    pub choosing: bool,
    /// The GitHub authorization page the browser was sent to.
    pub redirect: Option<String>,
}

impl AuthUi {
    /// The private repositories matching the search, in the service's order.
    pub fn matches(&self) -> Vec<&WebRepoItem> {
        let query = self.filter.text.trim().to_lowercase();
        self.repos
            .iter()
            .flat_map(|list| &list.repos)
            .filter(|repo| query.is_empty() || repo.full_name.to_lowercase().contains(&query))
            .collect()
    }

    fn select(&mut self, repo: WebRepoItem) {
        self.branch = TextEdit::new(&repo.default_branch);
        self.selected = Some(repo);
        self.review = false;
    }

    /// Clears what the signed-in account chose, keeping the preferences of the screen.
    fn forget_account(&mut self) {
        let (service, token_form, choosing) = (self.service, self.token_form, self.choosing);
        *self = Self {
            service,
            token_form,
            choosing,
            ..Self::default()
        };
    }
}

impl WebAppState {
    /// Sends the browser to GitHub to sign in, or to sign in again after the session expired.
    pub(crate) fn sign_in_with_github(&mut self, tx: &mut Tx) {
        if self.auth.busy.is_some() || self.local_action.is_some() {
            return;
        }
        self.issue = None;
        self.auth.busy = Some(AuthBusy::Start);
        self.dispatch(
            Command::AuthStart {
                return_to: return_path(),
            },
            tx,
        );
    }

    /// Reconnects an expired session. The cached vault, its baseline and its queued edits and
    /// reviews stay in this browser; the vault resumes them when the browser comes back.
    pub(crate) fn reconnect(&mut self, tx: &mut Tx) {
        self.sign_in_with_github(tx);
    }

    pub(crate) fn check_session(&mut self, tx: &mut Tx) {
        if self.auth.busy.is_some() {
            return;
        }
        self.auth.busy = Some(AuthBusy::Status);
        self.dispatch(Command::AuthStatus, tx);
    }

    pub(crate) fn load_repos(&mut self, tx: &mut Tx) {
        if self.auth.busy.is_some() || self.auth.user.is_none() {
            return;
        }
        self.auth.busy = Some(AuthBusy::Repos);
        self.dispatch(Command::AuthRepos, tx);
    }

    pub(crate) fn select_repo(&mut self, full_name: &str) {
        let Some(repo) = self
            .auth
            .repos
            .iter()
            .flat_map(|list| &list.repos)
            .find(|repo| repo.full_name == full_name && repo.can_push)
            .cloned()
        else {
            return;
        };
        self.auth.select(repo);
        if matches!(self.issue, Some(Issue::TargetPending | Issue::Denied)) {
            self.issue = None;
        }
    }

    pub(crate) fn create_repo(&mut self, tx: &mut Tx) {
        if self.auth.busy.is_some() {
            return;
        }
        let name = self.auth.new_name.text.trim();
        if name.is_empty()
            || name.len() > 100
            || name.starts_with('.')
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            self.issue = Some(Issue::RepoName);
            return;
        }
        let description = self.auth.new_description.text.trim();
        let command = Command::CreateRepo {
            name: name.to_owned(),
            description: (!description.is_empty()).then(|| description.to_owned()),
        };
        self.issue = None;
        self.auth.busy = Some(AuthBusy::Create);
        self.dispatch(command, tx);
    }

    /// Whether the picker has a repository and branch the account can push to.
    pub(crate) fn can_review(&self) -> bool {
        self.auth
            .selected
            .as_ref()
            .is_some_and(|repo| repo.can_push)
            && !self.auth.branch.text.trim().is_empty()
    }

    pub(crate) fn review_target(&mut self, tx: &mut Tx) {
        if self.can_review() {
            self.auth.review = true;
            tx.focus_when_shown("oauth-connect", false);
        }
    }

    /// Binds the reviewed repository and runs the first sync. Nothing is linked before this.
    pub(crate) fn link_vault(&mut self, tx: &mut Tx) {
        if self.connecting || !self.auth.review || !self.can_review() {
            return;
        }
        let Some(repo) = self
            .auth
            .selected
            .as_ref()
            .and_then(|repo| Repo::parse(&repo.full_name).ok())
        else {
            self.issue = Some(Issue::Coordinates);
            return;
        };
        let branch = self.auth.branch.text.trim().to_owned();
        self.issue = None;
        self.connecting = true;
        self.dispatch(Command::OpenOAuth { repo, branch }, tx);
    }

    /// Switching never carries queued work to another repository or account: with work queued
    /// the user is asked to sync first, and nothing changes until they do.
    pub(crate) fn request_switch(&mut self, intent: SwitchIntent, tx: &mut Tx) {
        if self.local_action.is_some() || self.draft.is_some() || self.auth.busy.is_some() {
            return;
        }
        if self.connected && self.sync_status.pending > 0 {
            self.switch_guard = Some(intent);
            tx.focus_when_shown("switch-sync", false);
            return;
        }
        self.switch_guard = None;
        match intent {
            SwitchIntent::Repository => {
                self.menu_open = false;
                self.auth.choosing = true;
                self.auth.review = false;
                self.auth.selected = None;
                if self.auth.user.is_none() {
                    self.check_session(tx);
                } else {
                    self.load_repos(tx);
                }
            }
            SwitchIntent::Account => {
                self.auth.busy = Some(AuthBusy::Start);
                if self.connected {
                    self.local_action = Some(Action::SignOut);
                }
                self.dispatch(
                    Command::SwitchAccount {
                        return_to: return_path(),
                    },
                    tx,
                );
            }
        }
    }

    pub(crate) fn switch_sync_first(&mut self, tx: &mut Tx) {
        self.switch_guard = None;
        self.sync(tx);
        tx.focus_when_shown("menu-sync", false);
    }

    pub(crate) fn cancel_choosing(&mut self) {
        self.auth.choosing = false;
        self.auth.review = false;
        if self.issue == Some(Issue::TargetPending) {
            self.issue = None;
        }
    }

    pub(crate) fn apply_auth(&mut self, update: AuthUpdate, tx: &mut Tx) {
        match update {
            AuthUpdate::Status(status) => self.apply_status(status, tx),
            AuthUpdate::Unavailable => {
                self.auth.service = Service::Unavailable;
                self.auth.token_form = true;
            }
            AuthUpdate::Redirect(url) => {
                #[cfg(target_arch = "wasm32")]
                crate::browser::redirect(&url);
                self.auth.redirect = Some(url);
            }
            AuthUpdate::Repos(list) => {
                let bound = self.auth.bound.clone();
                self.auth.repos = Some(list);
                if self.auth.selected.is_none()
                    && let Some((repo, branch)) = bound
                {
                    self.select_repo(&repo);
                    if self.auth.selected.is_some() {
                        self.auth.branch = TextEdit::new(&branch);
                    }
                }
            }
            AuthUpdate::Created(repo) => {
                self.auth.creating = false;
                self.auth.new_name.clear();
                self.auth.new_description.clear();
                self.auth.filter.clear();
                let list = self.auth.repos.get_or_insert_with(WebRepoList::default);
                list.repos.retain(|known| known.full_name != repo.full_name);
                list.repos.insert(0, repo.clone());
                self.auth.select(repo);
            }
        }
    }

    fn apply_status(&mut self, status: WebAuthStatus, tx: &mut Tx) {
        self.auth.service = Service::Available;
        let user = status
            .user
            .filter(|_| status.authenticated && !status.expired);
        if user.as_ref().map(|u| u.id) != self.auth.user.as_ref().map(|u| u.id) {
            self.auth.forget_account();
            self.auth.service = Service::Available;
        }
        self.auth.bound = status.repo.zip(status.branch);
        self.auth.user = user;
        if self.auth.user.is_some()
            && (!self.connected || self.auth.choosing)
            && self.auth.repos.is_none()
        {
            self.load_repos(tx);
        }
    }
}

/// Where GitHub sends the browser back to: this page, never its fragment.
fn return_path() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        crate::browser::return_path()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        "/".to_owned()
    }
}
