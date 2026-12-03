use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    rc::Rc,
};

use core_github::{PairingPayload, Repo, Token};
use core_review::Rating;
use core_vault::VaultPath;
use core_web::WebCardPrompt;
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::{
    engine::{Action, Command, Issue, SyncStatus, Vault, WebEvent},
    explorer::FileRows,
    render_md::ReaderDocument,
};

/// A heading a link asked to show once the target note's view is mounted.
pub(crate) struct HeadingReveal {
    path: VaultPath,
    key: String,
}

/// The parsed note the reader last rendered, kept across commits until the vault's content
/// revision changes.
pub(crate) struct NoteMarkdown {
    path: VaultPath,
    revision: u64,
    document: Rc<ReaderDocument>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pane {
    #[default]
    Files,
    Note,
    Search,
    Study,
}

#[derive(Default)]
pub(crate) enum Study {
    #[default]
    Hub,
    Session {
        remaining: VecDeque<WebCardPrompt>,
        total: usize,
        revealed: bool,
        reviewed: usize,
    },
    Done(usize),
}

pub(crate) struct Draft {
    pub base: String,
    pub edit: TextEdit,
}

pub struct WebAppState {
    pub(crate) spanish: bool,
    pub(crate) light: bool,
    pub(crate) narrow: bool,
    pub(crate) connecting: bool,
    pub(crate) connected: bool,
    pub(crate) syncing: bool,
    pub(crate) offline: bool,
    pub(crate) local_action: Option<Action>,
    pub(crate) issue: Option<Issue>,
    pub(crate) gpu_fallback: bool,
    pub(crate) repo: TextEdit,
    pub(crate) branch: TextEdit,
    pub(crate) token: TextEdit,
    pub(crate) vault: Vault,
    pub(crate) sync_status: SyncStatus,
    pub(crate) pane: Pane,
    pub(crate) note: Option<VaultPath>,
    pub(crate) draft: Option<Draft>,
    pub(crate) query: TextEdit,
    pub(crate) collapsed: BTreeSet<VaultPath>,
    pub(crate) study: Study,
    pub(crate) conflicts_open: bool,
    pub(crate) menu_open: bool,
    pub(crate) pending_reveal: Option<HeadingReveal>,
    pub(crate) markdown: RefCell<Option<NoteMarkdown>>,
    pub(crate) file_rows: RefCell<Option<FileRows>>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) handle: Option<rune::AppHandle<Self>>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) next_poll: f64,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) preview: core_web::WebVaultStore<core_web::MemoryCache>,
}

impl Default for WebAppState {
    fn default() -> Self {
        Self {
            spanish: false,
            light: false,
            narrow: true,
            connecting: false,
            connected: false,
            syncing: false,
            offline: false,
            local_action: None,
            issue: None,
            gpu_fallback: false,
            repo: TextEdit::default(),
            branch: TextEdit::new("main"),
            token: TextEdit::default().secure(),
            vault: Vault::default(),
            sync_status: SyncStatus::default(),
            pane: Pane::Files,
            note: None,
            draft: None,
            query: TextEdit::default(),
            collapsed: BTreeSet::new(),
            study: Study::Hub,
            conflicts_open: false,
            menu_open: false,
            pending_reveal: None,
            markdown: RefCell::new(None),
            file_rows: RefCell::new(None),
            #[cfg(target_arch = "wasm32")]
            handle: None,
            #[cfg(target_arch = "wasm32")]
            next_poll: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            preview: core_web::WebVaultStore::new(core_web::MemoryCache::new()),
        }
    }
}

impl WebAppState {
    pub(crate) fn dispatch(&mut self, command: Command, tx: &mut Tx) {
        #[cfg(target_arch = "wasm32")]
        if let Some(handle) = &self.handle {
            tx.instant();
            crate::browser::dispatch(command, handle.clone());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::engine::{
                execute,
                preview::{DemoHttp, ready},
            };
            let now = if self.connected {
                crate::demo_now()
            } else {
                core_web::clock::now_utc()
            };
            let event = ready(execute(
                &mut self.preview,
                command,
                &DemoHttp,
                now,
                self.vault.today.map(|date| (date, self.vault.revision)),
            ));
            self.apply_web_event(event, tx);
        }
    }

