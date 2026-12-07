//! The native AI worker.
//!
//! [`AiWorker`] owns one long-lived thread with one current-thread Tokio runtime and one pooled
//! HTTP client, so TLS sessions and HTTP/2 connections are reused across requests. Commands run
//! one at a time in the order they were sent; every command except [`WorkerCommand::Cancel`]
//! ends with exactly one [`WorkerEvent::Finished`] carrying its `request_id`.
//!
//! [`spawn_effect`] is the previous one-thread-per-request interface, kept until the panel
//! switches to [`AiWorker`].
#![cfg_attr(
    not(test),
    allow(dead_code, reason = "the panel switches to AiWorker in Wave 2")
)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_ai::http::HttpClient;
use core_ai::oauth::{
    OAuthConfig, OAuthEntropy, PLAN_SCOPE, exchange_code, refresh_token, start_auth,
};
use core_ai::reqwest_http::ReqwestHttp;
use core_ai::{
    AgentEvent, AiClient, AiError, AuditEntry, AuthedClient, ChatRequest, ChatRole, ModelInfo,
    NoteContextSummary, OLLAMA_DEFAULT_BASE, ProviderAuth, StreamEvent, SuggestedFlashcard,
    TokenUsage, ToolCall, ToolExecutor, ToolResult, flashcards_request_dedup,
    parse_flashcards_resilient, run_agent_turn, stream_with_auth,
};
use core_config::{AiCredential, Language};
use core_vault::VaultPath;
use tokio::sync::{Notify, mpsc};

use super::AccountInfo;
use super::folder::FolderRequest;
use super::loopback::{LoopbackError, LoopbackServer};
use super::redact::redacted;
use super::storage::{
    append_audit_entry, clear_oauth_tokens, delete_credential, load_credential,
    load_or_create_host_id, save_api_key, save_credential,
};
use super::tools::{ToolProposal, ToolTraceEntry, VaultSnapshot, VaultToolExecutor};

pub use legacy::spawn_effect;

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const REFRESH_LEEWAY_SECS: u64 = 300;
const MAX_RATE_LIMIT_RETRIES: u8 = 2;
const DEFAULT_RETRY_AFTER_SECS: u64 = 2;
const MAX_RETRY_AFTER_SECS: u64 = 15;
const AUDIT_ERROR: &str = "Could not append to the local AI audit log";

// ---------------------------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------------------------

/// The provider from `[ai]` settings: `chatgpt`, `openai` or `ollama`, and an optional base URL.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderSettings {
    pub provider: String,
    pub base_url: String,
}

/// A chat, agent or flashcard request, snapshotted when the user confirms it.
pub struct AgentRequestInput {
    pub vault_root: PathBuf,
    /// Disclosure metadata of the attached note, also used for the audit log.
    pub context: Option<NoteContextSummary>,
    pub request: ChatRequest,
    /// Model requests the agent may make; clamped to `1..=16`.
    pub max_steps: u8,
    /// Read-only vault data for agent tools. Without it the turn runs without tools.
    pub snapshot: Option<VaultSnapshot>,
    /// Audit action label, such as `chat`, `summarize` or `suggest-flashcards`.
    pub action: String,
}

pub enum WorkerCommand {
    LoadCredential,
    /// Stores a trimmed API key, or removes it when `None` or blank.
    SaveApiKey {
        api_key: Option<String>,
    },
    StartOAuth {
        lang_es: bool,
    },
    RefreshAndFetchModels {
        provider: ProviderSettings,
    },
    /// Cancels everything sent before it, then removes the ChatGPT tokens (and the API key when
    /// `clear_api_key`). Never dropped while another request is running.
    SignOut {
        clear_api_key: bool,
    },
    /// A plain streamed answer; tools in the request are ignored.
    RunChat {
        provider: ProviderSettings,
        input: AgentRequestInput,
    },
    /// A multi-step agent turn with vault tools and reviewable proposals.
    RunAgentTurn {
        provider: ProviderSettings,
        input: AgentRequestInput,
    },
    SuggestFlashcards {
        provider: ProviderSettings,
        input: AgentRequestInput,
        existing_cards: Vec<String>,
    },
    SuggestFolderFlashcards {
        provider: ProviderSettings,
        request: FolderRequest,
        /// Existing cards keyed by vault-relative note path.
        existing_by_note: BTreeMap<String, Vec<String>>,
    },
    /// Cancels a running or queued request. Emits no event of its own.
    Cancel {
        request_id: u64,
    },
}

pub enum WorkerEvent {
    CredentialLoaded {
        account: Option<AccountInfo>,
        has_api_key: bool,
    },
    ApiKeySaved {
        has_api_key: bool,
    },
    AuthUrlReady(String),
    ExchangingCode,
    AccountConnected(AccountInfo),
    ModelsReady(Vec<ModelInfo>),
    SignedOut,
    StepStarted {
        request_id: u64,
        step: u8,
    },
    Delta {
        request_id: u64,
        text: String,
    },
    ReasoningDelta {
        request_id: u64,
        text: String,
    },
    ToolCallStarted {
        request_id: u64,
        call_id: String,
        name: String,
    },
    ToolCallFinished {
        request_id: u64,
        call_id: String,
        name: String,
        summary: String,
        detail: Option<String>,
        is_error: bool,
    },
    Proposal {
        request_id: u64,
        proposal: ToolProposal,
    },
    Usage {
        request_id: u64,
        usage: TokenUsage,
    },
    Completed {
        request_id: u64,
        full_text: String,
    },
    /// Sent before each note of a folder request; `current` starts at 1.
    FolderProgress {
        request_id: u64,
        current: usize,
        total: usize,
        note_path: String,
    },
    /// Valid, de-duplicated cards of one note. `skipped` counts invalid cards.
    FlashcardsChunk {
        request_id: u64,
        cards: Vec<(VaultPath, SuggestedFlashcard)>,
        skipped: usize,
    },
    /// One note of a folder request failed; the remaining notes still run.
    FolderPartialFailure {
        request_id: u64,
        note_path: String,
        error: AiError,
    },
    Finished {
        request_id: u64,
        result: Result<(), AiError>,
    },
}

