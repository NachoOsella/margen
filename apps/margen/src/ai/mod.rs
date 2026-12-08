//! Desktop AI state and worker interface. The shell owns user consent and browser launch.
//!
//! [`AiUi`] is the reducer: the shell asks it to [`begin`](AiUi::begin) an [`AiEffect`] (one
//! operation at a time) and feeds it the worker's [`AiEvent`]s in order through
//! [`apply`](AiUi::apply). It holds the chat of the current session, its tool traces and
//! reviewable proposals, flashcard suggestions with their Markdown rendered once, the inline
//! editor bar and the composer's `@`/`/` popup. Nothing here touches the disk or the network.

pub(crate) mod cards;
pub mod diff;
pub(crate) mod folder;
pub mod inline;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the generic callback wait is exercised by the loopback tests"
    )
)]
pub mod loopback;
pub mod markdown;
pub mod mentions;
pub mod proposals;
pub mod redact;
pub mod sessions;
pub mod shell;
pub mod storage;
pub mod strings;
pub mod tools;
pub mod view;
mod worker;

use std::ops::Range;
use std::path::PathBuf;

use core_ai::{
    AiError, ChatMessage, ChatRequest, ChatRole, ModelInfo, NoteContextSummary, QuickAction,
    SuggestedFlashcard, TokenUsage,
};
use core_config::{AiMode, AiPedagogy};
use core_vault::VaultPath;
use rune::TextEdit;
use tokio::sync::oneshot;

pub use self::folder::FolderRequest;

pub use shell::AiShell;
#[cfg_attr(
    not(test),
    allow(unused_imports, reason = "the legacy interface is kept for its tests")
)]
pub use worker::spawn_effect;

/// The default character budget of the chat history sent with each request.
pub const HISTORY_BUDGET_CHARS: usize = 24_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthPhase {
    #[default]
    SignedOut,
    Loading,
    Starting,
    WaitingForBrowser,
    Connecting,
    SigningOut,
    Ready,
    Failed(AiError),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RequestPhase {
    #[default]
    Idle,
    Streaming,
    Cancelling,
    Completed,
    Failed(AiError),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct AccountInfo {
    pub email: Option<String>,
    pub name: Option<String>,
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the views of Wave 2B and 2C read these")
)]
/// A proposal the agent made during a turn, with where the user's review stands.
#[derive(Clone, Debug)]
pub struct UiProposal {
    /// Unique within the app run; the handlers address proposals by it.
    pub id: u64,
    pub kind: tools::ToolProposal,
    pub status: proposals::ProposalStatus,
    /// Quiz hints shown so far.
    pub revealed_hints: usize,
    /// Whether a grade's gap flashcards were added to the suggestions.
    pub cards_queued: bool,
    /// An approved edit or note waiting for the notes worker.
    pub applying: bool,
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the views of Wave 2B and 2C read these")
)]
#[derive(Clone, Default)]
pub struct ChatTurn {
    /// The exact user message sent to the model, context included. The history repeats it
    /// unchanged so the conversation prefix stays stable.
    pub prompt: String,
    /// The clean, localized text the user bubble shows.
    pub display_prompt: String,
    /// What was attached, such as `Note.md · Selection` or `@Bio/`.
    pub context_label: Option<String>,
    pub response: String,
    pub reasoning: String,
    pub completed: bool,
    /// Why the turn failed, so the bubble can offer Retry in place.
    pub failed: Option<AiError>,
    pub tool_steps: Vec<proposals::ToolTraceItem>,
    pub trace_expanded: bool,
    pub proposals: Vec<UiProposal>,
    pub usage: Option<TokenUsage>,
}

impl ChatTurn {
    /// The text the user bubble shows: the display prompt, else the sent prompt.
    pub fn shown_prompt(&self) -> &str {
        if self.display_prompt.is_empty() {
            &self.prompt
        } else {
            &self.display_prompt
        }
    }
}

#[derive(Clone)]
pub struct FlashcardProposal {
    pub source: VaultPath,
    pub card: SuggestedFlashcard,
    pub selected: bool,
    /// The card's study Markdown, validated once when the proposal arrives, never in a view.
    pub rendered_markdown: String,
}

