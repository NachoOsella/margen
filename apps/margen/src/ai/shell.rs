//! The window's side of the AI assistant: consent, dispatch, FIFO event delivery and editor
//! insertion.
//!
//! [`AiShell`] owns the reducer ([`AiUi`]) and a channel the worker threads post into. Each worker
//! event wakes the window, and [`State::poll_ai`] drains the queue in order on the UI thread, so no
//! network or disk work ever runs in a view or a handler. A headless run or test never reads or
//! writes the real credential file: effects are accepted by the reducer but not started, and tests
//! feed the worker's events through [`AiShell::inject`].

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use core_ai::{
    AiError, DEFAULT_CONTEXT_BUDGET, NoteContextInput, NoteContextSummary, QuickAction,
    build_note_context, chat_request, flashcards_request, quick_action_request,
};
use core_config::commands as ids;
use rune::{TextEdit, Tx};

use super::strings::Label;
use super::{AiEffect, AiEvent, AiUi, AuthPhase, RequestInput, RequestPhase, spawn_effect};
use crate::commands::Command;
use crate::editor_view::Mode;
use crate::i18n::{self, Lang};
use crate::rightpanel::View;
use crate::{State, pane_key};

pub const SIGN_IN: &str = "ai:sign-in";
pub const SIGN_OUT: &str = "ai:sign-out";

const ENABLED: [&str; 2] = ["ai", "enabled"];
const MODEL: [&str; 2] = ["ai", "model"];

/// A short-lived message under the panel header, such as a confirmation after an insert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Info(String),
    Error(String),
}

/// What the next request would send from the active note, for the context bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosure {
    pub path: String,
    pub selection: bool,
    pub chars: usize,
    pub truncated: bool,
}

pub struct AiShell {
    pub ui: AiUi,
    events_tx: mpsc::Sender<AiEvent>,
    events_rx: mpsc::Receiver<AiEvent>,
    waker: Arc<Mutex<Option<rune::Waker>>>,
    credential_path: Option<PathBuf>,
    /// The authorization URL of the browser flow in progress, for "Reopen browser".
    pub last_auth_url: Option<String>,
    pub prompt: TextEdit,
    pub include_note_context: bool,
    pub add_flashcards_tag: bool,
    pub notice: Option<Notice>,
    /// The note the shown flashcard proposals were generated from.
    pub proposals_note: Option<String>,
    /// False for headless runs and tests, which must never touch the real credential file.
    persist: bool,
    attached: bool,
    /// Effects the reducer accepted while no worker could run them, for tests to inspect.
    #[cfg(test)]
    pub dispatched: Vec<AiEffect>,
}

impl Default for AiShell {
    fn default() -> Self {
        Self::new()
    }
}

impl AiShell {
    pub fn new() -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        Self {
            ui: AiUi::default(),
            events_tx,
            events_rx,
            waker: Arc::default(),
            credential_path: None,
            last_auth_url: None,
            prompt: TextEdit::default(),
            include_note_context: true,
            add_flashcards_tag: true,
            notice: None,
            proposals_note: None,
            persist: false,
            attached: false,
            #[cfg(test)]
            dispatched: Vec::new(),
        }
    }

    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    /// Called once a vault is open. In persistent mode, finds the credential file and reads it
    /// in the background (no network), so a returning user is connected right away.
    pub(crate) fn attach(&mut self, persist: bool) -> Option<AiEffect> {
        if self.attached {
            return None;
        }
        self.attached = true;
        self.persist = persist && !rune::is_headless();
        if !self.persist {
            return None;
        }
        self.credential_path = super::storage::default_credential_path();
        self.credential_path.as_ref()?;
        Some(AiEffect::LoadCredential)
    }

    /// Queues an event as the worker would, for tests.
    #[cfg(test)]
    pub fn inject(&self, event: AiEvent) {
        let _ = self.events_tx.send(event);
    }

    /// Whether the account is connected, whatever AI's enabled setting says.
    pub fn signed_in(&self) -> bool {
        self.ui.account.is_some()
            && !matches!(
                self.ui.auth_phase,
                AuthPhase::SignedOut | AuthPhase::SigningOut
            )
    }

    pub fn auth_in_progress(&self) -> bool {
        matches!(
            self.ui.auth_phase,
            AuthPhase::Starting | AuthPhase::WaitingForBrowser
        ) || (self.ui.auth_phase == AuthPhase::Connecting && self.ui.account.is_none())
    }

    pub fn streaming(&self) -> bool {
        matches!(
            self.ui.request_phase,
            RequestPhase::Streaming | RequestPhase::Cancelling
        )
    }

    fn take_events(&self) -> Vec<AiEvent> {
        self.events_rx.try_iter().collect()
    }
}