/// A cancellation flag that wakes a waiting request.
#[derive(Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancelToken {
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    /// The shared flag, for code that polls instead of awaiting.
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub async fn cancelled(&self) {
        loop {
            let mut notified = pin!(self.notify.notified());
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// One command with its ID and cancellation token, as sent to the worker thread.
pub struct WorkerJob {
    pub request_id: u64,
    pub command: WorkerCommand,
    cancel: CancelToken,
}

type Pending = Arc<Mutex<HashMap<u64, CancelToken>>>;

/// The persistent worker. Dropping it cancels every request and stops the thread once the
/// current request has unwound.
pub struct AiWorker {
    sender: mpsc::UnboundedSender<WorkerJob>,
    next_id: AtomicU64,
    pending: Pending,
}

impl AiWorker {
    /// Starts the worker with the desktop HTTP client. `emit` runs on the worker thread: post
    /// or queue events to the UI thread and preserve their order.
    pub fn spawn(
        credential_path: PathBuf,
        emit: impl FnMut(WorkerEvent) + Send + 'static,
    ) -> Result<Self, AiError> {
        Self::spawn_with(
            ReqwestHttp::new()?,
            OAuthConfig::default(),
            credential_path,
            emit,
        )
    }

    /// Starts the worker with any transport, such as a scripted one in tests.
    pub fn spawn_with<H: HttpClient + Send + 'static>(
        http: H,
        oauth: OAuthConfig,
        credential_path: PathBuf,
        emit: impl FnMut(WorkerEvent) + Send + 'static,
    ) -> Result<Self, AiError> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let pending: Pending = Arc::default();
        let engine = Engine {
            http,
            oauth,
            credential_path,
            pending: Arc::clone(&pending),
        };
        std::thread::Builder::new()
            .name("margen-ai-worker".into())
            .spawn(move || {
                let mut emit = emit;
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime.block_on(engine.run(receiver, &mut emit)),
                    Err(_) => {
                        let mut receiver = receiver;
                        while let Some(job) = receiver.blocking_recv() {
                            if !matches!(job.command, WorkerCommand::Cancel { .. }) {
                                emit(WorkerEvent::Finished {
                                    request_id: job.request_id,
                                    result: Err(AiError::InvalidState(
                                        "could not start the AI runtime".into(),
                                    )),
                                });
                            }
                        }
                    }
                }
            })
            .map_err(|_| AiError::InvalidState("could not start the AI worker".into()))?;
        Ok(Self {
            sender,
            next_id: AtomicU64::new(0),
            pending,
        })
    }

    /// Queues a command and returns its request ID. `SignOut` first cancels every running and
    /// queued request, so no earlier request can write credentials after it.
    pub fn send(&self, command: WorkerCommand) -> Result<u64, AiError> {
        let request_id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        match &command {
            WorkerCommand::Cancel { request_id } => self.cancel(*request_id),
            WorkerCommand::SignOut { .. } => self.cancel_all(),
            _ => {}
        }
        let cancel = CancelToken::default();
        if !matches!(command, WorkerCommand::Cancel { .. }) {
            lock(&self.pending).insert(request_id, cancel.clone());
        }
        self.sender
            .send(WorkerJob {
                request_id,
                command,
                cancel,
            })
            .map_err(|_| {
                lock(&self.pending).remove(&request_id);
                AiError::InvalidState("the AI worker has stopped".into())
            })?;
        Ok(request_id)
    }

    /// Cancels a running or queued request at once. It still ends with `Finished`.
    pub fn cancel(&self, request_id: u64) {
        if let Some(token) = lock(&self.pending).get(&request_id) {
            token.cancel();
        }
    }

    pub fn cancel_all(&self) {
        for token in lock(&self.pending).values() {
            token.cancel();
        }
    }

    pub fn is_pending(&self, request_id: u64) -> bool {
        lock(&self.pending).contains_key(&request_id)
    }
}

impl Drop for AiWorker {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------------------------
// Worker thread
// ---------------------------------------------------------------------------------------------

struct Engine<H> {
    http: H,
    oauth: OAuthConfig,
    credential_path: PathBuf,
    pending: Pending,
}

/// The event sink of one request.
struct Out<'a> {
    emit: RefCell<&'a mut dyn FnMut(WorkerEvent)>,
    request_id: u64,
    /// Whether the current attempt already showed output, which rules out a silent retry.
    partial: Cell<bool>,
}

impl Out<'_> {
    fn send(&self, event: WorkerEvent) {
        let mut emit = self.emit.borrow_mut();
        (&mut **emit)(event);
    }
}

#[derive(Default)]
struct Retry {
    refreshed: bool,
    rate_limited: u8,
}

impl<H: HttpClient> Engine<H> {
    async fn run(
        self,
        mut receiver: mpsc::UnboundedReceiver<WorkerJob>,
        emit: &mut (dyn FnMut(WorkerEvent) + Send),
    ) {
        let mut queue = VecDeque::new();
        let mut open = true;
        loop {
            let job = match queue.pop_front() {
                Some(job) => job,
                None if open => match receiver.recv().await {
                    Some(job) => job,
                    None => break,
                },
                None => break,
            };
            let WorkerJob {
                request_id,
                command,
                cancel,
            } = job;
            if let WorkerCommand::Cancel { request_id } = command {
                self.cancel(request_id);
                continue;
            }
            let runs_when_cancelled = matches!(command, WorkerCommand::SignOut { .. });
            let result = if cancel.is_cancelled() && !runs_when_cancelled {
                Err(AiError::Cancelled)
            } else {
                let sink: &mut dyn FnMut(WorkerEvent) = &mut *emit;
                let out = Out {
                    emit: RefCell::new(sink),
                    request_id,
                    partial: Cell::new(false),
                };
                let mut running = pin!(self.execute(command, &cancel, &out));
                loop {
                    tokio::select! {
                        biased;
                        result = &mut running => break result,
                        incoming = receiver.recv(), if open => match incoming {
                            Some(next) => match next.command {
                                WorkerCommand::Cancel { request_id } => self.cancel(request_id),
                                // Normally already cancelled by `AiWorker::send`.
                                WorkerCommand::SignOut { .. } => {
                                    cancel.cancel();
                                    queue.iter().for_each(|job: &WorkerJob| job.cancel.cancel());
                                    queue.push_back(next);
                                }
                                _ => queue.push_back(next),
                            },
                            None => {
                                open = false;
                                cancel.cancel();
                            }
                        },
                    }
                }
            };
            lock(&self.pending).remove(&request_id);
            emit(WorkerEvent::Finished { request_id, result });
        }
    }