impl FlashcardProposal {
    pub fn new(source: VaultPath, card: SuggestedFlashcard) -> Self {
        let rendered_markdown = card
            .to_study_markdown()
            .unwrap_or_else(|_| card.markdown.clone());
        Self {
            source,
            card,
            selected: true,
            rendered_markdown,
        }
    }
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the views of Wave 2B and 2C read these")
)]
/// The `Mod+K` bar in the editor.
#[derive(Default)]
pub struct InlineAiState {
    pub open: bool,
    pub note_path: Option<VaultPath>,
    /// Byte range of the selection in the editor body when the bar opened.
    pub selection_range: Option<Range<usize>>,
    pub selected_text: String,
    /// The instruction field.
    pub prompt: TextEdit,
    /// The instruction last sent, for "Continue in panel".
    pub instruction: String,
    pub request_id: Option<u64>,
    pub streaming_text: String,
    pub diff: Option<diff::NoteDiff>,
    pub error: Option<String>,
    pub busy: bool,
}

/// Snapshot the request and note disclosure metadata at the point where the user confirms.
pub struct RequestInput {
    pub vault_root: PathBuf,
    pub context: Option<NoteContextSummary>,
    pub request: ChatRequest,
}

#[allow(clippy::large_enum_variant)]
pub enum AiEffect {
    LoadCredential,
    StartOAuth {
        lang_es: bool,
    },
    RefreshAndFetchModels,
    TestConnection,
    SignOut,
    SendChat(RequestInput),
    RunQuickAction {
        action: QuickAction,
        input: RequestInput,
    },
    SuggestFlashcards(RequestInput),
    SuggestFolderFlashcards(FolderRequest),
    /// A multi-step agent turn with read tools over `snapshot` and reviewable proposals.
    AgentTurn {
        input: RequestInput,
        max_steps: u8,
        snapshot: Option<tools::VaultSnapshot>,
        /// Audit label, such as `chat` or `slash-organize`.
        action: String,
    },
    /// The `Mod+K` bar's rewrite of a selection; streams into [`InlineAiState`].
    InlineEdit(RequestInput),
    /// Stores an OpenAI API key in the device credential file, or removes it with `None`.
    SaveApiKey {
        api_key: Option<String>,
    },
}

pub enum AiEvent {
    CredentialLoaded(Option<AccountInfo>),
    AuthUrlReady(String),
    ExchangingCode,
    AccountConnected(AccountInfo),
    ModelsReady(Vec<ModelInfo>),
    SignedOut,
    Delta(String),
    Completed {
        full_text: String,
    },
    FlashcardsReady(Vec<(VaultPath, SuggestedFlashcard)>),
    Finished(Result<(), AiError>),
    /// The credential file was read: the ChatGPT account, and whether an API key is stored.
    CredentialState {
        account: Option<AccountInfo>,
        has_api_key: bool,
    },
    ApiKeySaved {
        has_api_key: bool,
    },
    StepStarted(u8),
    ReasoningDelta(String),
    ToolCallStarted {
        call_id: String,
        name: String,
    },
    ToolCallFinished {
        call_id: String,
        name: String,
        summary: String,
        detail: Option<String>,
        is_error: bool,
    },
    Proposal(tools::ToolProposal),
    Usage(TokenUsage),
    FolderProgress {
        current: usize,
        total: usize,
        note_path: String,
    },
    /// Cards of one note, appended to the suggestions as they arrive.
    FlashcardsChunk {
        cards: Vec<(VaultPath, SuggestedFlashcard)>,
        skipped: usize,
    },
    FolderPartialFailure {
        note_path: String,
        error: AiError,
    },
}

pub struct EffectHandle(oneshot::Sender<()>);

impl EffectHandle {
    pub fn cancel(self) {
        let _ = self.0.send(());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    Auth,
    Chat,
    Flashcards,
    Inline,
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the views of Wave 2B and 2C read these")
)]
pub struct AiUi {
    pub auth_phase: AuthPhase,
    pub request_phase: RequestPhase,
    pub account: Option<AccountInfo>,
    pub models: Vec<ModelInfo>,
    pub turns: Vec<ChatTurn>,
    pub proposals: Vec<FlashcardProposal>,
    /// Whether the device credential file holds an OpenAI API key.
    pub has_api_key: bool,
    /// Sign-out was asked for while another operation ran; it starts as soon as that one ends.
    pub pending_sign_out: bool,
    pub session_id: String,
    pub session_title: String,
    pub session_created_at: u64,
    pub saved_sessions: Vec<sessions::SessionMeta>,
    pub sessions_popover_open: bool,
    pub model_popover_open: bool,
    /// This chat's mode and study style; `None` follows the vault settings.
    pub mode: Option<AiMode>,
    pub pedagogy: Option<AiPedagogy>,
    pub include_backlinks: bool,
    pub context_chips: Vec<mentions::ContextChip>,
    pub composer_popup: mentions::ComposerPopup,
    /// The agent step in progress (from 1) and the turn's limit; 0 when idle.
    pub current_step: u8,
    pub max_steps: u8,
    /// `(current, total, note)` of a folder request.
    pub folder_progress: Option<(usize, usize, String)>,
    pub folder_skipped_cards: usize,
    pub folder_failures: Vec<String>,
    /// Invalid cards dropped from the current suggestions.
    pub skipped_cards: usize,
    /// Follow the stream; false once the user scrolls up.
    pub auto_scroll: bool,
    pub markdown_cache: markdown::MarkdownCache,
    pub inline: InlineAiState,
    /// The last prompt sent, for `↑` in an empty composer.
    pub last_prompt: String,
    active: Option<Operation>,
    handle: Option<EffectHandle>,
    cancelling: bool,
    next_proposal_id: u64,
    /// Whether the session changed since it was last saved.
    session_dirty: bool,
}

