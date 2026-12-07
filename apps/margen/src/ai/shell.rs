//! The window's side of the AI assistant: consent, dispatch, FIFO event delivery, sessions and
//! editor integration.
//!
//! [`AiShell`] owns the reducer ([`AiUi`]) and a channel the background threads post into: the
//! persistent [`AiWorker`] (one thread, one Tokio runtime, one pooled HTTP client, started on the
//! first request) and the session thread that reads and writes `.app/local/ai-sessions/`. Each
//! event wakes the window, and [`State::poll_ai`] drains the queue in order on the UI thread, so
//! no network or disk work ever runs in a view or a handler. A headless run or test never reads
//! or writes the real credential file or sessions: effects are accepted by the reducer but not
//! started (tests read them from `dispatched`), and tests feed events through
//! [`AiShell::inject`].
//!
//! Nothing the model proposes is written without the user: an approved edit goes through the
//! open editor's `TextEdit::undo_group` (one `Ctrl+Z`), or, for a closed note, through the notes
//! worker, which refuses to write when the file changed on disk.

#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the panel (Wave 2B) and the inline bar and study entry points (Wave 2C) call these"
    )
)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use core_ai::{
    AiError, DEFAULT_CONTEXT_BUDGET, NoteContextInput, NoteContextSummary, QuickAction,
    agent_chat_request, all_tool_definitions, build_note_context, flashcards_request,
    quick_action_request,
};
use core_config::{AiMode, AiPedagogy, FlashcardTarget, commands as ids};
use core_vault::VaultPath;
use rune::{TextEdit, Tx};

use super::cards::{self, CardSections};
use super::diff::{self, DiffError};
use super::folder::{FolderDraft, existing_cards, existing_cards_by_note};
use super::mentions::{self, ComposerPopup, ContextChip, SlashCommand};
use super::proposals::ProposalStatus;
use super::sessions::{self, SavedSession, SessionMeta};
use super::strings::{self, Label};
use super::tools::{StudyExamSnapshot, StudySnapshot, ToolProposal, VaultSnapshot, WeakNoteStat};
use super::worker::{AgentRequestInput, AiWorker, ProviderSettings, WorkerCommand, WorkerEvent};
use super::{
    AiEffect, AiEvent, AiUi, AuthPhase, ChatTurn, HISTORY_BUDGET_CHARS, InlineAiState,
    RequestInput, RequestPhase,
};
use crate::commands::Command;
use crate::editor_view::Mode;
use crate::i18n::{self, Lang, Msg};
use crate::rightpanel::View;
use crate::{State, pane_key};

pub const SIGN_IN: &str = "ai:sign-in";
pub const SIGN_OUT: &str = "ai:sign-out";
pub const WEAK_TOPICS: &str = "ai:weak-topics";

const ENABLED: [&str; 2] = ["ai", "enabled"];
const MODEL: [&str; 2] = ["ai", "model"];
const PROVIDER: [&str; 2] = ["ai", "provider"];

/// The most backlinks whose snippets join the note context.
const MAX_BACKLINK_SNIPPETS: usize = 3;
/// The least room `@` attachments get next to a long note.
const MIN_CHIPS_BUDGET: usize = 4_000;
const MAX_TITLE_CHARS: usize = 60;
/// Focus key of the inline bar's instruction field.
pub const INLINE_PROMPT_KEY: &str = "ai:inline:prompt";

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
    /// Characters of the note or selection that will be sent.
    pub chars: usize,
    pub truncated: bool,
    /// Exact characters of the whole note context: header, body and backlink snippets.
    pub total_chars: usize,
    /// Backlink snippets included.
    pub backlinks: usize,
}

/// What reaches the UI thread, in order.
enum ShellEvent {
    /// A worker event; `request_id` is `None` for events that belong to no request.
    Ai {
        request_id: Option<u64>,
        event: AiEvent,
    },
    SessionsListed(Result<Vec<SessionMeta>, String>),
    SessionLoaded(Result<Option<SavedSession>, String>),
}

enum SessionJob {
    Save(PathBuf, SavedSession),
    List(PathBuf),
    Load(PathBuf, String),
    Delete(PathBuf, String),
}

type SharedWaker = Arc<Mutex<Option<rune::Waker>>>;

fn wake(waker: &SharedWaker) {
    let wake = waker.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(wake) = wake {
        wake();
    }
}

pub struct AiShell {
    pub ui: AiUi,
    events_tx: mpsc::Sender<ShellEvent>,
    events_rx: mpsc::Receiver<ShellEvent>,
    waker: SharedWaker,
    credential_path: Option<PathBuf>,
    /// Started on the first request of a persistent run.
    worker: Option<AiWorker>,
    /// The worker request the reducer is following.
    active_request: Option<u64>,
    sessions: Option<mpsc::Sender<SessionJob>>,
    /// Existing cards of the note a flashcard request reads, handed to the worker with it.
    staged_existing_cards: Vec<String>,
    /// Flashcards waiting for `poll_ai` to insert them into their notes.
    pending_note_cards: Option<CardSections>,
    /// Card appends running on the notes worker.
    card_writes: usize,
    /// Notes that received cards in the current save.
    card_notes_written: usize,
    card_write_error: Option<String>,
    /// Whether the saved sessions were listed for this vault.
    sessions_listed: bool,
    /// The authorization URL of the browser flow in progress, for "Reopen browser".
    pub last_auth_url: Option<String>,
    pub prompt: TextEdit,
    pub include_note_context: bool,
    pub notice: Option<Notice>,
    pub(crate) folder_draft: Option<FolderDraft>,
    pub(crate) saving_cards: bool,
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
            worker: None,
            active_request: None,
            sessions: None,
            staged_existing_cards: Vec::new(),
            pending_note_cards: None,
            card_writes: 0,
            card_notes_written: 0,
            card_write_error: None,
            sessions_listed: false,
            last_auth_url: None,
            prompt: TextEdit::default(),
            include_note_context: true,
            notice: None,
            folder_draft: None,
            saving_cards: false,
            persist: false,
            attached: false,
            #[cfg(test)]
            dispatched: Vec::new(),
        }
    }

    pub fn set_waker(&self, waker: rune::Waker) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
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
        let _ = self.events_tx.send(ShellEvent::Ai {
            request_id: None,
            event,
        });
    }

    /// Whether the ChatGPT account is connected, whatever AI's enabled setting says.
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

    fn take_events(&self) -> Vec<ShellEvent> {
        self.events_rx.try_iter().collect()
    }

    fn ensure_worker(&mut self, credential_path: PathBuf) -> Result<&AiWorker, AiError> {
        if self.worker.is_none() {
            let sender = self.events_tx.clone();
            let waker = Arc::clone(&self.waker);
            let worker = AiWorker::spawn(credential_path, move |event| {
                let _ = sender.send(from_worker(event));
                wake(&waker);
            })?;
            self.worker = Some(worker);
        }
        Ok(self.worker.as_ref().expect("the worker was just started"))
    }

    /// Queues a session job on the session thread, starting it on first use. Never used by
    /// headless runs and tests.
    fn session_job(&mut self, job: SessionJob) {
        if !self.persist {
            return;
        }
        if self.sessions.is_none() {
            let (jobs, receiver) = mpsc::channel::<SessionJob>();
            let events = self.events_tx.clone();
            let waker = Arc::clone(&self.waker);
            let started = std::thread::Builder::new()
                .name("margen-ai-sessions".into())
                .spawn(move || {
                    for job in receiver {
                        let event = match job {
                            SessionJob::Save(root, session) => {
                                // A failed save keeps the chat in memory; the next turn retries.
                                let _ = sessions::save_session(&root, &session);
                                continue;
                            }
                            SessionJob::Delete(root, id) => {
                                let _ = sessions::delete_session(&root, &id);
                                continue;
                            }
                            SessionJob::List(root) => {
                                ShellEvent::SessionsListed(sessions::list_sessions(&root))
                            }
                            SessionJob::Load(root, id) => {
                                ShellEvent::SessionLoaded(sessions::load_session(&root, &id))
                            }
                        };
                        let _ = events.send(event);
                        wake(&waker);
                    }
                });
            if started.is_err() {
                return;
            }
            self.sessions = Some(jobs);
        }
        if let Some(jobs) = &self.sessions {
            let _ = jobs.send(job);
        }
    }
}

/// Turns a worker event into the reducer's, keeping the request it belongs to.
fn from_worker(event: WorkerEvent) -> ShellEvent {
    let (request_id, event) = match event {
        WorkerEvent::CredentialLoaded {
            account,
            has_api_key,
        } => (
            None,
            AiEvent::CredentialState {
                account,
                has_api_key,
            },
        ),
        WorkerEvent::ApiKeySaved { has_api_key } => (None, AiEvent::ApiKeySaved { has_api_key }),
        WorkerEvent::AuthUrlReady(url) => (None, AiEvent::AuthUrlReady(url)),
        WorkerEvent::ExchangingCode => (None, AiEvent::ExchangingCode),
        WorkerEvent::AccountConnected(account) => (None, AiEvent::AccountConnected(account)),
        WorkerEvent::ModelsReady(models) => (None, AiEvent::ModelsReady(models)),
        WorkerEvent::SignedOut => (None, AiEvent::SignedOut),
        WorkerEvent::StepStarted { request_id, step } => {
            (Some(request_id), AiEvent::StepStarted(step))
        }
        WorkerEvent::Delta { request_id, text } => (Some(request_id), AiEvent::Delta(text)),
        WorkerEvent::ReasoningDelta { request_id, text } => {
            (Some(request_id), AiEvent::ReasoningDelta(text))
        }
        WorkerEvent::ToolCallStarted {
            request_id,
            call_id,
            name,
        } => (Some(request_id), AiEvent::ToolCallStarted { call_id, name }),
        WorkerEvent::ToolCallFinished {
            request_id,
            call_id,
            name,
            summary,
            detail,
            is_error,
        } => (
            Some(request_id),
            AiEvent::ToolCallFinished {
                call_id,
                name,
                summary,
                detail,
                is_error,
            },
        ),
        WorkerEvent::Proposal {
            request_id,
            proposal,
        } => (Some(request_id), AiEvent::Proposal(proposal)),
        WorkerEvent::Usage { request_id, usage } => (Some(request_id), AiEvent::Usage(usage)),
        WorkerEvent::Completed {
            request_id,
            full_text,
        } => (Some(request_id), AiEvent::Completed { full_text }),
        WorkerEvent::FolderProgress {
            request_id,
            current,
            total,
            note_path,
        } => (
            Some(request_id),
            AiEvent::FolderProgress {
                current,
                total,
                note_path,
            },
        ),
        WorkerEvent::FlashcardsChunk {
            request_id,
            cards,
            skipped,
        } => (
            Some(request_id),
            AiEvent::FlashcardsChunk { cards, skipped },
        ),
        WorkerEvent::FolderPartialFailure {
            request_id,
            note_path,
            error,
        } => (
            Some(request_id),
            AiEvent::FolderPartialFailure { note_path, error },
        ),
        WorkerEvent::Finished { request_id, result } => {
            (Some(request_id), AiEvent::Finished(result))
        }
    };
    ShellEvent::Ai { request_id, event }
}

