//! Settings → AI: the enable switch and provider, the connection for that provider (ChatGPT
//! sign-in, an OpenAI API key, or a local Ollama server), the agent and study preferences, and
//! the privacy note with the local chat cleanup.

use std::fs;
use std::io;
use std::path::Path;

use core_config::{AI_MAX_AGENT_STEPS, AI_MIN_AGENT_STEPS, AiMode, AiPedagogy, FlashcardTarget};
use rune::{El, Tx, col, icon, row, text};

use crate::State;
use crate::ai::AuthPhase;
use crate::ai::strings::{self, Label};
use crate::icons;
use crate::settings::Menu;
use crate::settings::controls::{self, Slider};
use crate::settings::pages::open_menu;
use crate::theme::Theme;
use crate::widgets::{self, Tier};

const PROVIDER: [&str; 2] = ["ai", "provider"];
const MODE: [&str; 2] = ["ai", "mode"];
const PEDAGOGY: [&str; 2] = ["ai", "pedagogy"];
const ALLOW_VAULT_READS: [&str; 2] = ["ai", "allow_vault_reads"];
const MAX_AGENT_STEPS: [&str; 2] = ["ai", "max_agent_steps"];
const BASE_URL: [&str; 2] = ["ai", "base_url"];
const FLASHCARD_TARGET: [&str; 2] = ["ai", "flashcard_target"];

/// The providers in dropdown order, as `[ai].provider` stores them.
const PROVIDERS: [Provider; 3] = [Provider::ChatGpt, Provider::OpenAi, Provider::Ollama];
const MODES: [AiMode; 2] = [AiMode::Ask, AiMode::Agent];
const PEDAGOGIES: [AiPedagogy; 4] = [
    AiPedagogy::Standard,
    AiPedagogy::SocraticTutor,
    AiPedagogy::Feynman,
    AiPedagogy::ExamCoach,
];
const FLASHCARD_TARGETS: [FlashcardTarget; 2] =
    [FlashcardTarget::CentralFile, FlashcardTarget::CurrentNote];

/// The local chat folder, under the vault's never-synced `.app/local`.
const SESSIONS_DIR: [&str; 3] = [".app", "local", "ai-sessions"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Provider {
    ChatGpt,
    OpenAi,
    Ollama,
}

impl Provider {
    /// The provider a settings value names. Anything unknown is ChatGPT, the default.
    fn from_setting(value: &str) -> Self {
        match value.trim() {
            "openai" => Self::OpenAi,
            "ollama" => Self::Ollama,
            _ => Self::ChatGpt,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::ChatGpt => "chatgpt",
            Self::OpenAi => "openai",
            Self::Ollama => "ollama",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ChatGpt => Label::ProviderChatGpt.text(),
            Self::OpenAi => Label::ProviderOpenAi.text(),
            Self::Ollama => Label::ProviderOllama.text(),
        }
    }
}

fn mode_value(mode: AiMode) -> &'static str {
    match mode {
        AiMode::Ask => "ask",
        AiMode::Agent => "agent",
    }
}

fn pedagogy_value(pedagogy: AiPedagogy) -> &'static str {
    match pedagogy {
        AiPedagogy::Standard => "standard",
        AiPedagogy::SocraticTutor => "socratic_tutor",
        AiPedagogy::Feynman => "feynman",
        AiPedagogy::ExamCoach => "exam_coach",
    }
}

fn flashcard_target_value(target: FlashcardTarget) -> &'static str {
    match target {
        FlashcardTarget::CentralFile => "central_file",
        FlashcardTarget::CurrentNote => "current_note",
    }
}

fn flashcard_target_label(target: FlashcardTarget) -> &'static str {
    match target {
        FlashcardTarget::CentralFile => Label::TargetCentralFile.text(),
        FlashcardTarget::CurrentNote => Label::TargetCurrentNote.text(),
    }
}