/// The AI commands for the palette and hotkeys.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(ids::OPEN_AI, "AI: Open assistant", |state, tx| {
            state.open_ai_panel(tx);
        }),
        Command::new(
            ids::AI_SUGGEST_FLASHCARDS,
            "AI: Suggest flashcards from note",
            |state, tx| {
                state.open_ai_panel(tx);
                if state.ai_ready() {
                    state.ai_suggest_flashcards();
                }
            },
        ),
        Command::new(SIGN_IN, "AI: Sign in with ChatGPT", |state, tx| {
            state.show_right_view(View::Ai);
            state.ai_sign_in(tx);
        }),
        Command::new(SIGN_OUT, "AI: Sign out", |state, _| state.ai_sign_out())
            .when(|state| state.ai.signed_in()),
    ]
}

/// Whether `source` is tagged `#flashcards` or a nested tag, in the body or the frontmatter, the
/// same rule `core-study` uses to decide whether a note holds cards.
pub fn has_flashcards_tag(source: &str) -> bool {
    let document = core_markdown::parse(source);
    let card_tag = |tag: &str| {
        let name = tag.trim().trim_start_matches('#').to_ascii_lowercase();
        name == "flashcards" || name.starts_with("flashcards/")
    };
    if core_markdown::tags(&document).into_iter().any(card_tag) {
        return true;
    }
    document.properties.iter().any(|(key, value)| {
        if !key.eq_ignore_ascii_case("tags") && !key.eq_ignore_ascii_case("tag") {
            return false;
        }
        match value {
            core_markdown::PropertyValue::Text(text) => text.split(',').any(card_tag),
            core_markdown::PropertyValue::List(items) => items.iter().any(|tag| card_tag(tag)),
            _ => false,
        }
    })
}

/// The text to append to `body` so `block` starts after one blank line and ends with a newline.
pub fn appended_block(body: &str, block: &str) -> String {
    let mut out = String::new();
    if !body.is_empty() {
        if !body.ends_with('\n') {
            out.push('\n');
        }
        if !body.ends_with("\n\n") {
            out.push('\n');
        }
    }
    out.push_str(block.trim_end_matches('\n'));
    out.push('\n');
    out
}

impl State {
    /// Whether requests may be sent: signed in and AI enabled for this vault.
    pub fn ai_ready(&self) -> bool {
        self.settings.config.ai.enabled && self.ai.signed_in()
    }

    /// Accepts and starts one effect. Returns whether the reducer took it.
    pub(crate) fn ai_dispatch(&mut self, effect: AiEffect) -> bool {
        if !self.ai.attached && self.persist && !rune::is_headless() {
            let _ = self.ai.attach(true);
        }
        if !self.ai.ui.begin(&effect) {
            return false;
        }
        match self.ai.credential_path.clone() {
            Some(path) => {
                let sender = self.ai.events_tx.clone();
                let waker = Arc::clone(&self.ai.waker);
                let emit = move |event: AiEvent| {
                    let _ = sender.send(event);
                    let wake = waker.lock().unwrap().clone();
                    if let Some(wake) = wake {
                        wake();
                    }
                };
                match spawn_effect(path, effect, emit) {
                    Ok(handle) => self.ai.ui.attach(handle),
                    Err(error) => {
                        let _ = self.ai.ui.apply(AiEvent::Finished(Err(error)));
                    }
                }
            }
            None if self.ai.persist => {
                let error = AiError::InvalidState("no configuration folder".into());
                let _ = self.ai.ui.apply(AiEvent::Finished(Err(error)));
            }
            None => {
                #[cfg(test)]
                self.ai.dispatched.push(effect);
                #[cfg(not(test))]
                {
                    let error = AiError::InvalidState("AI sign-in is unavailable here".into());
                    let _ = self.ai.ui.apply(AiEvent::Finished(Err(error)));
                }
            }
        }
        true
    }

    /// Delivers queued worker events in order. Returns whether anything changed.
    pub(crate) fn poll_ai(&mut self, tx: &mut Tx) -> bool {
        let events = self.ai.take_events();
        if events.is_empty() {
            return false;
        }
        for event in events {
            let finished_auth = matches!(event, AiEvent::Finished(_));
            let models_arrived = matches!(event, AiEvent::ModelsReady(_));
            if let Some(url) = self.ai.ui.apply(event) {
                self.ai.last_auth_url = Some(url.clone());
                let _ = tx.open_url(&url);
            }
            if models_arrived {
                self.ai_pick_default_model();
            }
            if finished_auth && !self.ai.auth_in_progress() {
                self.ai.last_auth_url = None;
            }
        }
        true
    }

