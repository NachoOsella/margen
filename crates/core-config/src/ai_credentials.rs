use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};

/// Device-local credential file, stored beside device.toml, never in the vault.
pub const AI_CREDENTIAL_FILENAME: &str = "ai-auth.toml";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiCredential {
    pub host_id: String,
    pub issued_client_id: Option<String>,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<u64>,
    pub account_email: Option<String>,
    pub account_name: Option<String>,
    pub scopes: Vec<String>,
    /// OpenAI API key for the `openai` provider. Device-local like the OAuth tokens; never
    /// printed by `Debug` or parse errors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

impl fmt::Debug for AiCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiCredential")
            .field("connected", &self.is_connected())
            .field("expires_at", &self.expires_at)
            .field("has_api_key", &self.has_api_key())
            .finish_non_exhaustive()
    }
}

impl AiCredential {
    pub fn is_connected(&self) -> bool {
        !self.access_token.trim().is_empty()
    }

    /// Whether a non-blank API key is stored.
    pub fn has_api_key(&self) -> bool {
        self.api_key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty())
    }

    pub fn is_expired(&self, now_unix: u64, leeway_secs: u64) -> bool {
        self.expires_at
            .is_some_and(|at| at <= now_unix.saturating_add(leeway_secs))
    }

    pub fn parse(source: &str) -> Result<Self> {
        toml::from_str(source)
            .map_err(|_| ConfigError::Parse("the AI credential file is not valid".into()))
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self)
            .map_err(|_| ConfigError::Serialize("could not serialize AI credentials".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Platform, Settings};

    #[test]
    fn credentials_round_trip_without_debug_or_parse_disclosure() {
        let credential = AiCredential {
            host_id: "urn:uuid:host".into(),
            access_token: "secret-access".into(),
            refresh_token: Some("secret-refresh".into()),
            expires_at: Some(500),
            ..Default::default()
        };
        assert_eq!(
            AiCredential::parse(&credential.to_toml().unwrap()).unwrap(),
            credential
        );
        assert!(credential.is_connected());
        assert!(!credential.is_expired(100, 399));
        assert!(credential.is_expired(100, 400));
        assert!(!format!("{credential:?}").contains("secret-"));
        assert!(
            !AiCredential::parse("access_token = secret-access")
                .unwrap_err()
                .to_string()
                .contains("secret-")
        );
        // Files written before API keys existed keep their exact layout.
        assert!(!credential.to_toml().unwrap().contains("api_key"));
    }

    #[test]
    fn api_keys_round_trip_without_disclosure() {
        let credential = AiCredential {
            api_key: Some("sk-secret-key".into()),
            ..Default::default()
        };
        assert!(credential.has_api_key());
        assert!(!credential.is_connected());
        assert_eq!(
            AiCredential::parse(&credential.to_toml().unwrap()).unwrap(),
            credential
        );
        assert!(!format!("{credential:?}").contains("sk-secret"));
        assert!(
            !AiCredential::parse("api_key = sk-secret-key")
                .unwrap_err()
                .to_string()
                .contains("sk-secret")
        );
        assert!(!AiCredential::default().has_api_key());
    }

    #[test]
    fn agent_preferences_default_clamp_and_warn_on_unknown_keys() {
        use crate::{AiMode, AiPedagogy, FlashcardTarget};
        let defaults = Settings::default().ai;
        assert_eq!(defaults.mode, AiMode::Agent);
        assert_eq!(defaults.pedagogy, AiPedagogy::Standard);
        assert!(defaults.allow_vault_reads);
        assert_eq!(defaults.max_agent_steps, 8);
        assert_eq!(defaults.base_url, "");
        assert_eq!(defaults.flashcard_target, FlashcardTarget::CentralFile);

        let old =
            Settings::parse("[ai]\nenabled = true\nmodel = 'm'", Platform::current()).unwrap();
        assert!(!old.has_warnings(), "{:?}", old.warnings);

        let loaded = Settings::parse(
            "[ai]\nmode = 'ask'\npedagogy = 'socratic_tutor'\nallow_vault_reads = false\nmax_agent_steps = 99\nbase_url = 'http://localhost:11434'\nflashcard_target = 'current_note'\nmystery = 1",
            Platform::current(),
        )
        .unwrap();
        let ai = &loaded.value.ai;
        assert_eq!(ai.mode, AiMode::Ask);
        assert_eq!(ai.pedagogy, AiPedagogy::SocraticTutor);
        assert!(!ai.allow_vault_reads);
        assert_eq!(ai.max_agent_steps, 16);
        assert_eq!(ai.base_url, "http://localhost:11434");
        assert_eq!(ai.flashcard_target, FlashcardTarget::CurrentNote);
        let keys: Vec<_> = loaded.warnings.iter().map(|w| w.key.as_str()).collect();
        assert_eq!(keys, ["ai.max_agent_steps", "ai.mystery"]);
        let low = Settings::parse("[ai]\nmax_agent_steps = 0", Platform::current()).unwrap();
        assert_eq!(low.value.ai.max_agent_steps, 1);

        let saved = loaded.value.to_toml().unwrap();
        assert_eq!(
            Settings::parse(&saved, Platform::current())
                .unwrap()
                .value
                .ai,
            loaded.value.ai
        );
    }

    #[test]
    fn ai_preferences_are_opt_in_and_round_trip() {
        assert!(!Settings::default().ai.enabled);
        let loaded =
            Settings::parse("[ai]\nenabled = true\nmodel = 'test'", Platform::current()).unwrap();
        assert!(loaded.value.ai.enabled);
        assert_eq!(loaded.value.ai.provider, "chatgpt");
        let saved = loaded.value.to_toml().unwrap();
        assert_eq!(
            Settings::parse(&saved, Platform::current())
                .unwrap()
                .value
                .ai,
            loaded.value.ai
        );
    }
}