impl Default for AiUi {
    fn default() -> Self {
        Self {
            auth_phase: AuthPhase::default(),
            request_phase: RequestPhase::default(),
            account: None,
            models: Vec::new(),
            turns: Vec::new(),
            proposals: Vec::new(),
            has_api_key: false,
            pending_sign_out: false,
            session_id: String::new(),
            session_title: String::new(),
            session_created_at: 0,
            saved_sessions: Vec::new(),
            sessions_popover_open: false,
            model_popover_open: false,
            mode: None,
            pedagogy: None,
            include_backlinks: true,
            context_chips: Vec::new(),
            composer_popup: mentions::ComposerPopup::None,
            current_step: 0,
            max_steps: 0,
            folder_progress: None,
            folder_skipped_cards: 0,
            folder_failures: Vec::new(),
            skipped_cards: 0,
            auto_scroll: true,
            markdown_cache: markdown::MarkdownCache::default(),
            inline: InlineAiState::default(),
            last_prompt: String::new(),
            active: None,
            handle: None,
            cancelling: false,
            next_proposal_id: 0,
            session_dirty: false,
        }
    }
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the views of Wave 2B and 2C read these")
)]
impl AiUi {
    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    /// Whether a chat or agent turn is running.
    pub fn chat_busy(&self) -> bool {
        self.active == Some(Operation::Chat)
    }

    /// Whether the inline bar's request is running.
    pub fn inline_busy(&self) -> bool {
        self.active == Some(Operation::Inline)
    }

    /// Whether a note or folder flashcard request is running.
    pub fn flashcards_busy(&self) -> bool {
        self.active == Some(Operation::Flashcards)
    }

    /// Adds a finished turn that did not come from a request, such as an inline answer moved to
    /// the panel.
    pub fn push_turn(&mut self, turn: ChatTurn) {
        self.turns.push(turn);
        self.session_dirty = true;
    }

    pub fn is_cancelling(&self) -> bool {
        self.cancelling
    }

    /// Accept a single operation. Start it only if this returns true. In particular,
    /// sign-out waits until cancellation has finished and no task can write credentials back.
    pub fn begin(&mut self, effect: &AiEffect) -> bool {
        if self.is_busy() {
            return false;
        }
        let phase = match effect {
            AiEffect::LoadCredential => AuthPhase::Loading,
            AiEffect::StartOAuth { .. } => AuthPhase::Starting,
            AiEffect::RefreshAndFetchModels | AiEffect::TestConnection => AuthPhase::Connecting,
            AiEffect::SignOut => AuthPhase::SigningOut,
            AiEffect::SaveApiKey { .. } => {
                self.active = Some(Operation::Auth);
                return true;
            }
            AiEffect::SendChat(input)
            | AiEffect::RunQuickAction { input, .. }
            | AiEffect::AgentTurn { input, .. } => {
                let prompt = last_user_message(&input.request);
                self.turns.push(ChatTurn {
                    prompt,
                    ..ChatTurn::default()
                });
                self.max_steps = match effect {
                    AiEffect::AgentTurn { max_steps, .. } => core_ai::clamp_agent_steps(*max_steps),
                    _ => 1,
                };
                self.current_step = 0;
                self.auto_scroll = true;
                self.session_dirty = true;
                self.request_phase = RequestPhase::Streaming;
                self.active = Some(Operation::Chat);
                return true;
            }
            AiEffect::InlineEdit(_) => {
                self.inline.busy = true;
                self.inline.streaming_text.clear();
                self.inline.diff = None;
                self.inline.error = None;
                self.active = Some(Operation::Inline);
                return true;
            }
            AiEffect::SuggestFlashcards(_) | AiEffect::SuggestFolderFlashcards(_) => {
                self.proposals.clear();
                self.skipped_cards = 0;
                self.folder_skipped_cards = 0;
                self.folder_failures.clear();
                self.folder_progress = None;
                self.request_phase = RequestPhase::Streaming;
                self.active = Some(Operation::Flashcards);
                return true;
            }
        };
        self.auth_phase = phase;
        self.active = Some(Operation::Auth);
        true
    }