    /// Selects the first model when none is chosen yet, so chat works with no extra setup.
    fn ai_pick_default_model(&mut self) {
        let current = &self.settings.config.ai.model;
        if !current.trim().is_empty() {
            return;
        }
        if let Some(model) = self.ai.ui.models.first().map(|model| model.id.clone()) {
            self.ai_set_model(model);
        }
    }

    pub fn ai_set_model(&mut self, model: String) {
        self.set_setting(&MODEL, model.clone().into(), |config| {
            config.ai.model = model
        });
    }

    pub fn ai_set_enabled(&mut self, enabled: bool) {
        self.set_setting(&ENABLED, enabled.into(), |config| {
            config.ai.enabled = enabled
        });
    }

    /// The one-click sign-in: turns AI on if it is off and starts the browser flow.
    pub fn ai_sign_in(&mut self, _tx: &mut Tx) {
        if !self.settings.config.ai.enabled {
            self.ai_set_enabled(true);
        }
        self.ai.notice = None;
        if self.ai.ui.is_busy() {
            return;
        }
        let lang_es = i18n::active() == Lang::Es;
        self.ai_dispatch(AiEffect::StartOAuth { lang_es });
    }

    pub fn ai_sign_out(&mut self) {
        if self.ai.ui.is_busy() {
            self.ai_cancel();
        }
        self.ai.notice = None;
        self.ai.proposals_note = None;
        self.ai_dispatch(AiEffect::SignOut);
    }

    pub fn ai_refresh_models(&mut self) {
        self.ai_dispatch(AiEffect::RefreshAndFetchModels);
    }

    /// Stops the operation in flight. A headless run has no worker to answer, so the reducer
    /// is told directly.
    pub fn ai_cancel(&mut self) {
        if self.ai.ui.cancel() {
            return;
        }
        if self.ai.ui.is_busy() && self.ai.credential_path.is_none() {
            let _ = self.ai.ui.apply(AiEvent::Finished(Err(AiError::Cancelled)));
        }
    }

    pub fn ai_reopen_browser(&mut self, tx: &mut Tx) {
        if let Some(url) = self.ai.last_auth_url.clone() {
            let _ = tx.open_url(&url);
        }
    }

    /// Opens the right sidebar on the assistant and puts the keyboard where work starts.
    pub fn open_ai_panel(&mut self, tx: &mut Tx) {
        self.show_right_view(View::Ai);
        self.ai_on_shown();
        let target = if self.ai_ready() {
            "ai:prompt"
        } else if self.ai.auth_in_progress() {
            "ai:cancel"
        } else if self.ai.signed_in() {
            "ai:enable"
        } else {
            "ai:sign-in"
        };
        tx.focus_when_shown(target, tx.focus_visible());
    }

    /// Loads the model list the first time the assistant is shown after connecting.
    pub fn ai_on_shown(&mut self) {
        if self.ai_ready()
            && self.ai.ui.auth_phase == AuthPhase::Ready
            && self.ai.ui.models.is_empty()
            && !self.ai.ui.is_busy()
        {
            self.ai_refresh_models();
        }
    }

    /// What the next request would send, or `None` when no note is open or context is off.
    pub fn ai_disclosure(&self) -> Option<Disclosure> {
        if !self.ai.include_note_context {
            return None;
        }
        let path = self.active_path()?.to_owned();
        let (selection, chars) = match self.active_editor() {
            Some(editor) if !editor.text.selected().trim().is_empty() => {
                (true, editor.text.selected().chars().count())
            }
            Some(editor) => (false, editor.source().chars().count()),
            None => (false, self.active_note()?.source.chars().count()),
        };
        let header = path.chars().count() * 2 + 12;
        Some(Disclosure {
            path,
            selection,
            chars: chars.min(DEFAULT_CONTEXT_BUDGET),
            truncated: chars + header > DEFAULT_CONTEXT_BUDGET,
        })
    }

    /// The note context for a request, built from the live editor buffer when there is one.
    fn ai_context(&self) -> Option<(NoteContextSummary, String)> {
        if !self.ai.include_note_context {
            return None;
        }
        let path = self.active_path()?.to_owned();
        let (content, selection) = match self.active_editor() {
            Some(editor) => (
                editor.source(),
                Some(editor.text.selected().to_owned()).filter(|text| !text.trim().is_empty()),
            ),
            None => (self.active_note()?.source.clone(), None),
        };
        let title = crate::vault::display_name(&path, false);
        Some(build_note_context(
            NoteContextInput {
                path,
                title,
                content,
                selection,
                backlink_snippets: Vec::new(),
            },
            DEFAULT_CONTEXT_BUDGET,
        ))
    }