pub fn view(theme: &Theme, state: &State) -> El {
    let config = &state.settings.config.ai;
    let provider = Provider::from_setting(&config.provider);
    let assistant = controls::section(theme, Label::Assistant.text())
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-enabled",
                Label::Enable.text(),
                Label::EnableHelp.text(),
                controls::toggle(
                    theme,
                    "settings:toggle:ai-enabled",
                    Label::Enable.text(),
                    config.enabled,
                    |state| {
                        let enabled = !state.settings.config.ai.enabled;
                        state.ai_set_enabled(enabled);
                    },
                ),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-provider",
                Label::Provider.text(),
                Label::ProviderHelp.text(),
                controls::dropdown_trigger(
                    theme,
                    Menu::AiProvider.trigger(),
                    Label::Provider.text(),
                    provider.label(),
                    state.settings.open_menu == Some(Menu::AiProvider),
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    open_menu(state, tx, Menu::AiProvider);
                }),
            ),
        )
        .build();

    let connection = match provider {
        Provider::ChatGpt => account_section(theme, state),
        Provider::OpenAi | Provider::Ollama => endpoint_section(theme, state, provider),
    };

    col()
        .key("settings:ai")
        .w_full()
        .gap(28.0)
        .child(assistant)
        .child(connection)
        .child(preferences_section(theme, state))
        .child(privacy_section(theme, state))
}

/// The model dropdown and the refresh button, shared by every provider.
fn model_row(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let current = state.settings.config.ai.model.trim();
    let current_label = if current.is_empty() {
        Label::NoModels.text().to_owned()
    } else {
        ai.ui
            .models
            .iter()
            .find(|model| model.id == current)
            .map_or_else(|| current.to_owned(), |model| model.label.clone())
    };
    let mut picker = controls::dropdown_trigger(
        theme,
        Menu::AiModel.trigger(),
        Label::Model.text(),
        &current_label,
        state.settings.open_menu == Some(Menu::AiModel),
    );
    if !ai.ui.models.is_empty() {
        picker = picker.on_press_tx(|state: &mut State, tx: &mut Tx| {
            open_menu(state, tx, Menu::AiModel);
        });
    } else {
        picker = picker.disabled(true);
    }
    let mut refresh = widgets::button(
        theme,
        "settings:ai:refresh",
        Label::RefreshModels.text(),
        Tier::Secondary,
    );
    if ai.ui.is_busy() {
        refresh = refresh.disabled(true).opacity(0.5);
    } else {
        refresh = refresh.on_press(|state: &mut State| state.ai_refresh_models());
    }
    let model_help = if ai.ui.auth_phase == AuthPhase::Connecting {
        Label::Refreshing.text()
    } else {
        Label::ModelHelp.text()
    };
    controls::setting_row(
        theme,
        "ai-model",
        Label::Model.text(),
        model_help,
        row().gap(8.0).items_center().child(picker).child(refresh),
    )
}