fn english(msg: Msg) -> &'static str {
    i18n::in_language(Lang::En, msg)
}

/// The AI commands for the palette and hotkeys. Names come from the i18n catalog.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(ids::OPEN_AI, english(Msg::AiOpenCommand), |state, tx| {
            state.open_ai_panel(tx);
        }),
        Command::new(
            ids::AI_SUGGEST_FLASHCARDS,
            english(Msg::AiSuggestCommand),
            |state, tx| {
                state.open_ai_panel(tx);
                if state.ai_ready() {
                    state.ai_suggest_flashcards();
                }
            },
        ),
        Command::new(
            ids::AI_FOLDER_FLASHCARDS,
            english(Msg::AiFolderCardsCommand),
            |state, tx| {
                let folder = state.explorer_folder(tx).unwrap_or_default();
                state.ai_open_folder_cards(&folder, tx);
            },
        ),
        Command::new(SIGN_IN, english(Msg::AiSignInCommand), |state, tx| {
            state.show_right_view(View::Ai);
            state.ai_sign_in(tx);
        }),
        Command::new(SIGN_OUT, english(Msg::AiSignOutCommand), |state, _| {
            state.ai_sign_out()
        })
        .when(|state| state.ai.signed_in()),
        Command::new(
            ids::AI_NEW_CHAT,
            english(Msg::CommandAiNewChat),
            |state, tx| {
                state.ai_new_chat(tx);
                state.open_ai_panel(tx);
            },
        ),
        Command::new(
            ids::AI_TOGGLE_MODE,
            english(Msg::CommandAiToggleMode),
            |state, _| state.ai_toggle_mode(),
        ),
        Command::new(
            ids::AI_INLINE,
            english(Msg::CommandAiInline),
            |state, tx| {
                state.ai_inline_open(tx);
            },
        ),
        Command::new(
            WEAK_TOPICS,
            english(Msg::CommandAiWeakTopics),
            |state, tx| {
                state.ai_practice_weak_topics(None, tx);
            },
        ),
    ]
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

fn es() -> bool {
    i18n::active() == Lang::Es
}

/// A localized message for an edit or new note that could not be applied.
pub fn diff_error_text(error: &DiffError) -> String {
    let es = es();
    match error {
        DiffError::NotFound | DiffError::EmptyOldText => if es {
            "El texto a reemplazar ya no está en la nota. Pedile a la IA que lo vuelva a proponer."
        } else {
            "The text to replace is no longer in the note. Ask the AI to propose it again."
        }
        .to_owned(),
        DiffError::Ambiguous { matches } => {
            if es {
                format!(
                    "El texto a reemplazar aparece {matches} veces; no se puede saber cuál cambiar."
                )
            } else {
                format!(
                    "The text to replace appears {matches} times, so it is unclear which to change."
                )
            }
        }
        DiffError::NoChange => if es {
            "La propuesta no cambia nada."
        } else {
            "The proposal changes nothing."
        }
        .to_owned(),
        DiffError::InvalidPath(reason) => {
            if es {
                format!("Ruta inválida: {reason}")
            } else {
                format!("Invalid path: {reason}")
            }
        }
        DiffError::AlreadyExists(path) => {
            if es {
                format!("{path} ya existe; no se sobrescribe.")
            } else {
                format!("{path} already exists and is not overwritten.")
            }
        }
    }
}

/// A localized message for a note that changed on disk while the AI edit was applied.
pub fn changed_on_disk_text() -> String {
    if es() {
        "La nota cambió en el disco; no se aplicó nada. Volvé a intentarlo.".to_owned()
    } else {
        "The note changed on disk, so nothing was applied. Try again.".to_owned()
    }
}

fn note_busy_text() -> String {
    if es() {
        "Guardá los cambios de la nota antes de aplicar esta propuesta.".to_owned()
    } else {
        "Save the note's changes before applying this proposal.".to_owned()
    }
}

fn inline_changed_text() -> String {
    if es() {
        "La selección cambió desde que se pidió el texto. Volvé a pedirlo.".to_owned()
    } else {
        "The selection changed since the text was requested. Ask again.".to_owned()
    }
}

fn no_source_text() -> String {
    if es() {
        "No se encontró una nota para estas tarjetas. Abrí la nota y volvé a intentarlo.".to_owned()
    } else {
        "No note was found for these cards. Open the note and try again.".to_owned()
    }
}

