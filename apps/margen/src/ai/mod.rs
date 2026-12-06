//! Desktop AI state and worker interface. The shell owns user consent and browser launch.

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the generic callback wait is exercised by the loopback tests"
    )
)]
pub mod loopback;
pub mod redact;
pub mod shell;
pub mod storage;
pub mod strings;
pub mod view;
mod worker;

use std::path::PathBuf;

use core_ai::{
    AiError, ChatMessage, ChatRequest, ChatRole, ModelInfo, NoteContextSummary, QuickAction,
    SuggestedFlashcard,
};
use tokio::sync::oneshot;

pub use shell::AiShell;
pub use worker::spawn_effect;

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

#[derive(Clone, Default)]
pub struct ChatTurn {
    pub prompt: String,
    pub response: String,
    pub completed: bool,
}

#[derive(Clone)]
pub struct FlashcardProposal {
    pub card: SuggestedFlashcard,
    pub selected: bool,
}

/// Snapshot the request and note disclosure metadata at the point where the user confirms.
pub struct RequestInput {
    pub vault_root: PathBuf,
    pub context: Option<NoteContextSummary>,
    pub request: ChatRequest,
}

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
}

pub enum AiEvent {
    CredentialLoaded(Option<AccountInfo>),
    AuthUrlReady(String),
    ExchangingCode,
    AccountConnected(AccountInfo),
    ModelsReady(Vec<ModelInfo>),
    SignedOut,
    Delta(String),
    Completed { full_text: String },
    FlashcardsReady(Vec<SuggestedFlashcard>),
    Finished(Result<(), AiError>),
}

pub struct EffectHandle(oneshot::Sender<()>);

impl EffectHandle {
    pub fn cancel(self) {
        let _ = self.0.send(());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Auth,
    Chat,
    Flashcards,
}

#[derive(Default)]
pub struct AiUi {
    pub auth_phase: AuthPhase,
    pub request_phase: RequestPhase,
    pub account: Option<AccountInfo>,
    pub models: Vec<ModelInfo>,
    pub turns: Vec<ChatTurn>,
    pub proposals: Vec<FlashcardProposal>,
    active: Option<Operation>,
    handle: Option<EffectHandle>,
    cancelling: bool,
}

impl AiUi {
    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    /// Accept a single operation. Call spawn_effect only if this returns true. In particular,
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
            AiEffect::SendChat(input) | AiEffect::RunQuickAction { input, .. } => {
                let prompt = input
                    .request
                    .messages
                    .iter()
                    .rev()
                    .find(|message| message.role == ChatRole::User)
                    .map(|message| message.content.clone())
                    .unwrap_or_default();
                self.turns.push(ChatTurn {
                    prompt,
                    ..ChatTurn::default()
                });
                self.request_phase = RequestPhase::Streaming;
                self.active = Some(Operation::Chat);
                return true;
            }
            AiEffect::SuggestFlashcards(_) => {
                self.proposals.clear();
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

    pub fn cancel(&mut self) -> bool {
        let Some(handle) = self.handle.take() else {
            return false;
        };
        self.cancelling = true;
        handle.cancel();
        if matches!(self.active, Some(Operation::Chat | Operation::Flashcards)) {
            self.request_phase = RequestPhase::Cancelling;
        }
        true
    }

    /// Reduces worker events. Only returns a URL when the current browser flow should open it.
    /// The caller must deliver events in order, including Finished after thread-start failures.
    pub fn apply(&mut self, event: AiEvent) -> Option<String> {
        let active = self.active?;
        match event {
            AiEvent::AuthUrlReady(url) if active == Operation::Auth && !self.cancelling => {
                self.auth_phase = AuthPhase::WaitingForBrowser;
                return Some(url);
            }
            AiEvent::ExchangingCode if active == Operation::Auth && !self.cancelling => {
                self.auth_phase = AuthPhase::Connecting;
            }
            AiEvent::CredentialLoaded(account) if active == Operation::Auth => {
                self.account = account;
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
                self.request_phase = RequestPhase::Idle;
            }
            AiEvent::Delta(delta) if active == Operation::Chat && !self.cancelling => {
                if let Some(turn) = self.turns.last_mut() {
                    turn.response.push_str(&delta);
                }
            }
            AiEvent::Completed { full_text } if active == Operation::Chat && !self.cancelling => {
                if let Some(turn) = self.turns.last_mut() {
                    turn.response = full_text;
                    turn.completed = true;
                }
            }
            AiEvent::FlashcardsReady(cards)
                if active == Operation::Flashcards && !self.cancelling =>
            {
                self.proposals = cards
                    .into_iter()
                    .map(|card| FlashcardProposal {
                        card,
                        selected: true,
                    })
                    .collect();
            }
            AiEvent::Finished(result) => {
                self.active = None;
                self.handle = None;
                let cancelled = std::mem::take(&mut self.cancelling);
                match active {
                    Operation::Auth => {
                        self.auth_phase = match result {
                            Ok(()) | Err(AiError::Cancelled) if self.account.is_some() => {
                                AuthPhase::Ready
                            }
                            Ok(()) | Err(AiError::Cancelled) => AuthPhase::SignedOut,
                            Err(error) => AuthPhase::Failed(error),
                        };
                    }
                    Operation::Chat | Operation::Flashcards => {
                        if matches!(result, Err(AiError::InvalidGrant | AiError::Unauthorized)) {
                            self.auth_phase =
                                AuthPhase::Failed(result.as_ref().unwrap_err().clone());
                            self.models.clear();
                        }
                        self.request_phase = match result {
                            Ok(()) if !cancelled => RequestPhase::Completed,
                            Ok(()) | Err(AiError::Cancelled) => RequestPhase::Idle,
                            Err(error) => RequestPhase::Failed(error),
                        };
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub fn chat_history(&self) -> Vec<ChatMessage> {
        self.turns
            .iter()
            .filter(|turn| turn.completed)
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
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ui_tests;