    pub fn attach(&mut self, handle: EffectHandle) {
        if self.is_busy() && !self.cancelling {
            self.handle = Some(handle);
        }
    }

    /// Cancels a legacy effect through its handle. Returns false when there is none.
    pub fn cancel(&mut self) -> bool {
        let Some(handle) = self.handle.take() else {
            return false;
        };
        handle.cancel();
        self.mark_cancelling();
        true
    }

    /// Records that the running operation was asked to stop; its events are ignored until its
    /// `Finished` arrives. Returns false when nothing runs.
    pub fn mark_cancelling(&mut self) -> bool {
        if !self.is_busy() {
            return false;
        }
        self.cancelling = true;
        if matches!(self.active, Some(Operation::Chat | Operation::Flashcards)) {
            self.request_phase = RequestPhase::Cancelling;
        }
        true
    }

    /// Sets what the last turn's bubble shows, after the shell started it.
    pub fn label_last_turn(&mut self, display_prompt: String, context_label: Option<String>) {
        if let Some(turn) = self.turns.last_mut() {
            turn.display_prompt = display_prompt;
            turn.context_label = context_label;
        }
    }

    fn take_proposal_id(&mut self) -> u64 {
        self.next_proposal_id += 1;
        self.next_proposal_id
    }

    pub fn proposal(&self, id: u64) -> Option<&UiProposal> {
        self.turns
            .iter()
            .flat_map(|turn| &turn.proposals)
            .find(|proposal| proposal.id == id)
    }

    pub fn proposal_mut(&mut self, id: u64) -> Option<&mut UiProposal> {
        self.turns
            .iter_mut()
            .flat_map(|turn| &mut turn.proposals)
            .find(|proposal| proposal.id == id)
    }

    /// Whether the session has unsaved changes; clears the flag.
    pub fn take_session_dirty(&mut self) -> bool {
        std::mem::take(&mut self.session_dirty)
    }

    /// Adds flashcard suggestions, rendering each card once.
    pub fn push_flashcards(&mut self, cards: Vec<(VaultPath, SuggestedFlashcard)>) {
        self.proposals.extend(
            cards
                .into_iter()
                .map(|(source, card)| FlashcardProposal::new(source, card)),
        );
    }