fn account_section(theme: &Theme, state: &State) -> El {
    let ai = &state.ai;
    let section = controls::section(theme, Label::Account.text());
    if ai.auth_in_progress() {
        let status = match ai.ui.auth_phase {
            AuthPhase::Starting => Label::Starting.text(),
            AuthPhase::WaitingForBrowser => Label::Waiting.text(),
            _ => Label::Connecting.text(),
        };
        let mut buttons = row().gap(8.0).items_center();
        if ai.last_auth_url.is_some() {
            buttons = buttons.child(
                widgets::button(
                    theme,
                    "settings:ai:reopen",
                    Label::ReopenBrowser.text(),
                    Tier::Secondary,
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_reopen_browser(tx)),
            );
        }
        buttons = buttons.child(
            widgets::button(
                theme,
                "settings:ai:cancel",
                Label::Cancel.text(),
                Tier::Ghost,
            )
            .on_press(|state: &mut State| state.ai_cancel()),
        );
        return section
            .row(
                theme,
                controls::setting_row(
                    theme,
                    "ai-account",
                    status,
                    Label::WaitingHelp.text(),
                    buttons,
                ),
            )
            .build();
    }
    match &ai.ui.auth_phase {
        AuthPhase::Loading | AuthPhase::SigningOut => {
            let status = if ai.ui.auth_phase == AuthPhase::Loading {
                Label::Loading.text()
            } else {
                Label::SigningOut.text()
            };
            return section
                .row(
                    theme,
                    controls::setting_row(theme, "ai-account", status, "", row()),
                )
                .build();
        }
        _ => {}
    }
    if !ai.signed_in() {
        let description = match &ai.ui.auth_phase {
            AuthPhase::Failed(error) => strings::error(error),
            _ => Label::AccountHelp.text().to_owned(),
        };
        let sign_in = widgets::button(
            theme,
            "settings:ai:sign-in",
            Label::SignIn.text(),
            Tier::Primary,
        )
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_sign_in(tx));
        return section
            .row(
                theme,
                controls::setting_row(
                    theme,
                    "ai-account",
                    Label::ChatGpt.text(),
                    &description,
                    sign_in,
                ),
            )
            .build();
    }

    let account = ai.ui.account.clone().unwrap_or_default();
    let who = account
        .name
        .clone()
        .or(account.email.clone())
        .unwrap_or_else(|| Label::ChatGpt.text().to_owned());
    let mut detail = strings::signed_in_as(&who);
    if let (Some(_), Some(email)) = (&account.name, &account.email) {
        detail = format!("{detail} · {email}");
    }
    if let AuthPhase::Failed(error) = &ai.ui.auth_phase {
        detail = strings::error(error);
    }
    let mut account_controls = row().gap(10.0).items_center().child(status_badge(
        theme,
        "settings:ai:connected",
        Label::Connected.text(),
        true,
    ));
    if matches!(ai.ui.auth_phase, AuthPhase::Failed(_)) {
        account_controls = account_controls.child(
            widgets::button(
                theme,
                "settings:ai:reconnect",
                Label::Reconnect.text(),
                Tier::Primary,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.ai_sign_in(tx)),
        );
    }
    account_controls = account_controls.child(
        widgets::button(
            theme,
            "settings:ai:sign-out",
            Label::SignOut.text(),
            Tier::Secondary,
        )
        .on_press(|state: &mut State| state.ai_sign_out()),
    );

    section
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-account",
                Label::ChatGpt.text(),
                &detail,
                account_controls,
            ),
        )
        .row(theme, model_row(theme, state))
        .build()
}

/// A check and a word in the accent color, or a muted word when `ok` is false.
fn status_badge(theme: &Theme, key: &str, label: &str, ok: bool) -> El {
    let color = if ok { theme.accent } else { theme.text_muted };
    let mut badge = row().key(key).gap(5.0).items_center();
    if ok {
        badge = badge.child(icon(&icons::CHECK, 13.0).color(color).a11y_hidden());
    }
    badge.child(
        text(label.to_owned())
            .font(theme.ui_at(12.0, 600.0).lh(16.0))
            .color(color)
            .nowrap(),
    )
}