    fn cancel(&self, request_id: u64) {
        if let Some(token) = lock(&self.pending).get(&request_id) {
            token.cancel();
        }
    }

    async fn execute(
        &self,
        command: WorkerCommand,
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<(), AiError> {
        match command {
            WorkerCommand::LoadCredential => {
                let credential = self.load()?;
                out.send(WorkerEvent::CredentialLoaded {
                    account: credential
                        .as_ref()
                        .filter(|value| value.is_connected())
                        .map(account),
                    has_api_key: credential.as_ref().is_some_and(AiCredential::has_api_key),
                });
                Ok(())
            }
            WorkerCommand::SaveApiKey { api_key } => {
                let credential =
                    save_api_key(&self.credential_path, api_key).map_err(AiError::InvalidState)?;
                out.send(WorkerEvent::ApiKeySaved {
                    has_api_key: credential.has_api_key(),
                });
                Ok(())
            }
            WorkerCommand::StartOAuth { lang_es } => self.start_oauth(lang_es, cancel, out).await,
            WorkerCommand::RefreshAndFetchModels { provider } => {
                let mut auth = self.resolve_auth(&provider).await?;
                let models = self.models(&mut auth, cancel).await?;
                out.send(WorkerEvent::ModelsReady(models));
                Ok(())
            }
            WorkerCommand::SignOut { clear_api_key } => {
                let cleared = if clear_api_key {
                    delete_credential(&self.credential_path)
                } else {
                    clear_oauth_tokens(&self.credential_path)
                };
                cleared.map_err(AiError::InvalidState)?;
                out.send(WorkerEvent::SignedOut);
                Ok(())
            }
            WorkerCommand::RunChat {
                provider,
                mut input,
            } => {
                input.request.tools.clear();
                input.snapshot = None;
                self.agent_turn(&provider, input, cancel, out).await
            }
            WorkerCommand::RunAgentTurn { provider, input } => {
                self.agent_turn(&provider, input, cancel, out).await
            }
            WorkerCommand::SuggestFlashcards {
                provider,
                input,
                existing_cards,
            } => {
                self.note_flashcards(&provider, input, &existing_cards, cancel, out)
                    .await
            }
            WorkerCommand::SuggestFolderFlashcards {
                provider,
                request,
                existing_by_note,
            } => {
                self.folder_flashcards(&provider, &request, &existing_by_note, cancel, out)
                    .await
            }
            WorkerCommand::Cancel { .. } => Ok(()),
        }
    }

    fn load(&self) -> Result<Option<AiCredential>, AiError> {
        load_credential(&self.credential_path).map_err(AiError::InvalidState)
    }

    // -- Authentication ------------------------------------------------------------------------

    async fn resolve_auth(&self, provider: &ProviderSettings) -> Result<ProviderAuth, AiError> {
        let base_url = provider.base_url.trim();
        match provider.provider.trim() {
            "openai" => {
                let api_key = self
                    .load()?
                    .and_then(|credential| credential.api_key)
                    .map(|key| key.trim().to_owned())
                    .filter(|key| !key.is_empty())
                    .ok_or(AiError::Unauthorized)?;
                Ok(ProviderAuth::OpenAiApiKey {
                    api_key,
                    base_url: (!base_url.is_empty()).then(|| base_url.to_owned()),
                })
            }
            "ollama" => Ok(ProviderAuth::Ollama {
                base_url: if base_url.is_empty() {
                    OLLAMA_DEFAULT_BASE.to_owned()
                } else {
                    base_url.to_owned()
                },
            }),
            "chatgpt" | "" => {
                let mut credential = self.load()?.ok_or(AiError::Unauthorized)?;
                self.ensure_fresh(&mut credential).await?;
                if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
                    return Err(AiError::Unauthorized);
                }
                Ok(ProviderAuth::ChatGptOAuth(credential))
            }
            _ => Err(AiError::InvalidState("unknown AI provider".into())),
        }
    }

    /// Refreshes a token that expires within the leeway. Not cancellable: the issuer may revoke
    /// the old refresh token, so the rotated one must reach disk.
    async fn ensure_fresh(&self, credential: &mut AiCredential) -> Result<(), AiError> {
        if !credential.is_connected() {
            return Err(AiError::Unauthorized);
        }
        let now = unix_now();
        if !credential.is_expired(now, REFRESH_LEEWAY_SECS) {
            return Ok(());
        }
        if credential.refresh_token.is_none() {
            return if credential.is_expired(now, 0) {
                Err(AiError::Unauthorized)
            } else {
                Ok(())
            };
        }
        self.force_refresh(credential).await
    }

    async fn force_refresh(&self, credential: &mut AiCredential) -> Result<(), AiError> {
        refresh_token(&self.http, &self.oauth, credential, unix_now()).await?;
        save_credential(&self.credential_path, credential).map_err(AiError::InvalidState)
    }

    /// Decides whether a failed attempt may be retried: one forced refresh after a 401 with
    /// ChatGPT sign-in, and up to two waits after a 429. Never retries once output was shown.
    async fn recover(
        &self,
        retry: &mut Retry,
        error: AiError,
        auth: &mut ProviderAuth,
        partial_output: bool,
        cancel: &CancelToken,
    ) -> Result<(), AiError> {
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        if partial_output {
            return Err(error);
        }
        match error {
            AiError::Unauthorized if !retry.refreshed => match auth {
                ProviderAuth::ChatGptOAuth(credential) if credential.refresh_token.is_some() => {
                    retry.refreshed = true;
                    self.force_refresh(credential).await
                }
                _ => Err(AiError::Unauthorized),
            },
            AiError::RateLimited { retry_after_secs }
                if retry.rate_limited < MAX_RATE_LIMIT_RETRIES =>
            {
                retry.rate_limited += 1;
                let secs = retry_after_secs
                    .unwrap_or(DEFAULT_RETRY_AFTER_SECS)
                    .clamp(1, MAX_RETRY_AFTER_SECS);
                cancellable(cancel, async {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    Ok(())
                })
                .await
            }
            error => Err(error),
        }
    }