    /// Reduces worker events. Only returns a URL when the current browser flow should open it.
    /// The caller must deliver events in order, including Finished after thread-start failures.
    pub fn apply(&mut self, event: AiEvent) -> Option<String> {
        let active = self.active?;
        let live = !self.cancelling;
        match event {
            AiEvent::AuthUrlReady(url) if active == Operation::Auth && live => {
                self.auth_phase = AuthPhase::WaitingForBrowser;
                return Some(url);
            }
            AiEvent::ExchangingCode if active == Operation::Auth && live => {
                self.auth_phase = AuthPhase::Connecting;
            }
            AiEvent::CredentialLoaded(account) if active == Operation::Auth => {
                self.account = account;
                self.models.clear();
            }
            AiEvent::CredentialState {
                account,
                has_api_key,
            } if active == Operation::Auth => {
                self.account = account;
                self.has_api_key = has_api_key;
                self.models.clear();
            }
            AiEvent::ApiKeySaved { has_api_key } if active == Operation::Auth => {
                self.has_api_key = has_api_key;
                self.models.clear();
            }
            AiEvent::AccountConnected(account) if active == Operation::Auth => {
                self.account = Some(account);
                self.models.clear();
            }
            AiEvent::ModelsReady(models) if active == Operation::Auth => self.models = models,
            AiEvent::SignedOut if active == Operation::Auth => {
                self.account = None;
                self.models.clear();
                self.turns.clear();
                self.proposals.clear();
                self.context_chips.clear();
                self.inline = InlineAiState::default();
                self.request_phase = RequestPhase::Idle;
            }
            AiEvent::Delta(delta) if live => match active {
                Operation::Chat => {
                    if let Some(turn) = self.turns.last_mut() {
                        turn.response.push_str(&delta);
                    }
                }
                Operation::Inline => self.inline.streaming_text.push_str(&delta),
                _ => {}
            },
            AiEvent::Completed { full_text } if live => match active {
                Operation::Chat => {
                    if let Some(turn) = self.turns.last_mut() {
                        turn.response = full_text;
                        turn.completed = true;
                    }
                }
                Operation::Inline => self.inline.streaming_text = full_text,
                _ => {}
            },
            AiEvent::StepStarted(step) if live && active == Operation::Chat => {
                self.current_step = step;
            }
            AiEvent::ReasoningDelta(delta) if live && active == Operation::Chat => {
                if let Some(turn) = self.turns.last_mut() {
                    turn.reasoning.push_str(&delta);
                }
            }
            AiEvent::ToolCallStarted { call_id, name } if live && active == Operation::Chat => {
                if let Some(turn) = self.turns.last_mut() {
                    turn.tool_steps.push(proposals::ToolTraceItem {
                        call_id,
                        summary: strings::tool_label(&name).to_owned(),
                        name,
                        detail: None,
                        is_error: false,
                        in_progress: true,
                    });
                }
            }
            AiEvent::ToolCallFinished {
                call_id,
                name,
                summary,
                detail,
                is_error,
            } if live && active == Operation::Chat => {
                if let Some(turn) = self.turns.last_mut() {
                    let summary = if summary.trim().is_empty() || summary == name {
                        strings::tool_label(&name).to_owned()
                    } else {
                        summary
                    };
                    match turn
                        .tool_steps
                        .iter_mut()
                        .find(|step| step.call_id == call_id)
                    {
                        Some(step) => {
                            step.summary = summary;
                            step.detail = detail;
                            step.is_error = is_error;
                            step.in_progress = false;
                        }
                        None => turn.tool_steps.push(proposals::ToolTraceItem {
                            call_id,
                            name,
                            summary,
                            detail,
                            is_error,
                            in_progress: false,
                        }),
                    }
                }
            }
            AiEvent::Proposal(proposal) if live && active == Operation::Chat => {
                self.add_proposal(proposal);
            }
            AiEvent::Usage(usage) if active == Operation::Chat => {
                if let Some(turn) = self.turns.last_mut() {
                    let total = turn.usage.get_or_insert_with(TokenUsage::default);
                    total.input_tokens += usage.input_tokens;
                    total.output_tokens += usage.output_tokens;
                }
            }
            AiEvent::FolderProgress {
                current,
                total,
                note_path,
            } if live && active == Operation::Flashcards => {
                self.folder_progress = Some((current, total, note_path));
            }
            AiEvent::FlashcardsChunk { cards, skipped }
                if live && active == Operation::Flashcards =>
            {
                self.push_flashcards(cards);
                self.skipped_cards += skipped;
                if self.folder_progress.is_some() {
                    self.folder_skipped_cards += skipped;
                }
            }
            AiEvent::FolderPartialFailure { note_path, .. }
                if live && active == Operation::Flashcards =>
            {
                self.folder_failures.push(note_path);
            }
            AiEvent::FlashcardsReady(cards) if live && active == Operation::Flashcards => {
                self.proposals.clear();
                self.push_flashcards(cards);
            }
            AiEvent::Finished(result) => self.finish(active, result),
            _ => {}
        }
        None
    }

    fn add_proposal(&mut self, proposal: tools::ToolProposal) {
        if let tools::ToolProposal::Flashcards(cards) = &proposal {
            // Flashcards join the suggestions list, which saves them where settings say.
            let source = VaultPath::new(&cards.source_path).ok();
            if let Some(source) = source {
                self.push_flashcards(
                    cards
                        .cards
                        .iter()
                        .cloned()
                        .map(|card| (source.clone(), card))
                        .collect(),
                );
                self.skipped_cards += cards.skipped;
                return;
            }
        }
        let id = self.take_proposal_id();
        if let Some(turn) = self.turns.last_mut() {
            turn.proposals.push(UiProposal {
                id,
                kind: proposal,
                status: proposals::ProposalStatus::Pending,
                revealed_hints: 0,
                cards_queued: false,
                applying: false,
            });
        }
    }

