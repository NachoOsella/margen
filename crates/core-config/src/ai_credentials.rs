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
}

impl fmt::Debug for AiCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AiCredential")
            .field("connected", &self.is_connected())
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl AiCredential {
    pub fn is_connected(&self) -> bool {
        !self.access_token.trim().is_empty()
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