    pub(crate) fn apply_web_event(&mut self, event: WebEvent, tx: &mut Tx) {
        let WebEvent {
            action,
            result,
            vault,
            status,
            connected,
        } = event;
        self.sync_status = status;
        if self.sync_status.conflicts.is_empty() {
            self.conflicts_open = false;
        }
        if let Some(vault) = vault {
            self.vault = vault;
            if self.draft.is_none()
                && self
                    .note
                    .as_ref()
                    .is_some_and(|path| self.vault.note(path).is_none())
            {
                self.note = None;
            }
        }
        match action {
            Action::Session => {
                self.connecting = false;
                self.connected = connected;
                self.offline = result == Err(Issue::Offline);
            }
            Action::Sync => {
                self.syncing = false;
                self.offline = result == Err(Issue::Offline);
            }
            _ => self.local_action = None,
        }
        match (action, result) {
            (Action::SignOut, Ok(())) => {
                let (spanish, light, narrow, gpu_fallback) =
                    (self.spanish, self.light, self.narrow, self.gpu_fallback);
                #[cfg(target_arch = "wasm32")]
                let handle = self.handle.take();
                #[cfg(not(target_arch = "wasm32"))]
                let preview = std::mem::replace(
                    &mut self.preview,
                    core_web::WebVaultStore::new(core_web::MemoryCache::new()),
                );
                *self = Self {
                    spanish,
                    light,
                    narrow,
                    gpu_fallback,
                    #[cfg(not(target_arch = "wasm32"))]
                    preview,
                    #[cfg(target_arch = "wasm32")]
                    handle,
                    ..Self::default()
                };
            }
            (Action::Save, Ok(())) => {
                self.draft = None;
                self.issue = None;
                tx.scroll_to_instant("note-body", 0.0, 0.0);
            }
            (Action::Review, Ok(())) => {
                self.issue = None;
                self.advance(true, tx);
            }
            (Action::Resolve, Ok(())) => self.issue = None,
            (Action::Sync | Action::Session, Err(Issue::Offline)) if connected => {}
            (_, Err(issue)) => self.issue = Some(issue),
            (Action::Sync | Action::Session, Ok(())) => {
                if matches!(
                    self.issue,
                    Some(Issue::Offline | Issue::Sync | Issue::Denied)
                ) {
                    self.issue = None;
                }
            }
        }
        tx.instant();
    }

    pub(crate) fn connect(&mut self, tx: &mut Tx) {
        if self.connecting || self.connected {
            return;
        }
        let branch = self.branch.text.trim();
        let token = self.token.text.trim();
        if self.repo.text.trim().is_empty() || branch.is_empty() || token.is_empty() {
            self.issue = Some(Issue::Fields);
            return;
        }
        let Ok(repo) = Repo::parse(self.repo.text.trim()) else {
            self.issue = Some(Issue::Coordinates);
            return;
        };
        let pair = PairingPayload {
            repo,
            branch: branch.to_owned(),
            token: Token::new(token),
        };
        self.token.clear();
        self.issue = None;
        self.connecting = true;
        self.dispatch(Command::Connect(pair), tx);
    }

    pub(crate) fn sync(&mut self, tx: &mut Tx) {
        if !self.connected || self.syncing || self.local_action == Some(Action::SignOut) {
            return;
        }
        self.syncing = true;
        self.dispatch(Command::Sync, tx);
    }

    pub(crate) fn sign_out(&mut self, tx: &mut Tx) {
        if self.local_action.is_some() || self.draft.is_some() {
            return;
        }
        self.local_action = Some(Action::SignOut);
        self.dispatch(Command::SignOut, tx);
    }

    pub(crate) fn open(&mut self, path: VaultPath, tx: &mut Tx) {
        self.open_at(path, None, tx);
    }

    pub(crate) fn open_at(&mut self, path: VaultPath, heading: Option<&str>, tx: &mut Tx) {
        // Navigation never silently drops a draft, including when a recent sync changed the note.
        let current = self.note.as_ref() == Some(&path);
        if self.draft.is_some() && !current {
            return;
        }
        let Some(source) = self.vault.note(&path) else {
            return;
        };
        let target =
            heading.map(|heading| self.note_markdown(&path, source).heading_target(heading));
        let same_reader = current && self.pane == Pane::Note && !self.conflicts_open;
        self.note = Some(path.clone());
        self.pane = Pane::Note;
        self.conflicts_open = false;
        self.pending_reveal = None;
        match target {
            Some(key) if same_reader => tx.scroll_into_view_in("note-body", key),
            // Wait for layout to know the new reader's virtual rows.
            Some(key) => self.pending_reveal = Some(HeadingReveal { path, key }),
            None => tx.scroll_to_instant("note-body", 0.0, 0.0),
        }
    }

    pub(crate) fn has_heading_reveal(&self, path: &VaultPath) -> bool {
        self.pending_reveal
            .as_ref()
            .is_some_and(|reveal| reveal.path == *path)
    }

    pub(crate) fn take_heading_reveal(&mut self, path: &VaultPath) -> Option<String> {
        if !self.has_heading_reveal(path) {
            return None;
        }
        self.pending_reveal.take().map(|reveal| reveal.key)
    }

    /// The parsed note, sharing the last parse while the note's source is unchanged.
    pub(crate) fn note_markdown(&self, path: &VaultPath, source: &str) -> Rc<ReaderDocument> {
        let mut slot = self.markdown.borrow_mut();
        if let Some(cache) = slot.as_ref()
            && cache.path == *path
            && cache.revision == self.vault.revision
        {
            return Rc::clone(&cache.document);
        }
        let document = Rc::new(ReaderDocument::new(source));
        *slot = Some(NoteMarkdown {
            path: path.clone(),
            revision: self.vault.revision,
            document: Rc::clone(&document),
        });
        document
    }