/// The OpenAI API key or Ollama connection: the key (OpenAI only), the server URL and models.
fn endpoint_section(theme: &Theme, state: &State, provider: Provider) -> El {
    let mut section = controls::section(theme, Label::Connection.text());
    if provider == Provider::OpenAi {
        let saved = api_key_saved(state);
        let mut key_controls = row()
            .gap(8.0)
            .items_center()
            .child(
                controls::text_field(
                    theme,
                    "settings:text:ai-api-key",
                    Label::ApiKey.text(),
                    &state.settings.ai_api_key,
                    Label::ApiKeyPlaceholder.text(),
                    true,
                    |state| &mut state.settings.ai_api_key,
                    save_api_key,
                )
                .w(200.0),
            )
            .child(
                widgets::button(
                    theme,
                    "settings:ai:save-key",
                    Label::SaveApiKey.text(),
                    Tier::Primary,
                )
                .on_press(save_api_key),
            );
        if saved {
            key_controls = key_controls.child(
                widgets::button(
                    theme,
                    "settings:ai:clear-key",
                    Label::ClearApiKey.text(),
                    Tier::Ghost,
                )
                .on_press(clear_api_key),
            );
        }
        let badge_label = if saved {
            Label::ApiKeySaved.text()
        } else {
            Label::ApiKeyMissing.text()
        };
        let description = state
            .settings
            .ai_key_notice
            .clone()
            .unwrap_or_else(|| Label::ApiKeyHelp.text().to_owned());
        let controls_col = col()
            .gap(6.0)
            .items_end()
            .child(key_controls)
            .child(status_badge(
                theme,
                "settings:ai:key-status",
                badge_label,
                saved,
            ));
        section = section.row(
            theme,
            controls::setting_row(
                theme,
                "ai-api-key",
                Label::ApiKey.text(),
                &description,
                controls_col,
            ),
        );
    }
    let placeholder = match provider {
        Provider::Ollama => Label::BaseUrlPlaceholderOllama.text(),
        _ => Label::BaseUrlPlaceholderOpenAi.text(),
    };
    section
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-base-url",
                Label::BaseUrl.text(),
                Label::BaseUrlHelp.text(),
                controls::text_field(
                    theme,
                    "settings:text:ai-base-url",
                    Label::BaseUrl.text(),
                    &state.settings.ai_base_url,
                    placeholder,
                    true,
                    |state| &mut state.settings.ai_base_url,
                    |state| {
                        let value = state.settings.ai_base_url.text.trim().to_owned();
                        state.settings.ai_base_url.replace_text(value.clone());
                        if value != state.settings.config.ai.base_url {
                            state.set_setting(&BASE_URL, value.clone().into(), move |config| {
                                config.ai.base_url = value;
                            });
                        }
                    },
                )
                .w(260.0),
            ),
        )
        .row(theme, model_row(theme, state))
        .build()
}

fn preferences_section(theme: &Theme, state: &State) -> El {
    let config = &state.settings.config.ai;
    let steps = config.max_agent_steps;
    controls::section(theme, Label::AgentPreferences.text())
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-mode",
                Label::DefaultMode.text(),
                Label::ModeHelp.text(),
                controls::dropdown_trigger(
                    theme,
                    Menu::AiMode.trigger(),
                    Label::DefaultMode.text(),
                    strings::mode_label(config.mode),
                    state.settings.open_menu == Some(Menu::AiMode),
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    open_menu(state, tx, Menu::AiMode);
                }),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-pedagogy",
                Label::PedagogyLabel.text(),
                Label::PedagogyHelp.text(),
                controls::dropdown_trigger(
                    theme,
                    Menu::AiPedagogy.trigger(),
                    Label::PedagogyLabel.text(),
                    strings::pedagogy_label(config.pedagogy),
                    state.settings.open_menu == Some(Menu::AiPedagogy),
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    open_menu(state, tx, Menu::AiPedagogy);
                }),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-allow-vault-reads",
                Label::AllowVaultReads.text(),
                Label::AllowVaultReadsHelp.text(),
                controls::toggle(
                    theme,
                    "settings:toggle:ai-allow-vault-reads",
                    Label::AllowVaultReads.text(),
                    config.allow_vault_reads,
                    |state| {
                        let allow = !state.settings.config.ai.allow_vault_reads;
                        state.set_setting(&ALLOW_VAULT_READS, allow.into(), |config| {
                            config.ai.allow_vault_reads = allow;
                        });
                    },
                ),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-max-agent-steps",
                Label::MaxAgentSteps.text(),
                Label::MaxAgentStepsHelp.text(),
                controls::slider(
                    theme,
                    Slider {
                        key: "settings:slider:ai-max-agent-steps",
                        label: Label::MaxAgentSteps.text(),
                        value: f32::from(steps),
                        min: f32::from(AI_MIN_AGENT_STEPS),
                        max: f32::from(AI_MAX_AGENT_STEPS),
                        step: 1.0,
                        display: steps.to_string(),
                        enabled: config.mode == AiMode::Agent,
                    },
                    |state, value| {
                        state.preview_setting(|config| {
                            config.ai.max_agent_steps = agent_steps(value);
                        });
                    },
                    |state, value| {
                        let steps = agent_steps(value);
                        state.set_setting(&MAX_AGENT_STEPS, i64::from(steps).into(), |config| {
                            config.ai.max_agent_steps = steps;
                        });
                    },
                ),
            ),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-flashcard-target",
                Label::FlashcardTarget.text(),
                Label::FlashcardTargetHelp.text(),
                controls::dropdown_trigger(
                    theme,
                    Menu::AiFlashcardTarget.trigger(),
                    Label::FlashcardTarget.text(),
                    flashcard_target_label(config.flashcard_target),
                    state.settings.open_menu == Some(Menu::AiFlashcardTarget),
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    open_menu(state, tx, Menu::AiFlashcardTarget);
                }),
            ),
        )
        .build()
}