    fn finish(&mut self, active: Operation, result: Result<(), AiError>) {
        self.active = None;
        self.handle = None;
        let cancelled = std::mem::take(&mut self.cancelling);
        match active {
            Operation::Auth => {
                self.auth_phase = match result {
                    Ok(()) | Err(AiError::Cancelled) if self.account.is_some() => AuthPhase::Ready,
                    Ok(()) | Err(AiError::Cancelled) => AuthPhase::SignedOut,
                    Err(error) => AuthPhase::Failed(error),
                };
            }
            Operation::Inline => {
                self.inline.busy = false;
                self.inline.request_id = None;
                if let Err(error) = &result
                    && *error != AiError::Cancelled
                {
                    self.inline.error = Some(strings::error(error));
                }
                if cancelled {
                    self.inline.streaming_text.clear();
                }
                self.reconnect_on(&result);
            }
            Operation::Chat | Operation::Flashcards => {
                self.reconnect_on(&result);
                if active == Operation::Chat {
                    self.current_step = 0;
                    if let Some(turn) = self.turns.last_mut() {
                        for step in &mut turn.tool_steps {
                            step.in_progress = false;
                        }
                        if let Err(error) = &result
                            && *error != AiError::Cancelled
                        {
                            turn.failed = Some(error.clone());
                        }
                    }
                } else {
                    self.folder_progress = None;
                }
                self.request_phase = match result {
                    Ok(()) if !cancelled => RequestPhase::Completed,
                    Ok(()) | Err(AiError::Cancelled) => RequestPhase::Idle,
                    Err(error) => RequestPhase::Failed(error),
                };
            }
        }
    }

    fn reconnect_on(&mut self, result: &Result<(), AiError>) {
        if let Err(error @ (AiError::InvalidGrant | AiError::Unauthorized)) = result {
            self.auth_phase = AuthPhase::Failed(error.clone());
            self.models.clear();
        }
    }

    /// Every completed, successful turn as user and assistant messages.
    pub fn chat_history(&self) -> Vec<ChatMessage> {
        self.chat_history_windowed(usize::MAX)
    }

    /// The most recent completed turns whose prompts and answers fit in `max_chars`, oldest
    /// first. Each turn keeps its exact user and assistant pair; a turn that does not fit, and
    /// everything before it, is left out.
    pub fn chat_history_windowed(&self, max_chars: usize) -> Vec<ChatMessage> {
        let mut used = 0usize;
        let mut kept: Vec<&ChatTurn> = Vec::new();
        for turn in self
            .turns
            .iter()
            .rev()
            .filter(|turn| turn.completed && turn.failed.is_none())
        {
            let size = turn.prompt.chars().count() + turn.response.chars().count();
            if used.saturating_add(size) > max_chars {
                break;
            }
            used += size;
            kept.push(turn);
        }
        kept.into_iter()
            .rev()
            .flat_map(|turn| {
                [
                    ChatMessage {
                        role: ChatRole::User,
                        content: turn.prompt.clone(),
                    },
                    ChatMessage {
                        role: ChatRole::Assistant,
                        content: turn.response.clone(),
                    },
                ]
            })
            .collect()
    }

    pub fn toggle_flashcard(&mut self, index: usize) -> bool {
        let Some(proposal) = self.proposals.get_mut(index) else {
            return false;
        };
        proposal.selected = !proposal.selected;
        true
    }

    /// The session as it is saved to `.app/local/ai-sessions/`.
    pub fn to_saved_session(
        &self,
        now: u64,
        mode: AiMode,
        pedagogy: AiPedagogy,
        model: &str,
    ) -> sessions::SavedSession {
        sessions::SavedSession {
            id: self.session_id.clone(),
            title: self.session_title.clone(),
            created_at: if self.session_created_at == 0 {
                now
            } else {
                self.session_created_at
            },
            updated_at: now,
            mode,
            pedagogy,
            model: model.to_owned(),
            turns: self
                .turns
                .iter()
                .filter(|turn| turn.completed || !turn.response.is_empty())
                .map(|turn| sessions::SavedTurn {
                    prompt: turn.prompt.clone(),
                    display_prompt: turn.display_prompt.clone(),
                    context_label: turn.context_label.clone(),
                    response: turn.response.clone(),
                    completed: turn.completed,
                    tool_steps: turn
                        .tool_steps
                        .iter()
                        .map(|step| sessions::SavedToolStep {
                            call_id: step.call_id.clone(),
                            name: step.name.clone(),
                            summary: step.summary.clone(),
                            detail: step.detail.clone(),
                            is_error: step.is_error,
                        })
                        .collect(),
                    usage: turn.usage,
                })
                .collect(),
        }
    }