    fn ai_model(&mut self) -> Option<String> {
        let model = self.settings.config.ai.model.trim().to_owned();
        if model.is_empty() {
            self.ai.notice = Some(Notice::Error(Label::ChooseModel.text().to_owned()));
            return None;
        }
        Some(model)
    }

    fn ai_language(&self) -> core_config::Language {
        match i18n::active() {
            Lang::En => core_config::Language::En,
            Lang::Es => core_config::Language::Es,
        }
    }

    /// Sends the composer's prompt with the disclosed context and the chat so far.
    pub fn ai_send_prompt(&mut self, tx: &mut Tx) {
        let prompt = self.ai.prompt.text.trim().to_owned();
        if prompt.is_empty() || !self.ai_ready() || self.ai.ui.is_busy() {
            return;
        }
        let Some(model) = self.ai_model() else {
            return;
        };
        let context = self.ai_context();
        let history = self.ai.ui.chat_history();
        let text = context.as_ref().map_or("", |(_, text)| text.as_str());
        let request = chat_request(model, text, &history, &prompt, self.ai_language());
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: context.map(|(summary, _)| summary),
            request,
        };
        self.ai.notice = None;
        if self.ai_dispatch(AiEffect::SendChat(input)) {
            self.ai.prompt = TextEdit::default();
            tx.focus("ai:prompt", tx.focus_visible());
        }
    }

    pub fn ai_quick_action(&mut self, action: QuickAction) {
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return;
        }
        let Some((summary, text)) = self.ai_context() else {
            return;
        };
        let Some(model) = self.ai_model() else {
            return;
        };
        let request = quick_action_request(model, action, &text, self.ai_language());
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: Some(summary),
            request,
        };
        self.ai.notice = None;
        self.ai_dispatch(AiEffect::RunQuickAction { action, input });
    }

    pub fn ai_suggest_flashcards(&mut self) {
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return;
        }
        let Some((summary, text)) = self.ai_context() else {
            return;
        };
        let Some(model) = self.ai_model() else {
            return;
        };
        let path = summary.path.clone();
        let request = flashcards_request(model, &text, self.ai_language());
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: Some(summary),
            request,
        };
        self.ai.notice = None;
        if self.ai_dispatch(AiEffect::SuggestFlashcards(input)) {
            self.ai.proposals_note = Some(path);
            self.ai.add_flashcards_tag = true;
        }
    }

    pub fn ai_dismiss_proposals(&mut self) {
        self.ai.ui.proposals.clear();
        self.ai.proposals_note = None;
    }

    pub fn ai_clear_chat(&mut self) {
        if self.ai.ui.is_busy() {
            return;
        }
        self.ai.ui.turns.clear();
        self.ai.ui.request_phase = RequestPhase::Idle;
        self.ai.notice = None;
    }

    /// Whether the active note lacks the tag `core-study` needs before it extracts cards.
    pub fn ai_note_needs_tag(&self) -> bool {
        let source = match self.active_editor() {
            Some(editor) => editor.source(),
            None => match self.active_note() {
                Some(note) => note.source.clone(),
                None => return false,
            },
        };
        !has_flashcards_tag(&source)
    }

    /// Appends the selected proposals to the note they came from as one undoable edit.
    pub fn ai_insert_proposals(&mut self, tx: &mut Tx) {
        if self.ai.proposals_note.as_deref() != self.active_path() {
            self.ai.notice = Some(Notice::Error(Label::NoteChanged.text().to_owned()));
            return;
        }
        let cards: Vec<String> = self
            .ai
            .ui
            .proposals
            .iter()
            .filter(|proposal| proposal.selected)
            .filter_map(|proposal| proposal.card.to_study_markdown().ok())
            .collect();
        if cards.is_empty() {
            return;
        }
        let mut block = String::new();
        if self.ai.add_flashcards_tag && self.ai_note_needs_tag() {
            block.push_str("#flashcards\n\n");
        }
        block.push_str(&cards.join("\n\n"));
        if self.ai_append_to_note(&block, tx) {
            self.ai.notice = Some(Notice::Info(super::strings::inserted_cards(cards.len())));
            self.ai_dismiss_proposals();
        }
    }

    /// Appends an assistant answer to the active note as one undoable edit.
    pub fn ai_insert_turn(&mut self, index: usize, tx: &mut Tx) {
        let Some(response) = self
            .ai
            .ui
            .turns
            .get(index)
            .filter(|turn| turn.completed)
            .map(|turn| turn.response.clone())
        else {
            return;
        };
        if response.trim().is_empty() {
            return;
        }
        if self.ai_append_to_note(&response, tx) {
            self.ai.notice = Some(Notice::Info(Label::InsertedText.text().to_owned()));
        }
    }

    /// Appends `block` to the end of the active editor's body through its `TextEdit`, so undo,
    /// the dirty dot, the live index and atomic autosave treat it like typing.
    fn ai_append_to_note(&mut self, block: &str, tx: &mut Tx) -> bool {
        let Some(id) = self.active_editor_tab_id() else {
            self.ai.notice = Some(Notice::Error(Label::NoEditor.text().to_owned()));
            return false;
        };
        let pane = self.active_pane;
        if !self.active_mode().is_editable() {
            self.set_editor_mode(pane, Mode::Live);
        }
        let Some(tab) = self.tab_with_id_mut(id) else {
            return false;
        };
        let body = tab.editor.text.text.clone();
        let insert = appended_block(&body, block);
        tab.editor.text.undo_group(|text| {
            text.set_caret(body.len());
            text.insert(&insert);
        });
        self.editor_changed(id, tx);
        tx.focus_when_shown(pane_key(pane, "editor"), tx.focus_visible());
        true
    }
}