fn cards_saved_to_notes_text(notes: usize) -> String {
    match (es(), notes) {
        (false, 1) => "Flashcards added to the note.".to_owned(),
        (false, notes) => format!("Flashcards added to {notes} notes."),
        (true, 1) => "Tarjetas agregadas a la nota.".to_owned(),
        (true, notes) => format!("Tarjetas agregadas a {notes} notas."),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn truncate_chars(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let line = line.trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Removes one code fence the model wrapped its whole answer in.
fn strip_outer_fence(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```")
        && let Some(body) = rest.strip_suffix("```")
        && let Some((_, inner)) = body.split_once('\n')
    {
        return inner.trim_end_matches('\n').to_owned();
    }
    trimmed.to_owned()
}

/// One request the panel is about to send.
struct TurnPlan {
    /// The instruction sent to the model, without context.
    prompt: String,
    /// The text the user bubble shows.
    display: String,
    /// Attach the active note (and its backlinks) when the context toggle is on.
    include_note: bool,
    chips: Vec<ContextChip>,
    agent: bool,
    /// Audit label.
    action: String,
    quick: Option<QuickAction>,
}

impl State {
    // -- Readiness and settings ---------------------------------------------------------------

    /// Whether the configured provider can take requests: ChatGPT signed in, an API key stored,
    /// or an Ollama server (which needs no credential).
    pub fn ai_connected(&self) -> bool {
        match self.settings.config.ai.provider.trim() {
            "openai" => self.ai.ui.has_api_key || self.settings.ai_key_saved.get() == Some(true),
            "ollama" => true,
            _ => self.ai.signed_in(),
        }
    }

    /// Whether requests may be sent: connected and AI enabled for this vault.
    pub fn ai_ready(&self) -> bool {
        self.settings.config.ai.enabled && self.ai_connected()
    }

    /// The chat's mode: the session's choice, else the vault default.
    pub fn ai_mode(&self) -> AiMode {
        self.ai.ui.mode.unwrap_or(self.settings.config.ai.mode)
    }

    /// The chat's study style: the session's choice, else the vault default.
    pub fn ai_pedagogy(&self) -> AiPedagogy {
        self.ai
            .ui
            .pedagogy
            .unwrap_or(self.settings.config.ai.pedagogy)
    }

    pub fn ai_set_mode(&mut self, mode: AiMode) {
        self.ai.ui.mode = Some(mode);
    }

    pub fn ai_set_pedagogy(&mut self, pedagogy: AiPedagogy) {
        self.ai.ui.pedagogy = Some(pedagogy);
    }

    pub fn ai_toggle_mode(&mut self) {
        let next = match self.ai_mode() {
            AiMode::Ask => AiMode::Agent,
            AiMode::Agent => AiMode::Ask,
        };
        self.ai_set_mode(next);
    }

    /// Switches the provider (`chatgpt`, `openai` or `ollama`) and reloads its models.
    pub fn ai_set_provider(&mut self, provider: String) {
        let provider = provider.trim().to_owned();
        if provider == self.settings.config.ai.provider {
            return;
        }
        self.set_setting(&PROVIDER, provider.clone().into(), |config| {
            config.ai.provider = provider
        });
        self.ai.ui.models.clear();
        self.ai.ui.model_popover_open = false;
        if matches!(self.ai.ui.auth_phase, AuthPhase::Failed(_)) && !self.ai.ui.is_busy() {
            self.ai.ui.auth_phase = if self.ai.ui.account.is_some() {
                AuthPhase::Ready
            } else {
                AuthPhase::SignedOut
            };
        }
        self.ai_on_shown();
    }

    /// Stores an OpenAI API key in the device credential file (never in vault settings), or
    /// removes it with `None` or a blank key.
    pub fn ai_save_api_key(&mut self, key: Option<String>) {
        let key = key
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
        let saved = key.is_some();
        if self.ai_dispatch(AiEffect::SaveApiKey { api_key: key }) {
            self.settings.ai_key_saved.set(Some(saved));
        }
    }

    pub fn ai_set_model(&mut self, model: String) {
        self.ai.ui.model_popover_open = false;
        self.set_setting(&MODEL, model.clone().into(), |config| {
            config.ai.model = model
        });
    }

    pub fn ai_set_enabled(&mut self, enabled: bool) {
        self.set_setting(&ENABLED, enabled.into(), |config| {
            config.ai.enabled = enabled
        });
    }

    // -- Dispatch -----------------------------------------------------------------------------

    /// Accepts and starts one effect. Returns whether the reducer took it.
    pub(crate) fn ai_dispatch(&mut self, effect: AiEffect) -> bool {
        if !self.ai.attached && self.persist && !rune::is_headless() {
            let _ = self.ai.attach(true);
        }
        if !self.ai.ui.begin(&effect) {
            self.ai.staged_existing_cards.clear();
            return false;
        }
        match self.ai.credential_path.clone() {
            Some(path) => {
                let inline = matches!(effect, AiEffect::InlineEdit(_));
                let command = self.ai_command(effect);
                let sent = self
                    .ai
                    .ensure_worker(path)
                    .and_then(|worker| worker.send(command));
                match sent {
                    Ok(request_id) => {
                        self.ai.active_request = Some(request_id);
                        if inline {
                            self.ai.ui.inline.request_id = Some(request_id);
                        }
                    }
                    Err(error) => self.ai_finish_now(Err(error)),
                }
            }
            None if self.ai.persist => {
                self.ai.staged_existing_cards.clear();
                let error = AiError::InvalidState("no configuration folder".into());
                self.ai_finish_now(Err(error));
            }
            None => {
                self.ai.staged_existing_cards.clear();
                #[cfg(test)]
                self.ai.dispatched.push(effect);
                #[cfg(not(test))]
                {
                    drop(effect);
                    let error = AiError::InvalidState("AI is unavailable here".into());
                    self.ai_finish_now(Err(error));
                }
            }
        }
        true
    }

    /// Ends the running operation without a worker answer, as `Finished` would.
    fn ai_finish_now(&mut self, result: Result<(), AiError>) {
        self.ai.active_request = None;
        let _ = self.ai.ui.apply(AiEvent::Finished(result));
        self.ai_after_finish();
    }

    fn ai_provider(&self) -> ProviderSettings {
        ProviderSettings {
            provider: self.settings.config.ai.provider.clone(),
            base_url: self.settings.config.ai.base_url.clone(),
        }
    }

    /// The worker command for an accepted effect.
    fn ai_command(&mut self, effect: AiEffect) -> WorkerCommand {
        let provider = self.ai_provider();
        let agent_input =
            |input: RequestInput, action: &str, max_steps: u8, snapshot: Option<VaultSnapshot>| {
                AgentRequestInput {
                    vault_root: input.vault_root,
                    context: input.context,
                    request: input.request,
                    max_steps,
                    snapshot,
                    action: action.to_owned(),
                }
            };
        match effect {
            AiEffect::LoadCredential => WorkerCommand::LoadCredential,
            AiEffect::StartOAuth { lang_es } => WorkerCommand::StartOAuth { lang_es },
            AiEffect::RefreshAndFetchModels | AiEffect::TestConnection => {
                WorkerCommand::RefreshAndFetchModels { provider }
            }
            AiEffect::SignOut => WorkerCommand::SignOut {
                clear_api_key: false,
            },
            AiEffect::SaveApiKey { api_key } => WorkerCommand::SaveApiKey { api_key },
            AiEffect::SendChat(input) => WorkerCommand::RunChat {
                provider,
                input: agent_input(input, "chat", 1, None),
            },
            AiEffect::RunQuickAction { action, input } => {
                let label = match action {
                    QuickAction::Summarize => "summarize",
                    QuickAction::Explain => "explain",
                    QuickAction::ImproveWriting => "improve-writing",
                };
                WorkerCommand::RunChat {
                    provider,
                    input: agent_input(input, label, 1, None),
                }
            }
            AiEffect::InlineEdit(input) => WorkerCommand::RunChat {
                provider,
                input: agent_input(input, "inline-edit", 1, None),
            },
            AiEffect::AgentTurn {
                input,
                max_steps,
                snapshot,
                action,
            } => WorkerCommand::RunAgentTurn {
                provider,
                input: agent_input(input, &action, max_steps, snapshot),
            },
            AiEffect::SuggestFlashcards(input) => WorkerCommand::SuggestFlashcards {
                provider,
                input: agent_input(input, "suggest-flashcards", 1, None),
                existing_cards: std::mem::take(&mut self.ai.staged_existing_cards),
            },
            AiEffect::SuggestFolderFlashcards(request) => {
                let existing_by_note = existing_cards_by_note(&request.notes());
                WorkerCommand::SuggestFolderFlashcards {
                    provider,
                    request,
                    existing_by_note,
                }
            }
        }
    }

    /// Delivers queued worker and session events in order, and inserts flashcards waiting for
    /// an editor. Returns whether anything changed.
    pub(crate) fn poll_ai(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(sections) = self.ai.pending_note_cards.take() {
            self.ai_write_note_cards(sections, tx);
            changed = true;
        }
        let events = self.ai.take_events();
        if events.is_empty() {
            return changed;
        }
        for event in events {
            match event {
                ShellEvent::Ai { request_id, event } => self.ai_deliver(request_id, event, tx),
                ShellEvent::SessionsListed(result) => {
                    if let Ok(list) = result {
                        self.ai.ui.saved_sessions = list;
                    }
                }
                ShellEvent::SessionLoaded(result) => match result {
                    Ok(Some(session)) if !self.ai.ui.is_busy() => {
                        self.ai.ui.load_saved_session(session);
                        self.ai.ui.sessions_popover_open = false;
                        self.ai.notice = None;
                    }
                    Ok(_) => {}
                    Err(message) => self.ai.notice = Some(Notice::Error(message)),
                },
            }
        }
        true
    }

    fn ai_deliver(&mut self, request_id: Option<u64>, event: AiEvent, tx: &mut Tx) {
        // Drop events of a request the reducer no longer follows.
        if let Some(id) = request_id
            && self.ai.active_request != Some(id)
        {
            return;
        }
        let finished = matches!(event, AiEvent::Finished(_));
        let finished_folder =
            finished && self.ai.folder_draft.is_some() && self.ai.ui.flashcards_busy();
        let finished_chat = finished && self.ai.ui.chat_busy();
        let finished_inline = finished && self.ai.ui.inline_busy();
        let models_arrived = matches!(event, AiEvent::ModelsReady(_));
        let signed_out = matches!(event, AiEvent::SignedOut);
        if let Some(url) = self.ai.ui.apply(event) {
            self.ai.last_auth_url = Some(url.clone());
            let _ = tx.open_url(&url);
        }
        if models_arrived {
            self.ai_pick_default_model();
        }
        if signed_out {
            self.ai.ui.reset_session();
            self.ai.prompt = TextEdit::default();
        }
        if !finished {
            return;
        }
        self.ai.active_request = None;
        if !self.ai.auth_in_progress() {
            self.ai.last_auth_url = None;
        }
        if finished_folder && self.ai.ui.request_phase == RequestPhase::Completed {
            if self.ai.ui.proposals.is_empty() {
                self.ai.notice = Some(Notice::Info(Label::FolderNoCards.text().to_owned()));
            } else {
                self.ai.folder_draft = None;
                if self.right.open && self.right.view == View::Ai {
                    tx.focus_when_shown("ai:proposals:card:0:toggle", tx.focus_visible());
                }
            }
        }
        if finished_chat {
            self.ai_persist_session();
        }
        if finished_inline {
            self.ai_inline_finished();
        }
        self.ai_after_finish();
    }

    /// Runs what waited for the operation to end: a sign-out asked for while it ran.
    fn ai_after_finish(&mut self) {
        if self.ai.ui.pending_sign_out && !self.ai.ui.is_busy() {
            self.ai.ui.pending_sign_out = false;
            self.ai_dispatch(AiEffect::SignOut);
        }
    }

    /// Selects the first model (providers list their best first) when none is chosen yet.
    fn ai_pick_default_model(&mut self) {
        let current = &self.settings.config.ai.model;
        if !current.trim().is_empty() {
            return;
        }
        if let Some(model) = self.ai.ui.models.first().map(|model| model.id.clone()) {
            self.ai_set_model(model);
        }
    }

    // -- Account ------------------------------------------------------------------------------

    /// The one-click sign-in: turns AI on if it is off and starts the browser flow.
    pub fn ai_sign_in(&mut self, _tx: &mut Tx) {
        if !self.settings.config.ai.enabled {
            self.ai_set_enabled(true);
        }
        self.ai.notice = None;
        if self.ai.ui.is_busy() {
            return;
        }
        let lang_es = es();
        self.ai_dispatch(AiEffect::StartOAuth { lang_es });
    }

    /// Signs out of ChatGPT. While another operation runs, it is cancelled and the sign-out
    /// starts as soon as it ends; it is never dropped.
    pub fn ai_sign_out(&mut self) {
        self.ai.notice = None;
        self.ai.folder_draft = None;
        if self.ai.ui.is_busy() {
            self.ai.ui.pending_sign_out = true;
            self.ai_cancel();
            return;
        }
        self.ai_dispatch(AiEffect::SignOut);
    }

    pub fn ai_refresh_models(&mut self) {
        self.ai_dispatch(AiEffect::RefreshAndFetchModels);
    }

    /// Stops the operation in flight. A headless run has no worker to answer, so the reducer
    /// is told directly.
    pub fn ai_cancel(&mut self) {
        if let (Some(worker), Some(request_id)) = (&self.ai.worker, self.ai.active_request) {
            worker.cancel(request_id);
            self.ai.ui.mark_cancelling();
            return;
        }
        if self.ai.ui.cancel() {
            return;
        }
        if self.ai.ui.is_busy() {
            self.ai.ui.mark_cancelling();
            self.ai_finish_now(Err(AiError::Cancelled));
        }
    }

    pub fn ai_reopen_browser(&mut self, tx: &mut Tx) {
        if let Some(url) = self.ai.last_auth_url.clone() {
            let _ = tx.open_url(&url);
        }
    }

    // -- Panel --------------------------------------------------------------------------------

    /// Opens the right sidebar on the assistant and puts the keyboard where work starts.
    pub fn open_ai_panel(&mut self, tx: &mut Tx) {
        self.show_right_view(View::Ai);
        self.ai_on_shown();
        let target = if self.ai_ready() {
            self.ai
                .folder_draft
                .as_ref()
                .map_or("ai:prompt", FolderDraft::focus_key)
        } else if self.ai.auth_in_progress() {
            "ai:cancel"
        } else if self.ai_connected() {
            "ai:enable"
        } else {
            "ai:sign-in"
        };
        tx.focus_when_shown(target, tx.focus_visible());
    }

    /// Loads the model list the first time the assistant is shown after connecting, and the
    /// saved sessions once per vault.
    pub fn ai_on_shown(&mut self) {
        if self.ai.persist && !self.ai.sessions_listed {
            self.ai.sessions_listed = true;
            self.ai_refresh_sessions();
        }
        let phase_ok = match self.settings.config.ai.provider.trim() {
            "openai" | "ollama" => !matches!(
                self.ai.ui.auth_phase,
                AuthPhase::Failed(_) | AuthPhase::Loading
            ),
            _ => self.ai.ui.auth_phase == AuthPhase::Ready,
        };
        if self.ai_ready() && phase_ok && self.ai.ui.models.is_empty() && !self.ai.ui.is_busy() {
            self.ai_refresh_models();
        }
    }

    // -- Context ------------------------------------------------------------------------------

    /// Up to three backlinks of `path` with the line that links, one per source note.
    pub fn ai_backlink_snippets(&self, path: &str) -> Vec<(String, String)> {
        let Ok(target) = VaultPath::new(path) else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut snippets = Vec::new();
        for backlink in self.index.backlinks(&target) {
            if backlink.source == target || !seen.insert(backlink.source.as_str().to_owned()) {
                continue;
            }
            let snippet = backlink.context.trim();
            if snippet.is_empty() {
                continue;
            }
            snippets.push((backlink.source.as_str().to_owned(), snippet.to_owned()));
            if snippets.len() == MAX_BACKLINK_SNIPPETS {
                break;
            }
        }
        snippets
    }

    /// The note context input for the active note, built from the live editor buffer.
    fn ai_note_input(&self) -> Option<NoteContextInput> {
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
        let backlink_snippets = if self.ai.ui.include_backlinks {
            self.ai_backlink_snippets(&path)
        } else {
            Vec::new()
        };
        Some(NoteContextInput {
            path,
            title,
            content,
            selection,
            backlink_snippets,
        })
    }

    /// What the next request would send, or `None` when no note is open or context is off.
    /// Counts are exact: they come from the same builder the request uses.
    pub fn ai_disclosure(&self) -> Option<Disclosure> {
        let input = self.ai_note_input()?;
        let header = core_ai::note_context_header(&input.title, &input.path)
            .chars()
            .count();
        let body_chars = input
            .selection
            .as_deref()
            .unwrap_or(&input.content)
            .chars()
            .count();
        let path = input.path.clone();
        let (summary, _) = build_note_context(input, DEFAULT_CONTEXT_BUDGET);
        Some(Disclosure {
            path,
            selection: summary.used_selection,
            chars: body_chars.min(summary.char_count.saturating_sub(header)),
            truncated: summary.truncated,
            total_chars: summary.char_count,
            backlinks: summary.extra_notes,
        })
    }

    /// The note context for a request.
    fn ai_context(&self) -> Option<(NoteContextSummary, String)> {
        self.ai_note_input()
            .map(|input| build_note_context(input, DEFAULT_CONTEXT_BUDGET))
    }

    pub(super) fn ai_model(&mut self) -> Option<String> {
        let model = self.settings.config.ai.model.trim().to_owned();
        if model.is_empty() {
            self.ai.notice = Some(Notice::Error(Label::ChooseModel.text().to_owned()));
            return None;
        }
        Some(model)
    }

    pub(super) fn ai_language(&self) -> core_config::Language {
        match i18n::active() {
            Lang::En => core_config::Language::En,
            Lang::Es => core_config::Language::Es,
        }
    }

    /// A read-only snapshot of the vault for agent tools and `@` attachments: the shared index,
    /// every unsaved editor buffer (the active one wins), the vault root, and the study summary.
    pub fn build_vault_snapshot(&self) -> VaultSnapshot {
        let mut snapshot = VaultSnapshot::new(Arc::clone(&self.index));
        for editor in self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .map(|tab| &tab.editor)
            .chain(self.active_editor())
            .filter(|editor| editor.dirty && !editor.path.is_empty())
        {
            snapshot
                .dirty_notes
                .insert(editor.path.clone(), editor.source());
        }
        snapshot.vault_root = Some(self.vault_root().to_path_buf());
        snapshot.allow_vault_reads = self.settings.config.ai.allow_vault_reads;
        snapshot.study = self.ai_study_snapshot();
        snapshot
    }

    /// The study summary from the planner's last overview, plus notes that are not decks.
    fn ai_study_snapshot(&self) -> StudySnapshot {
        let mut study = StudySnapshot::default();
        if let Some(Ok(overview)) = &self.study.planner.overview {
            study.new_cards = overview.progress.new;
            study.mature_cards = overview.progress.mature;
            study.total_cards = overview.cards;
            study.due_cards = overview
                .forecast
                .first()
                .map_or(0, |day| day.due + day.overdue);
            study.retention_pct = overview
                .progress
                .retention
                .map(|retention| (retention * 100.0).round().clamp(0.0, 100.0) as u8);
            study.exams = overview
                .exams
                .iter()
                .map(|row| StudyExamSnapshot {
                    id: row.exam.id.clone(),
                    title: row.exam.name.clone(),
                    date: row.exam.date.to_string(),
                    days_left: row.plan.days_left(),
                    due_cards: row.due_today,
                    new_cards: row.plan.new_cards,
                    total_cards: row.plan.scope,
                    behind_pace: row.plan.warning().is_some(),
                    scope_paths: row
                        .exam
                        .subject
                        .folders
                        .iter()
                        .map(|folder| format!("{folder}/"))
                        .chain(row.exam.subject.tags.iter().map(|tag| format!("#{tag}")))
                        .chain(row.exam.subject.notes.iter().cloned())
                        .chain(row.exam.priority_notes.iter().cloned())
                        .collect(),
                })
                .collect();
            let mut weak: Vec<WeakNoteStat> = overview
                .retention
                .iter()
                .filter(|subject| subject.reviews > 0 && subject.again > 0)
                .map(|subject| WeakNoteStat {
                    path: subject.subject.clone(),
                    again_count: subject.again,
                    total_reviews: subject.reviews,
                    lapse_rate_pct: (subject.again * 100 / subject.reviews).min(100) as u8,
                    due_cards: 0,
                })
                .collect();
            weak.sort_by(|a, b| {
                b.lapse_rate_pct
                    .cmp(&a.lapse_rate_pct)
                    .then(b.again_count.cmp(&a.again_count))
            });
            weak.truncate(10);
            study.weak_notes = weak;
        }
        study.notes_without_cards = self
            .index
            .notes()
            .filter(|note| {
                note.path.as_str() != cards::PATH
                    && !note.tags.iter().any(|tag| {
                        let tag = core_index::canonical_tag(tag.trim_start_matches('#'));
                        tag == "flashcards" || tag.starts_with("flashcards/")
                    })
            })
            .map(|note| note.path.as_str().to_owned())
            .take(50)
            .collect();
        study
    }

    fn ai_context_label(
        &self,
        note: Option<&NoteContextSummary>,
        chips: &[ContextChip],
    ) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(summary) = note {
            parts.push(format!(
                "{} · {}",
                file_name(&summary.path),
                strings::context_size(summary.used_selection, summary.char_count)
            ));
        }
        parts.extend(chips.iter().map(ContextChip::label));
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    // -- Sending ------------------------------------------------------------------------------

    /// Builds and dispatches one chat or agent turn. Context (the note, its backlinks and `@`
    /// attachments) travels with this turn only, so the history prefix never changes.
    fn ai_start_turn(&mut self, plan: TurnPlan) -> bool {
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return false;
        }
        let Some(model) = self.ai_model() else {
            return false;
        };
        let note = if plan.include_note {
            self.ai_context()
        } else {
            None
        };
        let snapshot = (plan.agent || !plan.chips.is_empty()).then(|| self.build_vault_snapshot());
        let used = note.as_ref().map_or(0, |(summary, _)| summary.char_count);
        let (chips_text, chip_notes) = match &snapshot {
            Some(snapshot) if !plan.chips.is_empty() => mentions::build_chips_context(
                &plan.chips,
                snapshot,
                DEFAULT_CONTEXT_BUDGET
                    .saturating_sub(used)
                    .max(MIN_CHIPS_BUDGET),
            ),
            _ => (String::new(), 0),
        };
        let mut context = note
            .as_ref()
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        if !chips_text.is_empty() {
            if !context.is_empty() {
                context.push_str("\n\n");
            }
            context.push_str(&chips_text);
        }
        let chip_chars = chips_text.chars().count();
        let summary = match note.as_ref().map(|(summary, _)| summary.clone()) {
            Some(mut summary) => {
                summary.char_count += chip_chars;
                summary.source_chars += chip_chars;
                summary.extra_notes += chip_notes;
                Some(summary)
            }
            None if !plan.chips.is_empty() => Some(NoteContextSummary {
                path: plan
                    .chips
                    .iter()
                    .map(ContextChip::label)
                    .collect::<Vec<_>>()
                    .join(" "),
                used_selection: false,
                char_count: chip_chars,
                truncated: false,
                extra_notes: chip_notes,
                source_chars: chip_chars,
            }),
            None => None,
        };
        let label = self.ai_context_label(note.as_ref().map(|(summary, _)| summary), &plan.chips);
        let history = self.ai.ui.chat_history_windowed(HISTORY_BUDGET_CHARS);
        let mut request = agent_chat_request(
            model,
            &context,
            &history,
            &plan.prompt,
            self.ai_language(),
            self.ai_pedagogy().into(),
            plan.agent,
        );
        if plan.agent {
            request = request.with_tools(all_tool_definitions(
                self.settings.config.ai.allow_vault_reads,
            ));
        }
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: summary,
            request,
        };
        let effect = match plan.quick {
            Some(action) => AiEffect::RunQuickAction { action, input },
            None if plan.agent => AiEffect::AgentTurn {
                input,
                max_steps: self.settings.config.ai.max_agent_steps,
                snapshot: Some(snapshot.unwrap_or_else(|| self.build_vault_snapshot())),
                action: plan.action,
            },
            None => AiEffect::SendChat(input),
        };
        self.ai.notice = None;
        if !self.ai_dispatch(effect) {
            return false;
        }
        self.ai.ui.last_prompt = plan.display.clone();
        self.ai.ui.label_last_turn(plan.display, label);
        true
    }

    /// Sends the composer: a leading `/command` runs that command, `@` attachments and the
    /// active note go along as context, and the mode decides between a plain answer and an
    /// agent turn with tools.
    pub fn ai_send_prompt(&mut self, tx: &mut Tx) {
        let raw = self.ai.prompt.text.trim().to_owned();
        if raw.is_empty() {
            return;
        }
        if let Some((command, rest)) = mentions::parse_leading_slash(&raw) {
            if command.is_local() {
                self.ai.prompt = TextEdit::default();
                self.ai.ui.composer_popup = ComposerPopup::None;
                match command {
                    SlashCommand::NewChat => self.ai_new_chat(tx),
                    _ => self.ai_clear_chat(),
                }
                tx.focus("ai:prompt", tx.focus_visible());
                return;
            }
            let rest = rest.to_owned();
            let chips = self.ai.ui.context_chips.clone();
            if self.ai_run_slash(command, &rest, chips, true, raw) {
                self.ai_composer_sent(tx);
            }
            return;
        }
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return;
        }
        let plan = TurnPlan {
            prompt: raw.clone(),
            display: raw,
            include_note: true,
            chips: self.ai.ui.context_chips.clone(),
            agent: self.ai_mode() == AiMode::Agent,
            action: "chat".to_owned(),
            quick: None,
        };
        if self.ai_start_turn(plan) {
            self.ai_composer_sent(tx);
        }
    }

    fn ai_composer_sent(&mut self, tx: &mut Tx) {
        self.ai.prompt = TextEdit::default();
        self.ai.ui.context_chips.clear();
        self.ai.ui.composer_popup = ComposerPopup::None;
        tx.focus("ai:prompt", tx.focus_visible());
    }

    /// Runs a slash command with the user's extra text. Study commands switch the chat's style
    /// first; commands that read or propose force an agent turn.
    fn ai_run_slash(
        &mut self,
        command: SlashCommand,
        rest: &str,
        chips: Vec<ContextChip>,
        include_note: bool,
        display: String,
    ) -> bool {
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return false;
        }
        if let Some(pedagogy) = command.pedagogy() {
            self.ai_set_pedagogy(pedagogy);
        }
        let prompt = if rest.trim().is_empty() {
            command.prompt().to_owned()
        } else {
            format!("{}\n\n{}", command.prompt(), rest.trim())
        };
        let english_trigger = command.trigger(false).trim_start_matches('/');
        let plan = TurnPlan {
            prompt,
            display,
            include_note,
            chips,
            agent: command.needs_agent() || self.ai_mode() == AiMode::Agent,
            action: format!("slash-{english_trigger}"),
            quick: None,
        };
        self.ai_start_turn(plan)
    }

    pub fn ai_quick_action(&mut self, action: QuickAction) {
        if !self.ai_ready() || self.ai.ui.is_busy() || self.ai_context().is_none() {
            return;
        }
        // The core keeps the instruction text; take it from its request so it is not repeated.
        let prompt = quick_action_request(String::new(), action, "", self.ai_language())
            .messages
            .last()
            .map(|message| message.content.clone())
            .unwrap_or_default();
        let display = match action {
            QuickAction::Summarize => Label::Summarize,
            QuickAction::Explain => Label::Explain,
            QuickAction::ImproveWriting => Label::Improve,
        }
        .text()
        .to_owned();
        self.ai_start_turn(TurnPlan {
            prompt,
            display,
            include_note: true,
            chips: Vec::new(),
            agent: false,
            action: String::new(),
            quick: Some(action),
        });
    }

    pub fn ai_suggest_flashcards(&mut self) {
        if !self.ai_ready()
            || self.ai.ui.is_busy()
            || self.loading
            || self.ai.saving_cards
            || self.ai.folder_draft.is_some()
            || self.active_path() == Some(cards::PATH)
        {
            return;
        }
        let Some((summary, text)) = self.ai_context() else {
            return;
        };
        let Some(model) = self.ai_model() else {
            return;
        };
        let request = flashcards_request(model, &text, self.ai_language());
        self.ai.staged_existing_cards = VaultPath::new(&summary.path)
            .ok()
            .zip(self.active_editor().map(|editor| editor.source()))
            .map(|(path, source)| existing_cards(&path, &source))
            .unwrap_or_default();
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: Some(summary),
            request,
        };
        self.ai.notice = None;
        self.ai_dispatch(AiEffect::SuggestFlashcards(input));
    }

    /// Sends the last turn's prompt again, replacing its answer.
    pub fn ai_regenerate_turn(&mut self, turn_idx: usize, tx: &mut Tx) {
        if !self.ai_ready() || self.ai.ui.is_busy() || turn_idx >= self.ai.ui.turns.len() {
            return;
        }
        let Some(model) = self.ai_model() else {
            return;
        };
        let turn = self.ai.ui.turns[turn_idx].clone();
        // Later turns built on this answer, so they go too.
        self.ai.ui.turns.truncate(turn_idx);
        let agent = self.ai_mode() == AiMode::Agent || !turn.tool_steps.is_empty();
        let history = self.ai.ui.chat_history_windowed(HISTORY_BUDGET_CHARS);
        // The stored prompt already holds that turn's context.
        let mut request = agent_chat_request(
            model,
            "",
            &history,
            &turn.prompt,
            self.ai_language(),
            self.ai_pedagogy().into(),
            agent,
        );
        if agent {
            request = request.with_tools(all_tool_definitions(
                self.settings.config.ai.allow_vault_reads,
            ));
        }
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: None,
            request,
        };
        let effect = if agent {
            AiEffect::AgentTurn {
                input,
                max_steps: self.settings.config.ai.max_agent_steps,
                snapshot: Some(self.build_vault_snapshot()),
                action: "regenerate".to_owned(),
            }
        } else {
            AiEffect::SendChat(input)
        };
        self.ai.notice = None;
        if self.ai_dispatch(effect) {
            self.ai
                .ui
                .label_last_turn(turn.display_prompt, turn.context_label);
            tx.focus("ai:prompt", tx.focus_visible());
        } else {
            // Nothing was sent: keep the conversation as it was.
            self.ai.ui.turns.push(turn);
        }
    }

    /// Retries the last turn when it failed or stopped before finishing.
    pub fn ai_retry_last(&mut self, tx: &mut Tx) {
        let Some(last) = self.ai.ui.turns.len().checked_sub(1) else {
            return;
        };
        let turn = &self.ai.ui.turns[last];
        if turn.failed.is_some() || !turn.completed {
            self.ai_regenerate_turn(last, tx);
        }
    }

    // -- Sessions -----------------------------------------------------------------------------

    /// Saves the chat after a turn; headless runs and tests only name it.
    fn ai_persist_session(&mut self) {
        if !self.ai.ui.take_session_dirty() || self.ai.ui.turns.is_empty() {
            return;
        }
        let now = unix_now();
        if self.ai.ui.session_id.is_empty() {
            self.ai.ui.session_id = sessions::generate_session_id(now);
            self.ai.ui.session_created_at = now;
        }
        if self.ai.ui.session_title.is_empty() {
            let first = self.ai.ui.turns[0].shown_prompt();
            self.ai.ui.session_title = truncate_chars(first, MAX_TITLE_CHARS);
        }
        if !self.ai.persist {
            return;
        }
        let session = self.ai.ui.to_saved_session(
            now,
            self.ai_mode(),
            self.ai_pedagogy(),
            &self.settings.config.ai.model,
        );
        let meta = session.meta();
        self.ai
            .ui
            .saved_sessions
            .retain(|saved| saved.id != meta.id);
        self.ai.ui.saved_sessions.insert(0, meta);
        let root = self.vault_root().to_path_buf();
        self.ai.session_job(SessionJob::Save(root, session));
    }

    /// Starts an empty chat. A running answer is stopped first.
    pub fn ai_new_chat(&mut self, tx: &mut Tx) {
        if self.ai.ui.chat_busy() {
            self.ai_cancel();
        }
        if self.ai.ui.is_busy() && !self.ai.ui.is_cancelling() {
            return;
        }
        self.ai_persist_session();
        self.ai.ui.reset_session();
        self.ai.ui.sessions_popover_open = false;
        self.ai.prompt = TextEdit::default();
        self.ai.notice = None;
        if self.right.open && self.right.view == View::Ai {
            tx.focus_when_shown("ai:prompt", tx.focus_visible());
        }
    }

    /// Reloads the saved session list in the background.
    pub fn ai_refresh_sessions(&mut self) {
        let root = self.vault_root().to_path_buf();
        self.ai.session_job(SessionJob::List(root));
    }

    /// Opens a saved session once it is read in the background.
    pub fn ai_load_session(&mut self, id: &str) {
        if self.ai.ui.is_busy() || !sessions::is_valid_session_id(id) {
            return;
        }
        if id == self.ai.ui.session_id {
            self.ai.ui.sessions_popover_open = false;
            return;
        }
        self.ai_persist_session();
        let root = self.vault_root().to_path_buf();
        self.ai.session_job(SessionJob::Load(root, id.to_owned()));
    }

    pub fn ai_delete_session(&mut self, id: &str) {
        if !sessions::is_valid_session_id(id) {
            return;
        }
        self.ai.ui.saved_sessions.retain(|saved| saved.id != id);
        if id == self.ai.ui.session_id && !self.ai.ui.is_busy() {
            self.ai.ui.reset_session();
        }
        let root = self.vault_root().to_path_buf();
        self.ai.session_job(SessionJob::Delete(root, id.to_owned()));
    }

    pub(crate) fn ai_reset_for_vault(&mut self) {
        if self.ai.ui.is_busy() {
            self.ai_cancel();
        } else {
            self.ai.ui.request_phase = RequestPhase::Idle;
        }
        self.ai.ui.reset_session();
        self.ai.ui.saved_sessions.clear();
        self.ai.sessions_listed = false;
        self.ai.ui.proposals.clear();
        self.ai.ui.inline = InlineAiState::default();
        self.ai.folder_draft = None;
        self.ai.prompt = TextEdit::default();
        self.ai.notice = None;
        self.ai.saving_cards = false;
        self.ai.pending_note_cards = None;
        self.ai.card_writes = 0;
        self.ai.card_notes_written = 0;
        self.ai.card_write_error = None;
    }

    pub fn ai_clear_chat(&mut self) {
        if self.ai.ui.is_busy() {
            return;
        }
        self.ai.ui.turns.clear();
        self.ai.ui.request_phase = RequestPhase::Idle;
        self.ai.ui.markdown_cache.clear();
        self.ai.notice = None;
    }

    // -- Editor actions -----------------------------------------------------------------------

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
        self.ai_append_text_to_note(&response, tx);
    }

    /// Appends `text` to the end of the active note as one undoable edit.
    pub fn ai_append_text_to_note(&mut self, text: &str, tx: &mut Tx) {
        if text.trim().is_empty() {
            return;
        }
        if self.ai_append_to_note(text, tx) {
            self.ai.notice = Some(Notice::Info(Label::InsertedText.text().to_owned()));
        }
    }

    /// The active editor tab, switched to an editable mode. Sets a notice when there is none.
    fn ai_editable_tab(&mut self) -> Option<(u64, usize)> {
        let Some(id) = self.active_editor_tab_id() else {
            self.ai.notice = Some(Notice::Error(Label::NoEditor.text().to_owned()));
            return None;
        };
        let pane = self.active_pane;
        if !self.active_mode().is_editable() {
            self.set_editor_mode(pane, Mode::Live);
        }
        Some((id, pane))
    }

    fn ai_after_editor_edit(&mut self, id: u64, pane: usize, tx: &mut Tx) {
        self.editor_changed(id, tx);
        self.ai.notice = Some(Notice::Info(Label::InsertedText.text().to_owned()));
        tx.focus_when_shown(pane_key(pane, "editor"), tx.focus_visible());
    }

    /// Inserts `text` at the editor's caret (after any selection) as one undoable edit.
    pub fn ai_insert_text_at_cursor(&mut self, text: &str, tx: &mut Tx) {
        if text.is_empty() {
            return;
        }
        let Some((id, pane)) = self.ai_editable_tab() else {
            return;
        };
        let Some(tab) = self.tab_with_id_mut(id) else {
            return;
        };
        let (_, end) = tab.editor.text.range();
        tab.editor.text.undo_group(|edit| {
            edit.set_caret(end);
            edit.insert(text);
        });
        self.ai_after_editor_edit(id, pane, tx);
    }

    /// Replaces the editor's selection with `text` (inserts at the caret without one).
    pub fn ai_replace_selection(&mut self, text: &str, tx: &mut Tx) {
        let Some((id, pane)) = self.ai_editable_tab() else {
            return;
        };
        let Some(tab) = self.tab_with_id_mut(id) else {
            return;
        };
        tab.editor.text.undo_group(|edit| {
            edit.insert(text);
        });
        self.ai_after_editor_edit(id, pane, tx);
    }

    /// Appends `block` to the end of the active editor's body through its `TextEdit`, so undo,
    /// the dirty dot, the live index and atomic autosave treat it like typing.
    fn ai_append_to_note(&mut self, block: &str, tx: &mut Tx) -> bool {
        let Some((id, pane)) = self.ai_editable_tab() else {
            return false;
        };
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

    /// Resolves `[[target]]`, a path or a note title to a note in the index.
    pub fn ai_resolve_note(&self, target: &str) -> Option<VaultPath> {
        let target = target
            .trim()
            .trim_start_matches("[[")
            .trim_end_matches("]]");
        let target = target.split(['|', '#']).next().unwrap_or(target).trim();
        if target.is_empty() {
            return None;
        }
        for candidate in [target.to_owned(), format!("{target}.md")] {
            if let Ok(path) = VaultPath::new(&candidate)
                && self.index.contains(&path)
            {
                return Some(path);
            }
        }
        if let Some(source) = self
            .active_path()
            .and_then(|path| VaultPath::new(path).ok())
            && let Some(found) = self.index.resolve(&source, target)
        {
            return Some(found.clone());
        }
        let wanted = target.to_lowercase();
        self.index
            .quick_switch(target, 5)
            .into_iter()
            .find(|found| found.title.to_lowercase() == wanted)
            .map(|found| found.path)
    }

    /// Follows a `[[wikilink]]` clicked in the chat.
    pub fn ai_open_wikilink(&mut self, target: &str, tx: &mut Tx) {
        let (name, heading) = match target.split_once('#') {
            Some((name, heading)) => (name, Some(heading)),
            None => (target, None),
        };
        let name = name.split('|').next().unwrap_or(name).trim();
        if self.active_note().is_some() {
            let pane = self.active_pane;
            self.open_wikilink(pane, name, heading, tx, false);
        } else if let Some(path) = self.ai_resolve_note(name) {
            self.open_path(path.as_str(), false, tx);
        }
    }

    /// Opens a note a proposal names.
    pub fn ai_open_note_path(&mut self, path: &str, tx: &mut Tx) {
        if let Some(path) = self.ai_resolve_note(path) {
            self.open_path(path.as_str(), false, tx);
        }
    }

    // -- Proposals ----------------------------------------------------------------------------

    fn ai_set_proposal_status(&mut self, proposal_id: u64, status: ProposalStatus) {
        if let Some(proposal) = self.ai.ui.proposal_mut(proposal_id) {
            proposal.applying = false;
            proposal.status = status;
        }
    }

    /// The open editor tab for `path`: the active tab first, then any pane.
    fn ai_tab_for(&self, path: &str) -> Option<u64> {
        if let Some(id) = self.active_editor_tab_id()
            && self
                .tab_with_id(id)
                .is_some_and(|tab| tab.editor.path == path)
        {
            return Some(id);
        }
        self.panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .find(|tab| !tab.graph && tab.note.is_some() && tab.editor.path == path)
            .map(|tab| tab.id)
    }

    /// Applies an approved proposal: an edit through the open editor's undo group, or on the
    /// notes worker for a closed note; a new note on the notes worker; a grade's gap cards to the
    /// suggestions.
    pub fn ai_apply_proposal(&mut self, proposal_id: u64, tx: &mut Tx) {
        let Some(proposal) = self.ai.ui.proposal(proposal_id) else {
            return;
        };
        if proposal.applying || proposal.status == ProposalStatus::Applied {
            return;
        }
        match proposal.kind.clone() {
            ToolProposal::EditNote(edit, _) => self.ai_apply_edit(proposal_id, edit, tx),
            ToolProposal::CreateNote(create) => {
                let known: BTreeSet<String> = self
                    .index
                    .paths()
                    .map(|path| path.as_str().to_owned())
                    .collect();
                match diff::validate_new_note_path(&create.path, &known) {
                    Ok(path) => self.ai_send_note_job(
                        proposal_id,
                        crate::notes_ops::LibraryJob::CreateAiNote {
                            path,
                            content: create.content,
                            proposal_id,
                        },
                    ),
                    Err(error) => self.ai_set_proposal_status(
                        proposal_id,
                        ProposalStatus::Error(diff_error_text(&error)),
                    ),
                }
            }
            ToolProposal::StudentGrade(_) => self.ai_queue_gap_flashcards(proposal_id),
            ToolProposal::Flashcards(cards) => {
                if let Ok(source) = VaultPath::new(&cards.source_path) {
                    self.ai.ui.push_flashcards(
                        cards
                            .cards
                            .into_iter()
                            .map(|card| (source.clone(), card))
                            .collect(),
                    );
                }
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Applied);
            }
            ToolProposal::QuizQuestion(_) => {}
        }
    }

    fn ai_apply_edit(&mut self, proposal_id: u64, edit: core_ai::EditNoteProposal, tx: &mut Tx) {
        let path = match VaultPath::new(edit.path.trim()) {
            Ok(path) => path,
            Err(error) => {
                let message = diff_error_text(&DiffError::InvalidPath(error.to_string()));
                return self.ai_set_proposal_status(proposal_id, ProposalStatus::Error(message));
            }
        };
        let Some(id) = self.ai_tab_for(path.as_str()) else {
            return self.ai_send_note_job(
                proposal_id,
                crate::notes_ops::LibraryJob::ApplyAiEdit {
                    path,
                    old_text: edit.old_text,
                    new_text: edit.new_text,
                    proposal_id,
                },
            );
        };
        let Some(tab) = self.tab_with_id(id) else {
            return;
        };
        let busy = tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight > 0;
        match diff::apply_edit_text(&tab.editor.text.text, &edit.old_text, &edit.new_text) {
            Ok((_, range)) => {
                let pane = self
                    .tab_position(id)
                    .map_or(self.active_pane, |(pane, _)| pane);
                if let Some(tab) = self.tab_with_id_mut(id) {
                    tab.editor.text.undo_group(|text| {
                        text.set_selection(range.start, range.end);
                        text.insert(&edit.new_text);
                    });
                }
                self.editor_changed(id, tx);
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Applied);
                self.ai.notice = Some(Notice::Info(Label::EditApplied.text().to_owned()));
                if pane == self.active_pane {
                    tx.focus_when_shown(pane_key(pane, "editor"), tx.focus_visible());
                }
            }
            // The text may be in the frontmatter, which the editor keeps aside: a clean note
            // is edited on disk and reloaded.
            Err(DiffError::NotFound) if !busy => self.ai_send_note_job(
                proposal_id,
                crate::notes_ops::LibraryJob::ApplyAiEdit {
                    path,
                    old_text: edit.old_text,
                    new_text: edit.new_text,
                    proposal_id,
                },
            ),
            Err(DiffError::NotFound) => {
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Error(note_busy_text()))
            }
            Err(error) => self.ai_set_proposal_status(
                proposal_id,
                ProposalStatus::Error(diff_error_text(&error)),
            ),
        }
    }

    fn ai_send_note_job(&mut self, proposal_id: u64, job: crate::notes_ops::LibraryJob) {
        if self.request_library(job) {
            if let Some(proposal) = self.ai.ui.proposal_mut(proposal_id) {
                proposal.applying = true;
            }
        } else {
            self.ai_set_proposal_status(
                proposal_id,
                ProposalStatus::Error(i18n::t(Msg::VaultStillLoading).to_owned()),
            );
        }
    }

    /// The notes worker applied, or refused, an edit to a closed note.
    pub(crate) fn ai_edit_applied(
        &mut self,
        _path: &VaultPath,
        proposal_id: u64,
        result: Result<(), String>,
    ) {
        match result {
            Ok(()) => {
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Applied);
                self.ai.notice = Some(Notice::Info(Label::EditApplied.text().to_owned()));
            }
            Err(message) => {
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Error(message))
            }
        }
    }

    /// The notes worker created, or refused, a new note.
    pub(crate) fn ai_note_created(
        &mut self,
        _path: &VaultPath,
        proposal_id: u64,
        result: Result<(), String>,
        _tx: &mut Tx,
    ) {
        match result {
            Ok(()) => {
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Applied);
                self.ai.notice = Some(Notice::Info(Label::NoteCreated.text().to_owned()));
            }
            Err(message) => {
                self.ai_set_proposal_status(proposal_id, ProposalStatus::Error(message))
            }
        }
    }

    pub fn ai_dismiss_proposal(&mut self, proposal_id: u64) {
        if self
            .ai
            .ui
            .proposal(proposal_id)
            .is_some_and(|proposal| !proposal.applying)
        {
            self.ai_set_proposal_status(proposal_id, ProposalStatus::Dismissed);
        }
    }

    pub fn ai_reveal_quiz_hint(&mut self, proposal_id: u64) {
        if let Some(proposal) = self.ai.ui.proposal_mut(proposal_id)
            && let ToolProposal::QuizQuestion(quiz) = &proposal.kind
        {
            proposal.revealed_hints = (proposal.revealed_hints + 1).min(quiz.hints.len());
        }
    }

    /// Adds a grade's suggested cards for the gaps to the flashcard suggestions.
    pub fn ai_queue_gap_flashcards(&mut self, proposal_id: u64) {
        let Some(proposal) = self.ai.ui.proposal(proposal_id) else {
            return;
        };
        let ToolProposal::StudentGrade(grade) = &proposal.kind else {
            return;
        };
        if proposal.cards_queued || grade.suggested_cards.is_empty() {
            return;
        }
        let cards = grade.suggested_cards.clone();
        let source = grade
            .citations
            .iter()
            .find_map(|citation| self.ai_resolve_note(citation))
            .or_else(|| {
                self.active_path()
                    .and_then(|path| VaultPath::new(path).ok())
            });
        let Some(source) = source else {
            self.ai.notice = Some(Notice::Error(no_source_text()));
            return;
        };
        self.ai.ui.push_flashcards(
            cards
                .into_iter()
                .map(|card| (source.clone(), card))
                .collect(),
        );
        if let Some(proposal) = self.ai.ui.proposal_mut(proposal_id) {
            proposal.cards_queued = true;
        }
        self.ai.notice = Some(Notice::Info(Label::GapFlashcardsAdded.text().to_owned()));
    }

    pub fn ai_toggle_trace(&mut self, turn_idx: usize) {
        if let Some(turn) = self.ai.ui.turns.get_mut(turn_idx) {
            turn.trace_expanded = !turn.trace_expanded;
        }
    }

    // -- Flashcard saving ---------------------------------------------------------------------

    /// The selected suggestions, validated, grouped by source note.
    fn ai_selected_sections(&self) -> CardSections {
        let mut sections = CardSections::new();
        for proposal in self
            .ai
            .ui
            .proposals
            .iter()
            .filter(|proposal| proposal.selected)
        {
            if proposal.card.to_study_markdown().is_ok() {
                sections
                    .entry(proposal.source.clone())
                    .or_default()
                    .push(proposal.rendered_markdown.clone());
            }
        }
        sections
    }

    /// Saves the selected suggestions where `[ai].flashcard_target` says: the central
    /// `AI Flashcards.md`, or appended to each card's source note.
    pub fn ai_save_proposals(&mut self) {
        if self.loading || self.ai.saving_cards {
            return;
        }
        let sections = self.ai_selected_sections();
        if sections.is_empty() {
            return;
        }
        self.ai.notice = None;
        match self.settings.config.ai.flashcard_target {
            FlashcardTarget::CentralFile => {
                self.ai.saving_cards = self.append_ai_flashcards(sections);
            }
            FlashcardTarget::CurrentNote => {
                // Open editors take the cards through their undo group, which needs the next
                // `poll_ai`.
                self.ai.saving_cards = true;
                self.ai.pending_note_cards = Some(sections);
                wake(&self.ai.waker);
            }
        }
    }

    /// Appends cards to their source notes: open, editable tabs through the undo group, closed
    /// notes on the notes worker.
    fn ai_write_note_cards(&mut self, sections: CardSections, tx: &mut Tx) {
        self.ai.card_writes = 0;
        self.ai.card_write_error = None;
        let mut written = Vec::new();
        for (source, cards_md) in sections {
            if source.as_str() == cards::PATH {
                continue;
            }
            let open = self.ai_tab_for(source.as_str()).and_then(|id| {
                let tab = self.tab_with_id(id)?;
                Some((
                    id,
                    tab.editor.mode.is_editable(),
                    tab.editor.dirty || tab.editor.in_flight > 0,
                ))
            });
            match open {
                Some((id, true, _)) => {
                    let Some(tab) = self.tab_with_id_mut(id) else {
                        continue;
                    };
                    let tagged = cards::has_flashcards_tag(&tab.editor.source());
                    let body = tab.editor.text.text.clone();
                    let mut block = String::new();
                    if !tagged {
                        block.push_str("#flashcards\n\n");
                    }
                    block.push_str(
                        &cards_md
                            .iter()
                            .map(|card| card.trim_matches('\n'))
                            .collect::<Vec<_>>()
                            .join("\n\n"),
                    );
                    let insert = appended_block(&body, &block);
                    tab.editor.text.undo_group(|text| {
                        text.set_caret(body.len());
                        text.insert(&insert);
                    });
                    self.editor_changed(id, tx);
                    written.push(source);
                }
                Some((_, false, true)) => {
                    self.ai.card_write_error = Some(note_busy_text());
                }
                _ => {
                    let job = crate::notes_ops::LibraryJob::AppendAiCardsToNote {
                        path: source,
                        cards: cards_md,
                    };
                    if self.request_library(job) {
                        self.ai.card_writes += 1;
                    } else {
                        self.ai.card_write_error = Some(i18n::t(Msg::VaultStillLoading).to_owned());
                    }
                }
            }
        }
        for source in &written {
            self.ai_remove_saved_from(source);
        }
        self.ai.card_notes_written = written.len();
        if self.ai.card_writes == 0 {
            self.ai_finish_card_writes();
        }
    }

    fn ai_finish_card_writes(&mut self) {
        let written = std::mem::take(&mut self.ai.card_notes_written);
        self.ai.saving_cards = false;
        self.ai.notice = Some(match self.ai.card_write_error.take() {
            Some(message) => Notice::Error(message),
            None if written > 0 => Notice::Info(cards_saved_to_notes_text(written)),
            None => return,
        });
    }

    /// The notes worker appended cards to a closed note, or could not.
    pub(crate) fn ai_cards_appended(&mut self, path: &VaultPath, result: Result<(), String>) {
        self.ai.card_writes = self.ai.card_writes.saturating_sub(1);
        match result {
            Ok(()) => {
                self.ai.card_notes_written += 1;
                self.ai_remove_saved_from(path);
            }
            Err(message) => self.ai.card_write_error = Some(message),
        }
        if self.ai.card_writes == 0 && self.ai.saving_cards {
            self.ai_finish_card_writes();
        }
    }

    fn ai_remove_saved_from(&mut self, source: &VaultPath) {
        self.ai
            .ui
            .proposals
            .retain(|proposal| !(proposal.selected && &proposal.source == source));
    }

    /// Drops the suggestions that were just saved to the central file; unselected ones stay.
    pub(crate) fn ai_remove_saved_proposals(&mut self) {
        self.ai.ui.proposals.retain(|proposal| !proposal.selected);
    }

    pub fn ai_dismiss_proposals(&mut self) {
        if !self.ai.saving_cards {
            self.ai.ui.proposals.clear();
            self.ai.ui.skipped_cards = 0;
        }
    }

    // -- Composer: mentions and slash commands ------------------------------------------------

    /// Recomputes the `@` or `/` popup for the composer's text and caret.
    pub fn ai_update_composer_popup(&mut self) {
        let mut popup = mentions::detect_popup(
            &self.ai.prompt.text,
            self.ai.prompt.focus,
            &self.index,
            es(),
        );
        popup.keep_selection_from(&self.ai.ui.composer_popup);
        self.ai.ui.composer_popup = popup;
    }

    pub fn ai_move_popup(&mut self, delta: isize) {
        self.ai.ui.composer_popup.move_selection(delta);
    }

    pub fn ai_close_popup(&mut self) {
        self.ai.ui.composer_popup = ComposerPopup::None;
    }

    /// Accepts row `index`: a mention becomes a context chip and leaves the text; a command
    /// replaces what was typed with its trigger.
    pub fn ai_accept_popup(&mut self, index: usize, tx: &mut Tx) {
        let popup = std::mem::take(&mut self.ai.ui.composer_popup);
        let text = self.ai.prompt.text.clone();
        let caret = self.ai.prompt.focus.min(text.len());
        match popup {
            ComposerPopup::Mention {
                start_byte, items, ..
            } => {
                let Some(item) = items.into_iter().nth(index) else {
                    return;
                };
                if start_byte <= caret && text.is_char_boundary(start_byte) {
                    let mut updated = text[..start_byte].to_owned();
                    updated.push_str(text[caret..].trim_start_matches(' '));
                    self.ai.prompt.replace_text(&updated);
                    self.ai.prompt.set_caret(start_byte);
                }
                if !self.ai.ui.context_chips.contains(&item.chip) {
                    self.ai.ui.context_chips.push(item.chip);
                }
            }
            ComposerPopup::Slash { items, .. } => {
                let Some(item) = items.into_iter().nth(index) else {
                    return;
                };
                let mut updated = format!("{} ", item.trigger);
                let caret_after = updated.len();
                updated.push_str(text[caret..].trim_start());
                self.ai.prompt.replace_text(&updated);
                self.ai.prompt.set_caret(caret_after);
            }
            ComposerPopup::None => return,
        }
        tx.focus("ai:prompt", tx.focus_visible());
    }

    pub fn ai_remove_chip(&mut self, index: usize) {
        if index < self.ai.ui.context_chips.len() {
            self.ai.ui.context_chips.remove(index);
        }
    }

    /// Attaches a note, folder or tag to the next message.
    pub fn ai_add_chip(&mut self, chip: ContextChip) {
        if !self.ai.ui.context_chips.contains(&chip) {
            self.ai.ui.context_chips.push(chip);
        }
    }

    pub fn ai_toggle_backlinks(&mut self) {
        self.ai.ui.include_backlinks = !self.ai.ui.include_backlinks;
    }

    // -- Study and context-menu entry points --------------------------------------------------

    /// Opens the panel and runs `plan`. Without a connection the panel shows sign-in instead.
    fn ai_run_entry(&mut self, plan: TurnPlan, pedagogy: Option<AiPedagogy>, tx: &mut Tx) {
        self.open_ai_panel(tx);
        if !self.ai_ready() || self.ai.ui.is_busy() {
            return;
        }
        if let Some(pedagogy) = pedagogy {
            self.ai_set_pedagogy(pedagogy);
        }
        if self.ai_start_turn(plan) {
            tx.focus_when_shown("ai:prompt", tx.focus_visible());
        }
    }

    /// "Explain with AI" for a study card: explains the concept from the card's source note.
    pub fn ai_explain_study_card(
        &mut self,
        note_path: &VaultPath,
        front: &str,
        back: &str,
        tx: &mut Tx,
    ) {
        let prompt = format!(
            "I am reviewing this flashcard from [[{note_path}]] and need to understand it.\n\nQuestion: {front}\nAnswer: {back}\n\nUsing the attached source note, explain the concept behind the card: why the answer is right, an analogy or example, and a common confusion to avoid. If the card is ambiguous or tests more than one idea, suggest a better version."
        );
        let display = format!(
            "{}: {}",
            Label::ExplainWithAi.text(),
            truncate_chars(front, 80)
        );
        let plan = TurnPlan {
            prompt,
            display,
            include_note: false,
            chips: vec![ContextChip::Note(note_path.as_str().to_owned())],
            agent: self.ai_mode() == AiMode::Agent,
            action: "explain-card".to_owned(),
            quick: None,
        };
        self.ai_run_entry(plan, None, tx);
    }

    /// Practices the weakest topics from the review history, optionally within an exam's scope.
    pub fn ai_practice_weak_topics(&mut self, exam_scope: Option<String>, tx: &mut Tx) {
        let mut prompt = SlashCommand::Weak.prompt().to_owned();
        if let Some(scope) = exam_scope
            .as_deref()
            .filter(|scope| !scope.trim().is_empty())
        {
            prompt.push_str(&format!(
                " Pass \"{}\" as the scope of get_study_overview and stay within it.",
                scope.trim()
            ));
        }
        let plan = TurnPlan {
            prompt,
            display: Label::PracticeWeakTopics.text().to_owned(),
            include_note: false,
            chips: Vec::new(),
            agent: true,
            action: "weak-topics".to_owned(),
            quick: None,
        };
        self.ai_run_entry(plan, Some(AiPedagogy::SocraticTutor), tx);
    }

    /// A mock oral exam with rubric grading, optionally within an exam's scope.
    pub fn ai_start_mock_oral(&mut self, exam_scope: Option<String>, tx: &mut Tx) {
        let scope = exam_scope
            .as_deref()
            .map(str::trim)
            .filter(|scope| !scope.is_empty());
        let mut prompt = String::from("Run a mock oral exam for me. Call get_study_overview");
        if let Some(scope) = scope {
            prompt.push_str(&format!(" with the scope \"{scope}\""));
        }
        prompt.push_str(" to see what the exam covers and where I am weak, read the key notes, then ask one applied oral-exam question at a time with propose_quiz_question. After each of my answers, grade it with grade_student_answer, then continue with a harder or a weaker topic.");
        let plan = TurnPlan {
            prompt,
            display: Label::MockOralExam.text().to_owned(),
            include_note: false,
            chips: Vec::new(),
            agent: true,
            action: "mock-oral".to_owned(),
            quick: None,
        };
        self.ai_run_entry(plan, Some(AiPedagogy::ExamCoach), tx);
    }

    /// Triage for an exam that is behind its study pace.
    pub fn ai_triage_exam(&mut self, exam_id: &str, tx: &mut Tx) {
        let prompt = format!(
            "My exam with id \"{exam_id}\" is behind its study pace. Call get_study_overview with the scope \"{exam_id}\", look at its due and new cards, the days left and my weakest notes, and check flashcard coverage with get_existing_cards. Recommend which notes to prioritize, which topics have no flashcards yet, and a realistic plan for the days left."
        );
        let plan = TurnPlan {
            prompt,
            display: Label::TriageExam.text().to_owned(),
            include_note: false,
            chips: Vec::new(),
            agent: true,
            action: "triage-exam".to_owned(),
            quick: None,
        };
        self.ai_run_entry(plan, None, tx);
    }

    /// A context-menu action on a note: `ask` attaches it to the composer; `flashcards` or
    /// `cards`, `explain`, `improve`, `summarize`, `quiz`, `organize`, `selftest`, `diagram`
    /// (or any slash trigger) run that command on it.
    pub fn ai_open_with_note_action(&mut self, path: &VaultPath, action: &str, tx: &mut Tx) {
        let chip = ContextChip::Note(path.as_str().to_owned());
        let action = action.trim().trim_start_matches('/').to_lowercase();
        if action.is_empty() || action == "ask" {
            self.open_ai_panel(tx);
            self.ai_add_chip(chip);
            tx.focus_when_shown("ai:prompt", tx.focus_visible());
            return;
        }
        let command = match action.as_str() {
            "flashcards" => Some(SlashCommand::Cards),
            other => SlashCommand::from_trigger(other),
        };
        let Some(command) = command.filter(|command| !command.is_local()) else {
            self.open_ai_panel(tx);
            return;
        };
        if command == SlashCommand::Cards && self.active_path() == Some(path.as_str()) {
            self.open_ai_panel(tx);
            if self.ai_ready() {
                self.ai_suggest_flashcards();
            }
            return;
        }
        self.open_ai_panel(tx);
        let display = format!("{} {}", command.trigger(es()), chip.label());
        if self.ai_run_slash(command, "", vec![chip], false, display) {
            tx.focus_when_shown("ai:prompt", tx.focus_visible());
        }
    }

    pub fn ai_open_folder_cards_for(&mut self, folder: &str, tx: &mut Tx) {
        self.ai_open_folder_cards(folder, tx);
    }

    // -- Inline bar (Mod+K) -------------------------------------------------------------------

    /// Opens the inline bar on the active editor's selection (or caret).
    pub fn ai_inline_open(&mut self, tx: &mut Tx) {
        let Some(id) = self.active_editor_tab_id() else {
            self.ai.notice = Some(Notice::Error(Label::NoEditor.text().to_owned()));
            return;
        };
        if self.ai.ui.inline_busy() {
            self.ai_cancel();
        }
        let Some(tab) = self.tab_with_id(id) else {
            return;
        };
        let (start, end) = tab.editor.text.range();
        let (start, end) = (start.min(end), start.max(end));
        let selected_text = tab
            .editor
            .text
            .text
            .get(start..end)
            .unwrap_or("")
            .to_owned();
        let note_path = VaultPath::new(&tab.editor.path).ok();
        self.ai.ui.inline = InlineAiState {
            open: true,
            note_path,
            selection_range: Some(start..end),
            selected_text,
            ..InlineAiState::default()
        };
        tx.focus_when_shown(INLINE_PROMPT_KEY, tx.focus_visible());
    }

    /// Sends the inline instruction: a rewrite of the selection, or text for the caret.
    pub fn ai_inline_submit(&mut self, _tx: &mut Tx) {
        let instruction = self.ai.ui.inline.prompt.text.trim().to_owned();
        if instruction.is_empty() || !self.ai.ui.inline.open {
            return;
        }
        if !self.ai_ready() {
            self.ai.ui.inline.error = Some(Label::Intro.text().to_owned());
            return;
        }
        if self.ai.ui.is_busy() {
            return;
        }
        let Some(path) = self.ai.ui.inline.note_path.clone() else {
            return;
        };
        let Some(model) = self.ai_model() else {
            self.ai.ui.inline.error = Some(Label::ChooseModel.text().to_owned());
            return;
        };
        let Some(source) = self
            .ai_tab_for(path.as_str())
            .and_then(|id| self.tab_with_id(id))
            .map(|tab| tab.editor.source())
        else {
            return;
        };
        let selected = self.ai.ui.inline.selected_text.clone();
        let has_selection = !selected.trim().is_empty();
        let (summary, context) = build_note_context(
            NoteContextInput {
                path: path.as_str().to_owned(),
                title: crate::vault::display_name(path.as_str(), false),
                content: source,
                selection: has_selection.then(|| selected.clone()),
                backlink_snippets: Vec::new(),
            },
            DEFAULT_CONTEXT_BUDGET,
        );
        let prompt = if has_selection {
            format!(
                "Rewrite the selected text (the context above) following this instruction: {instruction}\n\nReturn only the replacement Markdown for the selection, without explanations and without a code fence around it. Keep the language of the original text unless the instruction asks otherwise."
            )
        } else {
            format!(
                "Write Markdown to insert at the cursor in this note, following this instruction: {instruction}\n\nReturn only the Markdown to insert, without explanations and without a code fence around it. Match the language of the note unless the instruction asks otherwise."
            )
        };
        let request = agent_chat_request(
            model,
            &context,
            &[],
            &prompt,
            self.ai_language(),
            core_ai::PedagogyMode::Standard,
            false,
        );
        let input = RequestInput {
            vault_root: self.vault_root().to_path_buf(),
            context: Some(summary),
            request,
        };
        if self.ai_dispatch(AiEffect::InlineEdit(input)) {
            self.ai.ui.inline.instruction = instruction;
        }
    }

    /// Cleans up the inline answer and previews it as a diff of the note body.
    fn ai_inline_finished(&mut self) {
        let inline = &self.ai.ui.inline;
        if !inline.open || inline.error.is_some() || inline.streaming_text.trim().is_empty() {
            return;
        }
        let replacement = strip_outer_fence(&inline.streaming_text);
        let (Some(path), Some(range)) = (inline.note_path.clone(), inline.selection_range.clone())
        else {
            return;
        };
        let body = self
            .ai_tab_for(path.as_str())
            .and_then(|id| self.tab_with_id(id))
            .map(|tab| tab.editor.text.text.clone());
        self.ai.ui.inline.streaming_text = replacement.clone();
        let Some(body) = body else {
            return;
        };
        if range.end > body.len()
            || !body.is_char_boundary(range.start)
            || !body.is_char_boundary(range.end)
        {
            return;
        }
        let mut edited = String::with_capacity(body.len() + replacement.len());
        edited.push_str(&body[..range.start]);
        edited.push_str(&replacement);
        edited.push_str(&body[range.end..]);
        self.ai.ui.inline.diff = diff::compute_edit_diff(path.as_str(), &body, &body, &edited).ok();
    }

    /// Applies the inline answer to the selection as one undoable edit and closes the bar.
    pub fn ai_inline_apply(&mut self, tx: &mut Tx) {
        let inline = &self.ai.ui.inline;
        if inline.busy || inline.streaming_text.is_empty() {
            return;
        }
        let (Some(path), Some(range)) = (inline.note_path.clone(), inline.selection_range.clone())
        else {
            return;
        };
        let replacement = inline.streaming_text.clone();
        let expected = inline.selected_text.clone();
        let Some(id) = self.ai_tab_for(path.as_str()) else {
            self.ai.ui.inline.error = Some(inline_changed_text());
            return;
        };
        let unchanged = self
            .tab_with_id(id)
            .and_then(|tab| tab.editor.text.text.get(range.clone()))
            .is_some_and(|current| current == expected);
        if !unchanged {
            self.ai.ui.inline.error = Some(inline_changed_text());
            return;
        }
        let pane = self
            .tab_position(id)
            .map_or(self.active_pane, |(pane, _)| pane);
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.text.undo_group(|text| {
                text.set_selection(range.start, range.end);
                text.insert(&replacement);
            });
        }
        self.editor_changed(id, tx);
        self.ai.ui.inline = InlineAiState::default();
        tx.focus_when_shown(pane_key(pane, "editor"), tx.focus_visible());
    }

    /// Closes the inline bar, stopping its request, and returns to the editor.
    pub fn ai_inline_dismiss(&mut self, tx: &mut Tx) {
        if self.ai.ui.inline_busy() {
            self.ai_cancel();
        }
        self.ai.ui.inline = InlineAiState::default();
        let pane = self.active_pane;
        tx.focus_when_shown(pane_key(pane, "editor"), tx.focus_visible());
    }

    /// Moves the inline exchange to the panel: the note becomes a chip, and an answer becomes a
    /// chat turn to follow up on.
    pub fn ai_inline_continue_in_panel(&mut self, tx: &mut Tx) {
        if self.ai.ui.inline_busy() {
            self.ai_cancel();
        }
        let inline = std::mem::take(&mut self.ai.ui.inline);
        let instruction = if inline.instruction.is_empty() {
            inline.prompt.text.trim().to_owned()
        } else {
            inline.instruction.clone()
        };
        if let Some(path) = &inline.note_path {
            self.ai_add_chip(ContextChip::Note(path.as_str().to_owned()));
        }
        if !inline.streaming_text.trim().is_empty() && !instruction.is_empty() {
            let selection = inline.selected_text.trim();
            let prompt = if selection.is_empty() {
                instruction.clone()
            } else {
                core_ai::user_turn_content(selection, &instruction)
            };
            self.ai.ui.push_turn(ChatTurn {
                prompt,
                display_prompt: instruction,
                context_label: inline
                    .note_path
                    .as_ref()
                    .map(|path| file_name(path.as_str()).to_owned()),
                response: inline.streaming_text,
                completed: true,
                ..ChatTurn::default()
            });
        } else if !instruction.is_empty() {
            self.ai.prompt = TextEdit::new(instruction);
        }
        self.open_ai_panel(tx);
        tx.focus_when_shown("ai:prompt", tx.focus_visible());
    }
}