    async fn start_oauth(
        &self,
        lang_es: bool,
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<(), AiError> {
        let path = &self.credential_path;
        let saved = self.load()?;
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let host_id =
            load_or_create_host_id(path, saved.as_ref()).map_err(AiError::InvalidState)?;
        let loopback = LoopbackServer::bind().await.map_err(loopback_error)?;
        let pending = start_auth(
            &self.oauth,
            &host_id,
            saved
                .as_ref()
                .and_then(|value| value.issued_client_id.as_deref()),
            &loopback.redirect_uri(),
            OAuthEntropy::random()?,
        )?;
        out.send(WorkerEvent::AuthUrlReady(pending.authorization_url.clone()));
        let callback = cancellable(cancel, async {
            loopback
                .wait_for_state(Some(&pending.state), CALLBACK_TIMEOUT, lang_es)
                .await
                .map_err(loopback_error)
        })
        .await?;
        out.send(WorkerEvent::ExchangingCode);
        let mut credential = cancellable(
            cancel,
            exchange_code(&self.http, &self.oauth, pending, callback, unix_now()),
        )
        .await?;
        // Signing in to ChatGPT keeps a stored API key.
        credential.api_key = saved.and_then(|saved| saved.api_key);
        save_credential(path, &credential).map_err(AiError::InvalidState)?;
        out.send(WorkerEvent::AccountConnected(account(&credential)));
        if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
            return Err(AiError::Unauthorized);
        }
        let mut auth = ProviderAuth::ChatGptOAuth(credential);
        let models = self.models(&mut auth, cancel).await?;
        out.send(WorkerEvent::ModelsReady(models));
        Ok(())
    }

    // -- Requests ------------------------------------------------------------------------------

    async fn models(
        &self,
        auth: &mut ProviderAuth,
        cancel: &CancelToken,
    ) -> Result<Vec<ModelInfo>, AiError> {
        let mut retry = Retry::default();
        loop {
            let result =
                cancellable(cancel, AuthedClient::new(&self.http, &*auth).fetch_models()).await;
            match result {
                Ok(models) => return Ok(models),
                Err(error) => self.recover(&mut retry, error, auth, false, cancel).await?,
            }
        }
    }

