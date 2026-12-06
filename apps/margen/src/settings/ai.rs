//! Settings → AI: the enable switch, the one-click ChatGPT account card, the model picker and the
//! privacy note.

use rune::{El, Tx, col, icon, row, text};

use crate::State;
use crate::ai::AuthPhase;
use crate::ai::strings::{self, Label};
use crate::icons;
use crate::settings::Menu;
use crate::settings::controls;
use crate::settings::pages::open_menu;
use crate::theme::Theme;
use crate::widgets::{self, Tier};

pub fn view(theme: &Theme, state: &State) -> El {
    let config = &state.settings.config.ai;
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
        .build();

    let account = account_section(theme, state);

    let privacy = controls::section(theme, Label::Privacy.text())
        .block(
            text(Label::PrivacyNote.text())
                .key("settings:ai:privacy")
                .font(theme.ui_at(12.5, 400.0).lh(18.0))
                .color(theme.text_muted)
                .w_full()
                .wrap()
                .py(8.0),
        )
        .build();

    col()
        .key("settings:ai")
        .w_full()
        .gap(28.0)
        .child(assistant)
        .child(account)
        .child(privacy)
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
    let badge = row()
        .key("settings:ai:connected")
        .gap(5.0)
        .items_center()
        .child(icon(&icons::CHECK, 13.0).color(theme.accent).a11y_hidden())
        .child(
            text(Label::Connected.text())
                .font(theme.ui_at(12.0, 600.0).lh(16.0))
                .color(theme.accent)
                .nowrap(),
        );
    let mut account_controls = row().gap(10.0).items_center().child(badge);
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
        .row(
            theme,
            controls::setting_row(
                theme,
                "ai-model",
                Label::Model.text(),
                model_help,
                row().gap(8.0).items_center().child(picker).child(refresh),
            ),
        )
        .build()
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