fn privacy_section(theme: &Theme, state: &State) -> El {
    let description = state
        .settings
        .ai_sessions_notice
        .clone()
        .unwrap_or_else(|| Label::ClearSessionsHelp.text().to_owned());
    controls::section(theme, Label::Privacy.text())
        .block(
            text(Label::PrivacyNote.text())
                .key("settings:ai:privacy")
                .font(theme.ui_at(12.5, 400.0).lh(18.0))
                .color(theme.text_muted)
                .w_full()
                .wrap()
                .py(8.0),
        )
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-clear-sessions",
                Label::ClearSessions.text(),
                &description,
                controls::danger_button(
                    theme,
                    "settings:ai:clear-sessions",
                    Label::ClearSessions.text(),
                )
                .on_press(clear_sessions),
            ),
        )
        .build()
}

/// A slider value as a step count within the allowed range.
fn agent_steps(value: f32) -> u8 {
    (value.round() as i64).clamp(i64::from(AI_MIN_AGENT_STEPS), i64::from(AI_MAX_AGENT_STEPS)) as u8
}

/// Whether this run may touch device-local files. Headless runs and tests never do.
fn writes_device_files(state: &State) -> bool {
    state.persist && !rune::is_headless()
}

/// Whether an API key is stored, read from the credential file once per vault.
fn api_key_saved(state: &State) -> bool {
    if let Some(saved) = state.settings.ai_key_saved.get() {
        return saved;
    }
    let saved = writes_device_files(state)
        && crate::ai::storage::default_credential_path()
            .and_then(|path| crate::ai::storage::load_credential(&path).ok().flatten())
            .is_some_and(|credential| credential.has_api_key());
    state.settings.ai_key_saved.set(Some(saved));
    saved
}

/// Stores the typed key in the device-local credential file, keeping any ChatGPT sign-in that
/// shares it, then clears the field. The key never enters vault settings or the UI again.
fn save_api_key(state: &mut State) {
    let key = state.settings.ai_api_key.text.trim().to_owned();
    if key.is_empty() {
        return;
    }
    state.settings.ai_api_key = rune::TextEdit::default();
    let result = if writes_device_files(state) {
        update_credential(|credential| credential.api_key = Some(key))
    } else {
        Ok(())
    };
    match result {
        Ok(()) => {
            state.settings.ai_key_saved.set(Some(true));
            state.settings.ai_key_notice = Some(Label::ApiKeySaved.text().to_owned());
        }
        Err(()) => state.settings.ai_key_notice = Some(Label::ApiKeyError.text().to_owned()),
    }
}