    /// Replaces the chat with a saved session. Proposals are not saved, so none come back.
    pub fn load_saved_session(&mut self, session: sessions::SavedSession) {
        self.session_id = session.id;
        self.session_title = session.title;
        self.session_created_at = session.created_at;
        self.mode = Some(session.mode);
        self.pedagogy = Some(session.pedagogy);
        self.turns = session
            .turns
            .into_iter()
            .map(|turn| ChatTurn {
                prompt: turn.prompt,
                display_prompt: turn.display_prompt,
                context_label: turn.context_label,
                response: turn.response,
                completed: turn.completed,
                tool_steps: turn
                    .tool_steps
                    .into_iter()
                    .map(|step| proposals::ToolTraceItem {
                        call_id: step.call_id,
                        name: step.name,
                        summary: step.summary,
                        detail: step.detail,
                        is_error: step.is_error,
                        in_progress: false,
                    })
                    .collect(),
                usage: turn.usage,
                ..ChatTurn::default()
            })
            .collect();
        self.request_phase = RequestPhase::Idle;
        self.current_step = 0;
        self.auto_scroll = true;
        self.session_dirty = false;
        self.markdown_cache.clear();
    }

    /// Starts an empty session. The caller makes sure nothing is running.
    pub fn reset_session(&mut self) {
        self.session_id.clear();
        self.session_title.clear();
        self.session_created_at = 0;
        self.mode = None;
        self.pedagogy = None;
        self.turns.clear();
        self.context_chips.clear();
        self.composer_popup = mentions::ComposerPopup::None;
        self.request_phase = RequestPhase::Idle;
        self.current_step = 0;
        self.auto_scroll = true;
        self.session_dirty = false;
        self.markdown_cache.clear();
    }
}