/// A connected assistant with one answer, or with flashcard proposals, for headless captures.
pub fn scene(state: &mut State, cards: bool) {
    use super::{AccountInfo, ChatTurn, FlashcardProposal};
    use core_ai::{ModelInfo, SuggestedCardKind, SuggestedFlashcard};
    if !state.sync {
        return;
    }
    let _ = state.open_sync(crate::PITCH_NOTE);
    state.settings.config.ai.enabled = true;
    state.settings.config.ai.model = "gpt-scene".to_owned();
    state.ai.ui.account = Some(AccountInfo {
        email: Some("reader@example.test".to_owned()),
        name: Some("Reader".to_owned()),
    });
    state.ai.ui.models = vec![ModelInfo {
        id: "gpt-scene".to_owned(),
        label: "GPT Scene".to_owned(),
        visibility: None,
    }];
    state.ai.ui.auth_phase = AuthPhase::Ready;
    if cards {
        let card = |kind, question: &str, answer: &str, markdown: &str| FlashcardProposal {
            card: SuggestedFlashcard {
                kind,
                question: question.to_owned(),
                answer: answer.to_owned(),
                markdown: markdown.to_owned(),
            },
            selected: true,
        };
        state.ai.ui.proposals = vec![
            card(
                SuggestedCardKind::SingleLine,
                "What problem does Margen solve?",
                "Plain Markdown notes that sync and study",
                "",
            ),
            card(
                SuggestedCardKind::Cloze,
                "Notes stay as [...] files",
                "Markdown",
                "Notes stay as ==Markdown== files",
            ),
        ];
        state.ai.ui.proposals[1].selected = false;
        state.ai.proposals_note = state.active_path().map(str::to_owned);
    } else {
        state.ai.ui.turns = vec![ChatTurn {
            prompt: "What is this pitch about?".to_owned(),
            response: "A Markdown notes app that keeps files as the source of truth, syncs through GitHub and turns notes into flashcards.".to_owned(),
            completed: true,
        }];
        state.ai.ui.request_phase = RequestPhase::Completed;
    }
    state.show_right_view(View::Ai);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flashcards_tag_is_found_in_the_body_and_frontmatter() {
        assert!(has_flashcards_tag("# Biology\n\n#flashcards\n"));
        assert!(has_flashcards_tag("Notes #flashcards/biology here\n"));
        assert!(has_flashcards_tag("---\ntags: [flashcards]\n---\nBody\n"));
        assert!(has_flashcards_tag(
            "---\ntags: notes, flashcards\n---\nBody\n"
        ));
        assert!(!has_flashcards_tag("# Biology\n\nNo cards #flash\n"));
        assert!(!has_flashcards_tag("`#flashcards` in code\n"));
    }

    #[test]
    fn appended_blocks_start_after_one_blank_line() {
        assert_eq!(appended_block("", "A :: B"), "A :: B\n");
        assert_eq!(appended_block("Text", "A :: B"), "\n\nA :: B\n");
        assert_eq!(appended_block("Text\n", "A :: B\n"), "\nA :: B\n");
        assert_eq!(appended_block("Text\n\n", "A :: B"), "A :: B\n");
    }
}