/// A connected assistant with one answer, or with flashcard proposals, for headless captures.
pub fn scene(state: &mut State, cards: bool) {
    use super::{AccountInfo, FlashcardProposal};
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
        let source = VaultPath::new(crate::PITCH_NOTE).expect("valid scene note path");
        let card = |kind, question: &str, answer: &str, markdown: &str| {
            FlashcardProposal::new(
                source.clone(),
                SuggestedFlashcard {
                    kind,
                    question: question.to_owned(),
                    answer: answer.to_owned(),
                    markdown: markdown.to_owned(),
                },
            )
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
    } else {
        state.ai.ui.turns = vec![ChatTurn {
            prompt: "What is this pitch about?".to_owned(),
            display_prompt: "What is this pitch about?".to_owned(),
            response: "A Markdown notes app that keeps files as the source of truth, syncs through GitHub and turns notes into flashcards.".to_owned(),
            completed: true,
            ..ChatTurn::default()
        }];
        state.ai.ui.request_phase = RequestPhase::Completed;
    }
    state.show_right_view(View::Ai);
}

pub fn folder_scene(state: &mut State) {
    scene(state, false);
    state.ai.folder_draft = Some(FolderDraft {
        path: TextEdit::new("Pitches"),
        instructions: TextEdit::new("Focus on definitions and use short answers."),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_blocks_start_after_one_blank_line() {
        assert_eq!(appended_block("", "A :: B"), "A :: B\n");
        assert_eq!(appended_block("Text", "A :: B"), "\n\nA :: B\n");
        assert_eq!(appended_block("Text\n", "A :: B\n"), "\nA :: B\n");
        assert_eq!(appended_block("Text\n\n", "A :: B"), "A :: B\n");
    }

    #[test]
    fn an_outer_fence_is_removed_from_inline_answers() {
        assert_eq!(strip_outer_fence("```markdown\n# A\nB\n```"), "# A\nB");
        assert_eq!(strip_outer_fence("  plain text \n"), "plain text");
        assert_eq!(strip_outer_fence("```inline```"), "```inline```");
    }

    #[test]
    fn titles_use_the_first_line_and_are_cut() {
        assert_eq!(truncate_chars("\n  Hello world\nmore", 60), "Hello world");
        assert_eq!(truncate_chars("abcdef", 4), "abc…");
    }

    #[test]
    fn worker_events_keep_their_request() {
        let ShellEvent::Ai { request_id, event } = from_worker(WorkerEvent::Delta {
            request_id: 7,
            text: "x".into(),
        }) else {
            panic!("expected an AI event");
        };
        assert_eq!(request_id, Some(7));
        assert!(matches!(event, AiEvent::Delta(text) if text == "x"));
        let ShellEvent::Ai { request_id, .. } = from_worker(WorkerEvent::SignedOut) else {
            panic!("expected an AI event");
        };
        assert_eq!(request_id, None);
    }
}