fn last_user_message(request: &ChatRequest) -> String {
    request
        .messages
        .iter()
        .rev()
        .find(|message| message.role == ChatRole::User)
        .map(|message| message.content.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod reducer_tests {
    use super::*;

    fn input(prompt: &str) -> RequestInput {
        RequestInput {
            vault_root: PathBuf::new(),
            context: None,
            request: ChatRequest::new("m", "", vec![ChatMessage::user(prompt)]),
        }
    }

    fn completed_turn(ui: &mut AiUi, prompt: &str, answer: &str) {
        assert!(ui.begin(&AiEffect::SendChat(input(prompt))));
        ui.apply(AiEvent::Completed {
            full_text: answer.into(),
        });
        ui.apply(AiEvent::Finished(Ok(())));
    }

    #[test]
    fn the_history_window_keeps_recent_whole_pairs() {
        let mut ui = AiUi::default();
        completed_turn(&mut ui, "one", "1111111111");
        completed_turn(&mut ui, "two", "2222222222");
        completed_turn(&mut ui, "three", "33333");
        let all = ui.chat_history();
        assert_eq!(all.len(), 6);
        let window = ui.chat_history_windowed(26);
        assert_eq!(window.len(), 4);
        assert_eq!(window[0].content, "two");
        assert_eq!(window[1].content, "2222222222");
        assert_eq!(window[3].content, "33333");
        assert!(ui.chat_history_windowed(3).is_empty());
    }

    #[test]
    fn a_failed_turn_keeps_its_error_and_leaves_the_history() {
        let mut ui = AiUi::default();
        assert!(ui.begin(&AiEffect::SendChat(input("q"))));
        ui.apply(AiEvent::Delta("partial".into()));
        ui.apply(AiEvent::Finished(Err(AiError::ServerUnavailable)));
        assert_eq!(ui.turns[0].failed, Some(AiError::ServerUnavailable));
        assert!(ui.chat_history().is_empty());
    }

    #[test]
    fn agent_events_fill_the_trace_proposals_and_usage() {
        let mut ui = AiUi::default();
        let effect = AiEffect::AgentTurn {
            input: input("organize"),
            max_steps: 40,
            snapshot: None,
            action: "chat".into(),
        };
        assert!(ui.begin(&effect));
        assert_eq!(ui.max_steps, core_ai::MAX_AGENT_STEPS);
        ui.apply(AiEvent::StepStarted(1));
        ui.apply(AiEvent::ToolCallStarted {
            call_id: "c1".into(),
            name: "read_note".into(),
        });
        assert!(ui.turns[0].tool_steps[0].in_progress);
        ui.apply(AiEvent::ToolCallFinished {
            call_id: "c1".into(),
            name: "read_note".into(),
            summary: "Note.md".into(),
            detail: None,
            is_error: false,
        });
        ui.apply(AiEvent::Proposal(tools::ToolProposal::QuizQuestion(
            core_ai::QuizQuestionProposal {
                question: "Why?".into(),
                source_paths: vec![],
                hints: vec!["h".into()],
                rubric_points: vec![],
            },
        )));
        ui.apply(AiEvent::Proposal(tools::ToolProposal::Flashcards(
            core_ai::FlashcardsProposal {
                source_path: "Note.md".into(),
                cards: vec![SuggestedFlashcard {
                    kind: core_ai::SuggestedCardKind::SingleLine,
                    question: "Q".into(),
                    answer: "A".into(),
                    markdown: String::new(),
                }],
                skipped: 2,
            },
        )));
        ui.apply(AiEvent::Usage(TokenUsage {
            input_tokens: 10,
            output_tokens: 5,
        }));
        ui.apply(AiEvent::Usage(TokenUsage {
            input_tokens: 1,
            output_tokens: 1,
        }));
        assert_eq!(ui.current_step, 1);
        let turn = &ui.turns[0];
        assert_eq!(turn.tool_steps.len(), 1);
        assert!(!turn.tool_steps[0].in_progress);
        assert_eq!(turn.tool_steps[0].summary, "Note.md");
        assert_eq!(turn.proposals.len(), 1);
        let id = turn.proposals[0].id;
        assert!(ui.proposal(id).is_some());
        assert_eq!(ui.proposals.len(), 1);
        assert_eq!(ui.proposals[0].rendered_markdown, "Q :: A");
        assert_eq!(ui.skipped_cards, 2);
        assert_eq!(
            ui.turns[0].usage,
            Some(TokenUsage {
                input_tokens: 11,
                output_tokens: 6
            })
        );
        ui.apply(AiEvent::Finished(Ok(())));
        assert_eq!(ui.current_step, 0);
    }

    #[test]
    fn cancelled_streams_are_ignored_until_finished() {
        let mut ui = AiUi::default();
        assert!(ui.begin(&AiEffect::SendChat(input("q"))));
        assert!(ui.mark_cancelling());
        assert_eq!(ui.request_phase, RequestPhase::Cancelling);
        ui.apply(AiEvent::Delta("late".into()));
        assert!(ui.turns[0].response.is_empty());
        assert!(!ui.begin(&AiEffect::SignOut), "sign-out waits");
        ui.apply(AiEvent::Finished(Err(AiError::Cancelled)));
        assert_eq!(ui.request_phase, RequestPhase::Idle);
        assert!(ui.turns[0].failed.is_none());
        assert!(ui.begin(&AiEffect::SignOut));
    }

    #[test]
    fn folder_chunks_arrive_incrementally() {
        let mut ui = AiUi::default();
        let card = |q: &str| {
            (
                VaultPath::new("A.md").unwrap(),
                SuggestedFlashcard {
                    kind: core_ai::SuggestedCardKind::SingleLine,
                    question: q.into(),
                    answer: "x".into(),
                    markdown: String::new(),
                },
            )
        };
        let request = RequestInput {
            vault_root: PathBuf::new(),
            context: None,
            request: ChatRequest::default(),
        };
        assert!(ui.begin(&AiEffect::SuggestFlashcards(request)));
        ui.apply(AiEvent::FolderProgress {
            current: 1,
            total: 2,
            note_path: "A.md".into(),
        });
        ui.apply(AiEvent::FlashcardsChunk {
            cards: vec![card("one")],
            skipped: 1,
        });
        ui.apply(AiEvent::FolderPartialFailure {
            note_path: "B.md".into(),
            error: AiError::ServerUnavailable,
        });
        assert_eq!(ui.proposals.len(), 1);
        assert_eq!(ui.folder_progress, Some((1, 2, "A.md".into())));
        assert_eq!(ui.folder_skipped_cards, 1);
        assert_eq!(ui.folder_failures, ["B.md"]);
        ui.apply(AiEvent::Finished(Ok(())));
        assert_eq!(ui.folder_progress, None);
        assert_eq!(ui.request_phase, RequestPhase::Completed);
    }

    #[test]
    fn sessions_round_trip_without_proposals() {
        let mut ui = AiUi::default();
        completed_turn(&mut ui, "<context>x</context>\n\nq", "a");
        ui.label_last_turn("q".into(), Some("Note.md".into()));
        ui.session_id = "s1-abc".into();
        let saved = ui.to_saved_session(5, AiMode::Ask, AiPedagogy::Feynman, "gpt");
        let mut other = AiUi::default();
        other.load_saved_session(saved);
        assert_eq!(other.turns[0].prompt, "<context>x</context>\n\nq");
        assert_eq!(other.turns[0].shown_prompt(), "q");
        assert_eq!(other.pedagogy, Some(AiPedagogy::Feynman));
        assert_eq!(other.chat_history().len(), 2);
    }
}