    /// Streams a structured response without showing deltas and returns its full text.
    async fn complete_text(
        &self,
        auth: &mut ProviderAuth,
        request: &ChatRequest,
        audit: &AuditTarget<'_>,
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<String, AiError> {
        let mut retry = Retry::default();
        loop {
            audit.provider_request(auth, &request.model, audit.char_count)?;
            let mut text = None;
            let result = cancellable(
                cancel,
                stream_with_auth(&self.http, &*auth, request, &mut |event| {
                    match event {
                        StreamEvent::Completed { full_text } => text = Some(full_text),
                        StreamEvent::Usage(usage) => out.send(WorkerEvent::Usage {
                            request_id: out.request_id,
                            usage,
                        }),
                        _ => {}
                    }
                    if cancel.is_cancelled() {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                }),
            )
            .await;
            match result {
                Ok(()) if cancel.is_cancelled() => return Err(AiError::Cancelled),
                Ok(()) => {
                    return text
                        .ok_or_else(|| AiError::Parse("missing completed AI response".into()));
                }
                Err(error) => self.recover(&mut retry, error, auth, false, cancel).await?,
            }
        }
    }

    async fn agent_turn(
        &self,
        provider: &ProviderSettings,
        input: AgentRequestInput,
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<(), AiError> {
        let AgentRequestInput {
            vault_root,
            context,
            mut request,
            max_steps,
            snapshot,
            action,
        } = input;
        let mut auth = self.resolve_auth(provider).await?;
        if snapshot.is_none() {
            request.tools.clear();
        }
        let max_steps = if request.tools.is_empty() {
            1
        } else {
            max_steps
        };
        let audit = AuditTarget {
            root: &vault_root,
            action: action_label(&action, "chat"),
            note_path: context.as_ref().map(|context| context.path.as_str()),
            char_count: context.as_ref().map_or(0, |context| context.char_count),
        };
        let state = TurnState::default();
        let mut executor = TurnExecutor {
            tools: snapshot.map(|snapshot| VaultToolExecutor::new(snapshot, cancel.flag())),
            cancel,
            out,
            state: &state,
            audit: &audit,
            provider: auth.provider_id(),
            model: &request.model,
            secrets: Vec::new(),
        };
        let mut retry = Retry::default();
        loop {
            out.partial.set(false);
            state.tool_chars.set(0);
            executor.secrets = owned_secrets(&auth);
            let result = {
                let client = AuthedClient::new(&self.http, &auth);
                let mut on_event = |event: AgentEvent| -> ControlFlow<()> {
                    let request_id = out.request_id;
                    match event {
                        AgentEvent::StepStarted { step } => {
                            let chars = if step == 1 {
                                audit.char_count
                            } else {
                                state.tool_chars.take()
                            };
                            if audit
                                .provider_request(&auth, &request.model, chars)
                                .is_err()
                            {
                                state.audit_failed.set(true);
                                return ControlFlow::Break(());
                            }
                            out.send(WorkerEvent::StepStarted { request_id, step });
                        }
                        AgentEvent::TextDelta(text) => {
                            out.partial.set(true);
                            out.send(WorkerEvent::Delta { request_id, text });
                        }
                        AgentEvent::ReasoningDelta(text) => {
                            out.partial.set(true);
                            out.send(WorkerEvent::ReasoningDelta { request_id, text });
                        }
                        AgentEvent::ToolCallStarted { call_id, name } => {
                            out.partial.set(true);
                            out.send(WorkerEvent::ToolCallStarted {
                                request_id,
                                call_id,
                                name,
                            });
                        }
                        AgentEvent::ToolCallFinished { call, result } => {
                            // The executor already reported calls that left a trace.
                            if !state.traced.borrow().contains(&call.call_id) {
                                out.send(WorkerEvent::ToolCallFinished {
                                    request_id,
                                    summary: call.name.clone(),
                                    call_id: call.call_id,
                                    name: call.name,
                                    detail: None,
                                    is_error: result.is_error,
                                });
                            }
                        }
                        AgentEvent::Usage(usage) => {
                            out.send(WorkerEvent::Usage { request_id, usage });
                        }
                        AgentEvent::Completed { full_text } => {
                            out.send(WorkerEvent::Completed {
                                request_id,
                                full_text,
                            });
                        }
                    }
                    if cancel.is_cancelled() {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                };
                cancellable(
                    cancel,
                    run_agent_turn(
                        &client,
                        request.clone(),
                        &mut executor,
                        max_steps,
                        &mut on_event,
                    ),
                )
                .await
            };
            if state.audit_failed.get() {
                return Err(AiError::InvalidState(AUDIT_ERROR.into()));
            }
            match result {
                Ok(_) => return Ok(()),
                Err(error) => {
                    let partial = out.partial.get();
                    self.recover(&mut retry, error, &mut auth, partial, cancel)
                        .await?;
                }
            }
        }
    }

    async fn note_flashcards(
        &self,
        provider: &ProviderSettings,
        input: AgentRequestInput,
        existing_cards: &[String],
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<(), AiError> {
        let source = input
            .context
            .as_ref()
            .and_then(|context| VaultPath::new(&context.path).ok())
            .ok_or_else(|| AiError::InvalidState("flashcards need a source note".into()))?;
        let mut auth = self.resolve_auth(provider).await?;
        let request = with_existing_cards(input.request, existing_cards);
        let audit = AuditTarget {
            root: &input.vault_root,
            action: action_label(&input.action, "suggest-flashcards"),
            note_path: Some(source.as_str()),
            char_count: input
                .context
                .as_ref()
                .map_or(0, |context| context.char_count),
        };
        let text = self
            .complete_text(&mut auth, &request, &audit, cancel, out)
            .await?;
        let (cards, skipped) = parse_flashcards_resilient(&text)?;
        let mut seen = card_keys(existing_cards);
        out.send(WorkerEvent::FlashcardsChunk {
            request_id: out.request_id,
            cards: fresh_cards(cards, &mut seen)
                .map(|card| (source.clone(), card))
                .collect(),
            skipped,
        });
        Ok(())
    }

    async fn folder_flashcards(
        &self,
        provider: &ProviderSettings,
        request: &FolderRequest,
        existing_by_note: &BTreeMap<String, Vec<String>>,
        cancel: &CancelToken,
        out: &Out<'_>,
    ) -> Result<(), AiError> {
        let mut auth = self.resolve_auth(provider).await?;
        // Batches of one note are adjacent; group them so progress counts notes.
        let mut notes: Vec<(VaultPath, Vec<String>)> = Vec::new();
        for (source, chunk) in request.batches() {
            match notes.last_mut() {
                Some((path, chunks)) if path.as_str() == source.as_str() => chunks.push(chunk),
                _ => notes.push((source.clone(), vec![chunk])),
            }
        }
        let total = notes.len();
        let mut succeeded = 0;
        let mut last_error = None;
        for (index, (source, chunks)) in notes.into_iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(AiError::Cancelled);
            }
            let note_path = source.as_str().to_owned();
            out.send(WorkerEvent::FolderProgress {
                request_id: out.request_id,
                current: index + 1,
                total,
                note_path: note_path.clone(),
            });
            let existing = existing_by_note
                .get(&note_path)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut seen = card_keys(existing);
            let mut cards = Vec::new();
            let mut skipped = 0;
            let mut failure = None;
            for chunk in &chunks {
                let chat = flashcards_request_dedup(
                    &request.model,
                    chunk,
                    request.language,
                    &request.instructions,
                    existing,
                );
                let audit = AuditTarget {
                    root: &request.vault_root,
                    action: "suggest-folder-flashcards",
                    note_path: Some(note_path.as_str()),
                    char_count: chunk.chars().count(),
                };
                let parsed = match self
                    .complete_text(&mut auth, &chat, &audit, cancel, out)
                    .await
                {
                    Ok(text) => parse_flashcards_resilient(&text),
                    Err(error) => Err(error),
                };
                match parsed {
                    Ok((chunk_cards, chunk_skipped)) => {
                        skipped += chunk_skipped;
                        cards.extend(
                            fresh_cards(chunk_cards, &mut seen).map(|card| (source.clone(), card)),
                        );
                    }
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
            match failure {
                None => {
                    succeeded += 1;
                    out.send(WorkerEvent::FlashcardsChunk {
                        request_id: out.request_id,
                        cards,
                        skipped,
                    });
                }
                Some(error) if is_fatal(&error) => return Err(error),
                Some(error) => {
                    // Keep the cards of the chunks that did succeed.
                    if !cards.is_empty() {
                        out.send(WorkerEvent::FlashcardsChunk {
                            request_id: out.request_id,
                            cards,
                            skipped,
                        });
                    }
                    out.send(WorkerEvent::FolderPartialFailure {
                        request_id: out.request_id,
                        note_path,
                        error: error.clone(),
                    });
                    last_error = Some(error);
                }
            }
        }
        match last_error {
            Some(error) if succeeded == 0 => Err(error),
            _ => Ok(()),
        }
    }
}

/// Errors that stop a whole folder request instead of skipping one note.
fn is_fatal(error: &AiError) -> bool {
    matches!(
        error,
        AiError::Cancelled | AiError::Unauthorized | AiError::InvalidGrant
    )
}

fn action_label<'a>(action: &'a str, fallback: &'a str) -> &'a str {
    let action = action.trim();
    if action.is_empty() { fallback } else { action }
}

fn owned_secrets(auth: &ProviderAuth) -> Vec<String> {
    auth.secrets().into_iter().map(str::to_owned).collect()
}

/// Inserts the existing-card list of [`flashcards_request_dedup`] into a prepared flashcard
/// request, before the user's study instructions.
fn with_existing_cards(mut request: ChatRequest, existing_cards: &[String]) -> ChatRequest {
    let listed = flashcards_request_dedup(String::new(), "", Language::Auto, "", existing_cards);
    // With no context and no instructions the messages are [task, existing list].
    if listed.messages.len() < 2 {
        return request;
    }
    let Some(list) = listed.messages.into_iter().last() else {
        return request;
    };
    let at = request
        .messages
        .iter()
        .position(|message| {
            message.role == ChatRole::User && message.content.starts_with("Study instructions:")
        })
        .unwrap_or(request.messages.len());
    request.messages.insert(at, list);
    request
}

fn card_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn card_keys(existing: &[String]) -> HashSet<String> {
    existing
        .iter()
        .map(|card| card_key(card))
        .filter(|key| !key.is_empty())
        .collect()
}

/// Drops cards that repeat an existing card or an earlier suggestion.
fn fresh_cards<'a>(
    cards: Vec<SuggestedFlashcard>,
    seen: &'a mut HashSet<String>,
) -> impl Iterator<Item = SuggestedFlashcard> + 'a {
    cards
        .into_iter()
        .filter(move |card| seen.insert(card_key(&card.markdown)))
}

// -- Audit -------------------------------------------------------------------------------------

/// Metadata for the local audit log. Never holds note text, prompts or secrets.
struct AuditTarget<'a> {
    root: &'a Path,
    action: &'a str,
    note_path: Option<&'a str>,
    char_count: usize,
}

impl AuditTarget<'_> {
    fn provider_request(
        &self,
        auth: &ProviderAuth,
        model: &str,
        char_count: usize,
    ) -> Result<(), AiError> {
        let secrets = auth.secrets();
        self.append(
            auth.provider_id(),
            model,
            self.note_path,
            char_count,
            None,
            &secrets,
        )
    }

    fn append(
        &self,
        provider: &str,
        model: &str,
        note_path: Option<&str>,
        char_count: usize,
        tool_name: Option<&str>,
        secrets: &[&str],
    ) -> Result<(), AiError> {
        append_audit_entry(
            self.root,
            &AuditEntry {
                timestamp_unix: unix_now(),
                provider: provider.into(),
                model: redacted(model, secrets),
                action: self.action.into(),
                note_path: note_path.map(|path| redacted(path, secrets)),
                char_count,
                tool_name: tool_name.map(|name| redacted(name, secrets)),
            },
        )
        .map_err(|_| AiError::InvalidState(AUDIT_ERROR.into()))
    }
}

#[derive(Default)]
struct TurnState {
    audit_failed: Cell<bool>,
    /// Tool calls the executor already reported with a trace.
    traced: RefCell<HashSet<String>>,
    /// Characters of tool output sent with the next model request.
    tool_chars: Cell<usize>,
}

/// Runs vault tools, audits each call and forwards traces and proposals as they happen.
struct TurnExecutor<'a, 'o> {
    tools: Option<VaultToolExecutor>,
    cancel: &'a CancelToken,
    out: &'a Out<'o>,
    state: &'a TurnState,
    audit: &'a AuditTarget<'a>,
    provider: &'static str,
    model: &'a str,
    secrets: Vec<String>,
}

impl TurnExecutor<'_, '_> {
    fn report(&self, trace: ToolTraceEntry) {
        let secrets: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        let audit = AuditTarget {
            root: self.audit.root,
            action: "tool-call",
            note_path: trace.note_path.as_deref(),
            char_count: trace.char_count,
        };
        if audit
            .append(
                self.provider,
                self.model,
                audit.note_path,
                audit.char_count,
                Some(trace.name.as_str()),
                &secrets,
            )
            .is_err()
        {
            self.state.audit_failed.set(true);
        }
        self.state
            .tool_chars
            .set(self.state.tool_chars.get() + trace.char_count);
        self.state.traced.borrow_mut().insert(trace.call_id.clone());
        self.out.send(WorkerEvent::ToolCallFinished {
            request_id: self.out.request_id,
            call_id: trace.call_id,
            name: trace.name,
            summary: trace.summary,
            detail: trace.detail,
            is_error: trace.is_error,
        });
    }
}

impl ToolExecutor for TurnExecutor<'_, '_> {
    async fn execute(&mut self, call: &ToolCall) -> ToolResult {
        let Some(tools) = self.tools.as_mut() else {
            return ToolResult::error(
                call.call_id.clone(),
                "Tools are not available in this conversation.",
            );
        };
        let result = ToolExecutor::execute(tools, call).await;
        let traces = tools.drain_traces();
        let proposals = tools.drain_proposals();
        for trace in traces {
            self.report(trace);
        }
        for proposal in proposals {
            self.out.send(WorkerEvent::Proposal {
                request_id: self.out.request_id,
                proposal,
            });
        }
        result
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
            || self.state.audit_failed.get()
            || self
                .tools
                .as_ref()
                .is_some_and(|tools| tools.is_cancelled())
    }
}

// -- Shared helpers ----------------------------------------------------------------------------

async fn cancellable<T>(
    cancel: &CancelToken,
    future: impl Future<Output = Result<T, AiError>>,
) -> Result<T, AiError> {
    if cancel.is_cancelled() {
        return Err(AiError::Cancelled);
    }
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(AiError::Cancelled),
        result = future => result,
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn account(credential: &AiCredential) -> AccountInfo {
    let redact = |value: &str| {
        redacted(
            value,
            &[
                &credential.access_token,
                credential.refresh_token.as_deref().unwrap_or_default(),
                credential.api_key.as_deref().unwrap_or_default(),
            ],
        )
    };
    AccountInfo {
        email: credential.account_email.as_deref().map(redact),
        name: credential.account_name.as_deref().map(redact),
    }
}

fn loopback_error(error: LoopbackError) -> AiError {
    match error {
        LoopbackError::Cancelled => AiError::Cancelled,
        LoopbackError::TimedOut => AiError::InvalidState("AI sign-in timed out".into()),
        _ => AiError::InvalidState("AI sign-in callback listener failed".into()),
    }
}

// ---------------------------------------------------------------------------------------------
// Legacy one-thread-per-request interface, used by the panel until Wave 2.
// ---------------------------------------------------------------------------------------------

mod legacy {
    use std::collections::HashSet;
    use std::future::Future;
    use std::ops::ControlFlow;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use core_ai::oauth::{
        OAuthConfig, OAuthEntropy, PLAN_SCOPE, exchange_code, refresh_token, start_auth,
    };
    use core_ai::reqwest_http::ReqwestHttp;
    use core_ai::{
        AiError, AiProvider, AuditEntry, ChatRequest, OpenAiSiwcClient, QuickAction, StreamEvent,
        SuggestedFlashcard, flashcards_request_with_instructions, parse_flashcards_resilient,
    };
    use core_config::AiCredential;
    use core_vault::VaultPath;
    use tokio::sync::oneshot;

    use super::super::folder::FolderRequest;
    use super::super::loopback::LoopbackServer;
    use super::super::redact::redacted;
    use super::super::storage::{
        append_audit_entry, clear_oauth_tokens, load_credential, load_or_create_host_id,
        save_credential,
    };
    use super::super::{AiEffect, AiEvent, EffectHandle, RequestInput};
    use super::{REFRESH_LEEWAY_SECS, account, loopback_error, unix_now};

    const CALLBACK_TIMEOUT: Duration = super::CALLBACK_TIMEOUT;

    /// Starts one native background task. The emitter runs on that thread; post or queue events
    /// to the UI thread and preserve their order. Every started task emits one terminal
    /// Finished.
    pub fn spawn_effect(
        credential_path: PathBuf,
        effect: AiEffect,
        mut emit: impl FnMut(AiEvent) + Send + 'static,
    ) -> Result<EffectHandle, AiError> {
        let (send, receive) = oneshot::channel();
        std::thread::Builder::new()
            .name("margen-ai".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| AiError::InvalidState("could not start the AI runtime".into()))
                    .and_then(|runtime| {
                        runtime.block_on(run_effect(&credential_path, effect, receive, &mut emit))
                    });
                emit(AiEvent::Finished(result));
            })
            .map_err(|_| AiError::InvalidState("could not start the AI task".into()))?;
        Ok(EffectHandle(send))
    }

