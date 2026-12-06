use std::future::Future;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_ai::oauth::{
    OAuthConfig, OAuthEntropy, PLAN_SCOPE, exchange_code, refresh_token, start_auth,
};
use core_ai::reqwest_http::ReqwestHttp;
use core_ai::{
    AiError, AiProvider, AuditEntry, OpenAiSiwcClient, QuickAction, StreamEvent,
    parse_flashcards_response,
};
use core_config::AiCredential;
use tokio::sync::oneshot;

use super::loopback::{LoopbackError, LoopbackServer};
use super::redact::redacted;
use super::storage::{
    append_audit_entry, delete_credential, load_credential, load_or_create_host_id, save_credential,
};
use super::{AccountInfo, AiEffect, AiEvent, EffectHandle, RequestInput};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
const REFRESH_LEEWAY_SECS: u64 = 300;

/// Starts one native background task. The emitter runs on that thread; post or queue events
/// to the UI thread and preserve their order. Every started task emits one terminal Finished.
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
            ],
        )
    };
    AccountInfo {
        email: credential.account_email.as_deref().map(redact),
        name: credential.account_name.as_deref().map(redact),
    }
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
            delete_credential(path).map_err(AiError::InvalidState)?;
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
        let credential = cancellable(
            &mut cancel,
            exchange_code(&http, &config, pending, callback, unix_now()),
        )
        .await?;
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
            run_request(client, &credential, input, "chat", false, &mut cancel, emit).await
        }
        AiEffect::RunQuickAction { action, input } => {
            let action = match action {
                QuickAction::Summarize => "summarize",
                QuickAction::Explain => "explain",
                QuickAction::ImproveWriting => "improve-writing",
            };
            run_request(client, &credential, input, action, false, &mut cancel, emit).await
        }
        AiEffect::SuggestFlashcards(input) => {
            run_request(
                client,
                &credential,
                input,
                "suggest-flashcards",
                true,
                &mut cancel,
                emit,
            )
            .await
        }
        _ => unreachable!("storage and OAuth effects already handled"),
    }
}

fn loopback_error(error: LoopbackError) -> AiError {
    match error {
        LoopbackError::Cancelled => AiError::Cancelled,
        LoopbackError::TimedOut => AiError::InvalidState("AI sign-in timed out".into()),
        _ => AiError::InvalidState("AI sign-in callback listener failed".into()),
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
    client: OpenAiSiwcClient<ReqwestHttp>,
    credential: &AiCredential,
    input: RequestInput,
    action: &str,
    flashcards: bool,
    cancel: &mut oneshot::Receiver<()>,
    emit: &mut impl FnMut(AiEvent),
) -> Result<(), AiError> {
    if !credential.scopes.iter().any(|scope| scope == PLAN_SCOPE) {
        return Err(AiError::Unauthorized);
    }
    if input.request.model.trim().is_empty() {
        return Err(AiError::InvalidState("select an AI model first".into()));
    }
    cancellable(cancel, async {
        let secrets = [
            &*credential.access_token,
            credential.refresh_token.as_deref().unwrap_or_default(),
        ];
        append_audit_entry(
            &input.vault_root,
            &AuditEntry {
                timestamp_unix: unix_now(),
                provider: "chatgpt".into(),
                model: redacted(&input.request.model, &secrets),
                action: action.into(),
                note_path: input
                    .context
                    .as_ref()
                    .map(|context| redacted(&context.path, &secrets)),
                char_count: input
                    .context
                    .as_ref()
                    .map_or(0, |context| context.char_count),
            },
        )
        .map_err(AiError::InvalidState)?;
        let mut structured = None;
        client
            .stream_chat(credential, &input.request, &mut |event| {
                match event {
                    StreamEvent::Delta(delta) if !flashcards => emit(AiEvent::Delta(delta)),
                    StreamEvent::Completed { full_text } if flashcards => {
                        structured = Some(full_text)
                    }
                    StreamEvent::Completed { full_text } => emit(AiEvent::Completed { full_text }),
                    StreamEvent::Delta(_) => {}
                }
                ControlFlow::Continue(())
            })
            .await?;
        if flashcards {
            let cards = parse_flashcards_response(structured.as_deref().unwrap_or_default())?;
            emit(AiEvent::FlashcardsReady(cards));
        }
        Ok(())
    })
    .await
}