fn clear_api_key(state: &mut State) {
    state.settings.ai_api_key = rune::TextEdit::default();
    let result = if writes_device_files(state) {
        update_credential(|credential| credential.api_key = None)
    } else {
        Ok(())
    };
    match result {
        Ok(()) => {
            state.settings.ai_key_saved.set(Some(false));
            state.settings.ai_key_notice = Some(Label::ApiKeyMissing.text().to_owned());
        }
        Err(()) => state.settings.ai_key_notice = Some(Label::ApiKeyError.text().to_owned()),
    }
}

/// Reads, changes and atomically rewrites the credential file. An unreadable file is left
/// alone, so a parse error never wipes a ChatGPT sign-in.
fn update_credential(change: impl FnOnce(&mut core_config::AiCredential)) -> Result<(), ()> {
    let path = crate::ai::storage::default_credential_path().ok_or(())?;
    let mut credential = crate::ai::storage::load_credential(&path)
        .map_err(|_| ())?
        .unwrap_or_default();
    change(&mut credential);
    crate::ai::storage::save_credential(&path, &credential).map_err(|_| ())
}

fn clear_sessions(state: &mut State) {
    let result = if writes_device_files(state) {
        clear_sessions_dir(&state.root)
    } else {
        Ok(0)
    };
    state.settings.ai_sessions_notice = Some(match result {
        Ok(count) => strings::sessions_cleared(count),
        Err(_) => Label::SessionsClearFailed.text().to_owned(),
    });
}