    async fn cancellable<T>(
        cancel: &mut oneshot::Receiver<()>,
        future: impl Future<Output = Result<T, AiError>>,
    ) -> Result<T, AiError> {
        tokio::select! {
            biased;
            _ = cancel => Err(AiError::Cancelled),
            result = future => result,
        }
    }

    async fn ensure_fresh(path: &Path, credential: &mut AiCredential) -> Result<(), AiError> {
        if !credential.is_connected() {
            return Err(AiError::Unauthorized);
        }
        let now = unix_now();
        if credential.is_expired(now, REFRESH_LEEWAY_SECS) {
            if credential.refresh_token.is_none() {
                return if credential.is_expired(now, 0) {
                    Err(AiError::Unauthorized)
                } else {
                    Ok(())
                };
            }
            // Do not cancel between refreshing and persisting: the issuer can revoke the old
            // refresh token during the request, so the rotated token must reach disk first.
            refresh_token(
                &ReqwestHttp::new()?,
                &OAuthConfig::default(),
                credential,
                now,
            )
            .await?;
            save_credential(path, credential).map_err(AiError::InvalidState)?;
        }
        Ok(())
    }

    async fn run_effect(
        path: &Path,
        effect: AiEffect,
        mut cancel: oneshot::Receiver<()>,
        emit: &mut impl FnMut(AiEvent),
    ) -> Result<(), AiError> {
        match effect {
            AiEffect::LoadCredential => {
                let credential = load_credential(path).map_err(AiError::InvalidState)?;
                emit(AiEvent::CredentialLoaded(
                    credential
                        .as_ref()
                        .filter(|value| value.is_connected())
                        .map(account),
                ));
                return Ok(());
            }
            AiEffect::SignOut => {
                // Keeps an API key stored for the `openai` provider.
                clear_oauth_tokens(path).map_err(AiError::InvalidState)?;
                emit(AiEvent::SignedOut);
                return Ok(());
            }
            _ => {}
        }
        let saved = load_credential(path).map_err(AiError::InvalidState)?;
        if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
            return Err(AiError::Cancelled);
        }
        if let AiEffect::StartOAuth { lang_es } = effect {
            let config = OAuthConfig::default();
            let host_id =
                load_or_create_host_id(path, saved.as_ref()).map_err(AiError::InvalidState)?;
            let loopback = LoopbackServer::bind().await.map_err(loopback_error)?;
            let pending = start_auth(
                &config,
                &host_id,
                saved
                    .as_ref()
                    .and_then(|value| value.issued_client_id.as_deref()),
                &loopback.redirect_uri(),
                OAuthEntropy::random()?,
            )?;
            emit(AiEvent::AuthUrlReady(pending.authorization_url.clone()));
            let callback = cancellable(&mut cancel, async {
                loopback
                    .wait_for_state(Some(&pending.state), CALLBACK_TIMEOUT, lang_es)
                    .await
                    .map_err(loopback_error)
            })
            .await?;
            emit(AiEvent::ExchangingCode);
            let http = ReqwestHttp::new()?;
            let mut credential = cancellable(
                &mut cancel,
                exchange_code(&http, &config, pending, callback, unix_now()),
            )
            .await?;
            credential.api_key = saved.and_then(|saved| saved.api_key);
            save_credential(path, &credential).map_err(AiError::InvalidState)?;
            emit(AiEvent::AccountConnected(account(&credential)));
            return models(OpenAiSiwcClient::new(http), &credential, &mut cancel, emit).await;
        }