    pub(crate) fn edit(&mut self, tx: &mut Tx) {
        if let Some(base) = self.note.as_ref().and_then(|path| self.vault.note(path)) {
            self.draft = Some(Draft {
                base: base.to_owned(),
                edit: TextEdit::new(base),
            });
            tx.focus_when_shown("editor", false);
        }
    }

    pub(crate) fn save(&mut self, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        let (Some(path), Some(draft)) = (&self.note, &self.draft) else {
            return;
        };
        let command = Command::Save {
            path: path.clone(),
            base: draft.base.clone(),
            draft: draft.edit.text.clone(),
        };
        self.local_action = Some(Action::Save);
        self.dispatch(command, tx);
    }

    pub(crate) fn cancel_edit(&mut self) {
        if self.local_action != Some(Action::Save) {
            self.draft = None;
            if matches!(self.issue, Some(Issue::Changed | Issue::Cache)) {
                self.issue = None;
            }
        }
    }

    /// Starts a session over today's queue, or only `deck`'s cards when one is given.
    pub(crate) fn start_review(&mut self, deck: Option<&str>, tx: &mut Tx) {
        let remaining: VecDeque<_> = self
            .vault
            .queue
            .due
            .iter()
            .chain(&self.vault.queue.new)
            .filter(|card| deck.is_none_or(|deck| card.deck == deck))
            .cloned()
            .collect();
        if !remaining.is_empty() {
            self.study = Study::Session {
                total: remaining.len(),
                remaining,
                revealed: false,
                reviewed: 0,
            };
            tx.scroll_to_instant("study-body", 0.0, 0.0);
        }
    }

    pub(crate) fn reveal(&mut self) {
        if let Study::Session { revealed, .. } = &mut self.study {
            *revealed = true;
        }
    }

    pub(crate) fn rate(&mut self, rating: Rating, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        let Study::Session {
            remaining,
            revealed: true,
            ..
        } = &self.study
        else {
            return;
        };
        let Some(card) = remaining.front() else {
            return;
        };
        let command = Command::Review {
            id: card.card_id.clone(),
            rating,
        };
        self.local_action = Some(Action::Review);
        self.dispatch(command, tx);
    }

    pub(crate) fn advance(&mut self, rated: bool, tx: &mut Tx) {
        if self.local_action == Some(Action::Review) {
            return;
        }
        if let Study::Session {
            remaining,
            revealed,
            reviewed,
            ..
        } = &mut self.study
        {
            remaining.pop_front();
            *revealed = false;
            *reviewed += usize::from(rated);
            if remaining.is_empty() {
                self.study = Study::Done(*reviewed);
            }
            tx.scroll_to_instant("study-body", 0.0, 0.0);
        }
    }

    pub(crate) fn resolve(&mut self, path: String, use_copy: bool, tx: &mut Tx) {
        if self.local_action.is_some() {
            return;
        }
        self.local_action = Some(Action::Resolve);
        self.dispatch(Command::Resolve { path, use_copy }, tx);
    }

    pub(crate) fn toggle_language(&mut self) {
        self.spanish = !self.spanish;
        #[cfg(target_arch = "wasm32")]
        {
            let lang = if self.spanish { "es" } else { "en" };
            core_web::save_ui_pref("margen-language", lang);
            rune::text::set_language(Some(lang));
        }
    }

    pub(crate) fn toggle_theme(&mut self) {
        self.light = !self.light;
        #[cfg(target_arch = "wasm32")]
        core_web::save_ui_pref("margen-theme", if self.light { "light" } else { "dark" });
    }
}

pub fn on_key(state: &mut WebAppState, event: KeyEvent, tx: &mut Tx) -> bool {
    if state.menu_open {
        if event.key == Key::Escape {
            state.menu_open = false;
            return true;
        }
        return false;
    }
    if !state.connected
        || state.pane != Pane::Study
        || state.conflicts_open
        || !matches!(state.study, Study::Session { .. })
        || event.mods.alt
        || event.mods.cmd
        || event.mods.ctrl
        || event.mods.logo
        || matches!(tx.focused(), Some("search"))
    {
        return false;
    }
    let Key::Text(key) = &event.key else {
        return false;
    };
    match key.as_str() {
        " " if !matches!(state.study, Study::Session { revealed: true, .. }) => state.reveal(),
        "s" => state.advance(false, tx),
        "1" | "2" | "3" | "4" => {
            if let Some(rating) = Rating::from_level(key.as_bytes()[0] - b'0') {
                state.rate(rating, tx);
            }
        }
        _ => return false,
    }
    true
}