/// Deletes the regular files in `<vault>/.app/local/ai-sessions` and returns how many. Every
/// directory on the way must be a real directory, not a link, so a redirected folder never
/// leads the cleanup into notes or anywhere else; links inside are skipped, not followed.
fn clear_sessions_dir(vault_root: &Path) -> io::Result<usize> {
    let mut dir = vault_root.to_path_buf();
    for name in SESSIONS_DIR {
        dir.push(name);
        match fs::symlink_metadata(&dir) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(io::Error::other("not a directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        }
    }
    let mut removed = 0;
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        // `DirEntry::file_type` does not follow links.
        if entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// The dropdown options: every model the account offers, the saved one checked.
pub fn model_options(state: &State) -> Vec<(String, bool)> {
    let current = state.settings.config.ai.model.as_str();
    state
        .ai
        .ui
        .models
        .iter()
        .map(|model| (model.label.clone(), model.id == current))
        .collect()
}

pub fn pick_model(state: &mut State, index: usize) {
    if let Some(model) = state.ai.ui.models.get(index).map(|model| model.id.clone()) {
        state.ai_set_model(model);
    }
}

pub fn provider_options(state: &State) -> Vec<(String, bool)> {
    let current = Provider::from_setting(&state.settings.config.ai.provider);
    PROVIDERS
        .iter()
        .map(|provider| (provider.label().to_owned(), *provider == current))
        .collect()
}

pub fn pick_provider(state: &mut State, index: usize) {
    let Some(provider) = PROVIDERS.get(index).copied() else {
        return;
    };
    if Provider::from_setting(&state.settings.config.ai.provider) == provider {
        return;
    }
    state.settings.ai_key_notice = None;
    state.set_setting(&PROVIDER, provider.value().into(), |config| {
        config.ai.provider = provider.value().to_owned();
    });
}

pub fn mode_options(state: &State) -> Vec<(String, bool)> {
    let current = state.settings.config.ai.mode;
    MODES
        .iter()
        .map(|mode| (strings::mode_label(*mode).to_owned(), *mode == current))
        .collect()
}

pub fn pick_mode(state: &mut State, index: usize) {
    let Some(mode) = MODES.get(index).copied() else {
        return;
    };
    state.set_setting(&MODE, mode_value(mode).into(), |config| {
        config.ai.mode = mode;
    });
}

pub fn pedagogy_options(state: &State) -> Vec<(String, bool)> {
    let current = state.settings.config.ai.pedagogy;
    PEDAGOGIES
        .iter()
        .map(|pedagogy| {
            (
                strings::pedagogy_label(*pedagogy).to_owned(),
                *pedagogy == current,
            )
        })
        .collect()
}

pub fn pick_pedagogy(state: &mut State, index: usize) {
    let Some(pedagogy) = PEDAGOGIES.get(index).copied() else {
        return;
    };
    state.set_setting(&PEDAGOGY, pedagogy_value(pedagogy).into(), |config| {
        config.ai.pedagogy = pedagogy;
    });
}

pub fn flashcard_target_options(state: &State) -> Vec<(String, bool)> {
    let current = state.settings.config.ai.flashcard_target;
    FLASHCARD_TARGETS
        .iter()
        .map(|target| {
            (
                flashcard_target_label(*target).to_owned(),
                *target == current,
            )
        })
        .collect()
}

pub fn pick_flashcard_target(state: &mut State, index: usize) {
    let Some(target) = FLASHCARD_TARGETS.get(index).copied() else {
        return;
    };
    state.set_setting(
        &FLASHCARD_TARGET,
        flashcard_target_value(target).into(),
        |config| config.ai.flashcard_target = target,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_match_what_the_settings_file_reads() {
        for provider in PROVIDERS {
            assert_eq!(Provider::from_setting(provider.value()), provider);
        }
        assert_eq!(Provider::from_setting("mystery"), Provider::ChatGpt);
        for mode in MODES {
            let source = format!("[ai]\nmode = '{}'", mode_value(mode));
            let loaded =
                core_config::Settings::parse(&source, core_config::Platform::current()).unwrap();
            assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
            assert_eq!(loaded.value.ai.mode, mode);
        }
        for pedagogy in PEDAGOGIES {
            let source = format!("[ai]\npedagogy = '{}'", pedagogy_value(pedagogy));
            let loaded =
                core_config::Settings::parse(&source, core_config::Platform::current()).unwrap();
            assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
            assert_eq!(loaded.value.ai.pedagogy, pedagogy);
        }
        for target in FLASHCARD_TARGETS {
            let source = format!(
                "[ai]\nflashcard_target = '{}'",
                flashcard_target_value(target)
            );
            let loaded =
                core_config::Settings::parse(&source, core_config::Platform::current()).unwrap();
            assert!(!loaded.has_warnings(), "{:?}", loaded.warnings);
            assert_eq!(loaded.value.ai.flashcard_target, target);
        }
    }

    #[test]
    fn agent_steps_round_and_clamp() {
        assert_eq!(agent_steps(0.0), 1);
        assert_eq!(agent_steps(7.6), 8);
        assert_eq!(agent_steps(40.0), 16);
    }

    #[test]
    fn clearing_sessions_removes_only_regular_files() {
        let vault = tempfile::tempdir().unwrap();
        assert_eq!(clear_sessions_dir(vault.path()).unwrap(), 0);
        let sessions = vault.path().join(".app/local/ai-sessions");
        fs::create_dir_all(sessions.join("nested")).unwrap();
        fs::write(sessions.join("a.json"), "{}").unwrap();
        fs::write(sessions.join("b.json"), "{}").unwrap();
        let note = vault.path().join("Note.md");
        fs::write(&note, "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&note, sessions.join("link.json")).unwrap();
        assert_eq!(clear_sessions_dir(vault.path()).unwrap(), 2);
        assert!(!sessions.join("a.json").exists());
        assert!(sessions.join("nested").is_dir());
        assert_eq!(fs::read_to_string(&note).unwrap(), "keep");
    }

    #[cfg(unix)]
    #[test]
    fn clearing_sessions_never_follows_a_linked_folder() {
        let vault = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::write(elsewhere.path().join("Note.md"), "keep").unwrap();
        fs::create_dir_all(vault.path().join(".app/local")).unwrap();
        std::os::unix::fs::symlink(
            elsewhere.path(),
            vault.path().join(".app/local/ai-sessions"),
        )
        .unwrap();
        assert!(clear_sessions_dir(vault.path()).is_err());
        assert!(elsewhere.path().join("Note.md").exists());
    }
}