        let mut credential = saved.ok_or(AiError::Unauthorized)?;
        ensure_fresh(path, &mut credential).await?;
        let client = OpenAiSiwcClient::new(ReqwestHttp::new()?);
        match effect {
            AiEffect::RefreshAndFetchModels | AiEffect::TestConnection => {
                models(client, &credential, &mut cancel, emit).await
            }
            AiEffect::SendChat(input) => {
                run_request(&client, &credential, input, "chat", &mut cancel, emit).await
            }
            AiEffect::RunQuickAction { action, input } => {
                let action = match action {
                    QuickAction::Summarize => "summarize",
                    QuickAction::Explain => "explain",
                    QuickAction::ImproveWriting => "improve-writing",
                };
                run_request(&client, &credential, input, action, &mut cancel, emit).await
            }
            AiEffect::SuggestFlashcards(input) => {
                let source = input
                    .context
                    .as_ref()
                    .and_then(|context| VaultPath::new(&context.path).ok())
                    .ok_or_else(|| AiError::InvalidState("flashcards need a source note".into()))?;
                let target = AuditTarget::note(&input, "suggest-flashcards");
                let cards = cancellable(&mut cancel, async {
                    let output = request(&client, &credential, &input.request, target, |_| {
                        ControlFlow::Continue(())
                    })
                    .await?;
                    parse_flashcards_resilient(&output).map(|(cards, _)| cards)
                })
                .await?;
                emit(AiEvent::FlashcardsReady(
                    cards
                        .into_iter()
                        .map(|card| (source.clone(), card))
                        .collect(),
                ));
                Ok(())
            }
            AiEffect::SuggestFolderFlashcards(input) => {
                let cards =
                    cancellable(&mut cancel, folder_cards(&client, &credential, &input)).await?;
                emit(AiEvent::FlashcardsReady(cards));
                Ok(())
            }
            _ => unreachable!("storage and OAuth effects already handled"),
        }
    }

    async fn models(
        client: OpenAiSiwcClient<ReqwestHttp>,
        credential: &AiCredential,
        cancel: &mut oneshot::Receiver<()>,
        emit: &mut impl FnMut(AiEvent),
    ) -> Result<(), AiError> {
        if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
            return Err(AiError::Unauthorized);
        }
        let models = cancellable(cancel, client.list_models(credential)).await?;
        emit(AiEvent::ModelsReady(models));
        Ok(())
    }

    async fn run_request(
        client: &impl AiProvider,
        credential: &AiCredential,
        input: RequestInput,
        action: &str,
        cancel: &mut oneshot::Receiver<()>,
        emit: &mut impl FnMut(AiEvent),
    ) -> Result<(), AiError> {
        cancellable(
            cancel,
            request(
                client,
                credential,
                &input.request,
                AuditTarget::note(&input, action),
                |delta| {
                    emit(AiEvent::Delta(delta));
                    ControlFlow::Continue(())
                },
            ),
        )
        .await
        .map(|full_text| emit(AiEvent::Completed { full_text }))
    }

    async fn folder_cards(
        client: &impl AiProvider,
        credential: &AiCredential,
        input: &FolderRequest,
    ) -> Result<Vec<(VaultPath, SuggestedFlashcard)>, AiError> {
        let mut cards = Vec::new();
        let mut seen = HashSet::new();
        for (source, context) in input.batches() {
            let chat = flashcards_request_with_instructions(
                &input.model,
                &context,
                input.language,
                &input.instructions,
            );
            let output = request(
                client,
                credential,
                &chat,
                AuditTarget {
                    root: &input.vault_root,
                    action: "suggest-folder-flashcards",
                    note_path: Some(source.as_str()),
                    char_count: context.chars().count(),
                },
                |_| ControlFlow::Continue(()),
            )
            .await?;
            cards.extend(
                parse_flashcards_resilient(&output)?
                    .0
                    .into_iter()
                    .filter(|card| seen.insert((source, card.markdown.clone())))
                    .map(|card| (source.clone(), card)),
            );
        }
        Ok(cards)
    }

    struct AuditTarget<'a> {
        root: &'a Path,
        action: &'a str,
        note_path: Option<&'a str>,
        char_count: usize,
    }

    impl<'a> AuditTarget<'a> {
        fn note(input: &'a RequestInput, action: &'a str) -> Self {
            Self {
                root: &input.vault_root,
                action,
                note_path: input.context.as_ref().map(|context| context.path.as_str()),
                char_count: input
                    .context
                    .as_ref()
                    .map_or(0, |context| context.char_count),
            }
        }
    }

    async fn request(
        client: &impl AiProvider,
        credential: &AiCredential,
        chat: &ChatRequest,
        target: AuditTarget<'_>,
        mut delta: impl FnMut(String) -> ControlFlow<()>,
    ) -> Result<String, AiError> {
        if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
            return Err(AiError::Unauthorized);
        }
        if chat.model.trim().is_empty() {
            return Err(AiError::InvalidState("select an AI model first".into()));
        }
        let secrets = [
            &*credential.access_token,
            credential.refresh_token.as_deref().unwrap_or_default(),
        ];
        append_audit_entry(
            target.root,
            &AuditEntry {
                timestamp_unix: unix_now(),
                provider: "chatgpt".into(),
                model: redacted(&chat.model, &secrets),
                action: target.action.into(),
                note_path: target.note_path.map(|path| redacted(path, &secrets)),
                char_count: target.char_count,
                tool_name: None,
            },
        )
        .map_err(AiError::InvalidState)?;
        let mut output = None;
        client
            .stream_chat(credential, chat, &mut |event| match event {
                StreamEvent::Delta(value) => delta(value),
                StreamEvent::Completed { full_text } => {
                    output = Some(full_text);
                    ControlFlow::Continue(())
                }
                _ => ControlFlow::Continue(()),
            })
            .await?;
        output.ok_or_else(|| AiError::Parse("missing completed AI response".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_cards_are_listed_before_study_instructions() {
        let base = core_ai::flashcards_request_with_instructions(
            "m",
            "Note: A.md\n\nText",
            Language::En,
            "Focus on dates",
        );
        let request = with_existing_cards(base.clone(), &["Q :: A".to_owned()]);
        assert_eq!(request.messages.len(), base.messages.len() + 1);
        let list = request
            .messages
            .iter()
            .position(|message| message.content.starts_with("Existing flashcards"))
            .unwrap();
        let instructions = request
            .messages
            .iter()
            .position(|message| message.content.starts_with("Study instructions:"))
            .unwrap();
        assert!(list < instructions);
        assert!(request.json_schema.is_some());
        let unchanged = with_existing_cards(base.clone(), &[]);
        assert_eq!(unchanged.messages.len(), base.messages.len());
    }

    #[test]
    fn duplicate_cards_are_dropped_ignoring_case_and_spacing() {
        let card = |markdown: &str| SuggestedFlashcard {
            kind: core_ai::SuggestedCardKind::SingleLine,
            question: String::new(),
            answer: String::new(),
            markdown: markdown.into(),
        };
        let mut seen = card_keys(&["What is ATP :: Energy".to_owned()]);
        let kept: Vec<_> = fresh_cards(
            vec![
                card("what is  ATP :: energy"),
                card("Cell :: Unit"),
                card("cell :: unit"),
            ],
            &mut seen,
        )
        .map(|card| card.markdown)
        .collect();
        assert_eq!(kept, ["Cell :: Unit"]);
    }

    #[test]
    fn only_auth_and_cancellation_stop_a_folder() {
        assert!(is_fatal(&AiError::Cancelled));
        assert!(is_fatal(&AiError::Unauthorized));
        assert!(is_fatal(&AiError::InvalidGrant));
        assert!(!is_fatal(&AiError::ContextTooLong));
        assert!(!is_fatal(&AiError::Parse(String::new())));
        assert!(!is_fatal(&AiError::RateLimited {
            retry_after_secs: None
        }));
    }

    #[test]
    fn cancel_tokens_wake_waiters() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let token = CancelToken::default();
            let waiter = token.clone();
            let slow = cancellable(&waiter, async {
                tokio::time::sleep(Duration::from_secs(60)).await;
                Ok(())
            });
            let cancel = async {
                tokio::task::yield_now().await;
                token.cancel();
            };
            let (result, ()) = tokio::join!(slow, cancel);
            assert_eq!(result, Err(AiError::Cancelled));
            assert!(waiter.flag().load(Ordering::SeqCst));
        });
    }
}
