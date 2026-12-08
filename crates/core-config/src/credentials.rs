//! The GitHub credential this device uses to sync one vault.
//!
//! The file lives in `.app/local/`, which the sync planner reserves and never uploads, so a token
//! cannot travel with the notes. It keeps the repository and branch, the account label, the
//! granted scopes, the credential kind and when the last sync finished. OAuth credentials
//! are stored in the OS keyring; only the keyring reference is kept in this file.
//!
//! The token is secret: [`GithubCredential`]'s `Debug` redacts it, and nothing in this crate
//! writes it to a log or an error. Reading and writing the file, and keeping its permissions
//! private, is the caller's job: this crate does no I/O.
//!
//! ```toml
//! repository = "owner/vault"
//! branch = "main"
//! login = "octocat"
//! scopes = ["repo"]
//! token = "gho_example"
//! last_synced_at = 1790000000
//! ```

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, Result};

/// Where the device keeps its GitHub credential, relative to the vault root.
///
/// `.app/local/` is reserved by the sync planner: it never syncs, so the token is never committed
/// to the notes repository.
pub const GITHUB_CREDENTIAL_PATH: &str = ".app/local/github.toml";

/// The branch a link starts on, as GitHub names the default.
const DEFAULT_BRANCH: &str = "main";

/// How a GitHub link was authorized and where its secret is stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubAuthKind {
    #[default]
    LegacyToken,
    FineGrainedPat,
    DeviceFlow,
    #[serde(rename = "oauth_keyring")]
    OAuthKeyring,
}

/// The GitHub link for one vault: where to sync and as whom.
#[derive(Clone, PartialEq, Eq)]
pub struct GithubCredential {
    /// Repository in `owner/name` form. Empty before the vault is linked.
    pub repository: String,
    /// Branch within the repository.
    pub branch: String,
    /// Account login, when the last sign-in learned it.
    pub login: Option<String>,
    /// Scopes GitHub granted the token.
    pub scopes: Vec<String>,
    /// The authorization and storage method.
    pub auth_kind: GithubAuthKind,
    /// The stable GitHub account identifier.
    pub account_id: Option<u64>,
    /// The identifier of the OS keyring entry, not the secret.
    pub credential_ref: Option<String>,
    /// The access token. Never log or print this field.
    pub token: String,
    /// When the last sync finished, as seconds since the Unix epoch.
    pub last_synced_at: Option<u64>,
}

impl Default for GithubCredential {
    fn default() -> Self {
        Self {
            repository: String::new(),
            branch: DEFAULT_BRANCH.to_owned(),
            login: None,
            scopes: Vec::new(),
            auth_kind: GithubAuthKind::default(),
            account_id: None,
            credential_ref: None,
            token: String::new(),
            last_synced_at: None,
        }
    }
}

impl fmt::Debug for GithubCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubCredential")
            .field("repository", &self.repository)
            .field("branch", &self.branch)
            .field("login", &self.login)
            .field("scopes", &self.scopes)
            .field("auth_kind", &self.auth_kind)
            .field("account_id", &self.account_id)
            .field(
                "credential_ref",
                &self.credential_ref.as_ref().map(|_| "<redacted>"),
            )
            .field("token", &"<redacted>")
            .field("last_synced_at", &self.last_synced_at)
            .finish()
    }
}

impl GithubCredential {
    /// Whether this OAuth link names an OS keyring entry.
    pub fn uses_keyring(&self) -> bool {
        self.auth_kind == GithubAuthKind::OAuthKeyring
            && self
                .credential_ref
                .as_deref()
                .is_some_and(|reference| !reference.is_empty())
    }

    /// Whether the link has a stored token or a keyring reference.
    pub fn is_linked(&self) -> bool {
        !self.token.is_empty() || self.uses_keyring()
    }

    /// Whether the repository and branch match the existing sync target.
    pub fn same_target(&self, repo: &str, branch: &str) -> bool {
        self.repository.eq_ignore_ascii_case(repo) && self.branch == branch
    }

    /// Reads the file's text.
    ///
    /// A missing key keeps its default, so a file written by an older version still opens. Text
    /// that is not TOML, or a field of the wrong type, is an error: the caller reports it instead
    /// of overwriting a file it could not read.
    pub fn parse(source: &str) -> Result<Self> {
        // The TOML error quotes the offending source line, which can be the token line, so the
        // message is fixed instead of forwarded.
        let file: CredentialFile = toml::from_str(source).map_err(|_| {
            ConfigError::Parse("the file is not valid; fix or remove it".to_owned())
        })?;
        Ok(Self {
            repository: file.repository,
            branch: if file.branch.is_empty() {
                DEFAULT_BRANCH.to_owned()
            } else {
                file.branch
            },
            login: file.login,
            scopes: file.scopes,
            auth_kind: file.auth_kind,
            account_id: file.account_id,
            credential_ref: file.credential_ref,
            token: if file.auth_kind == GithubAuthKind::OAuthKeyring {
                String::new()
            } else {
                file.token
            },
            last_synced_at: file.last_synced_at,
        })
    }

    /// The text to keep at [`GITHUB_CREDENTIAL_PATH`].
    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(&CredentialFileRef {
            repository: &self.repository,
            branch: &self.branch,
            login: self.login.as_deref(),
            scopes: &self.scopes,
            auth_kind: self.auth_kind,
            account_id: self.account_id,
            credential_ref: self.credential_ref.as_deref(),
            token: (self.auth_kind != GithubAuthKind::OAuthKeyring).then_some(self.token.as_str()),
            last_synced_at: self.last_synced_at,
        })
        .map_err(|error| ConfigError::Serialize(error.to_string()))
    }
}

#[derive(Deserialize)]
struct CredentialFile {
    #[serde(default)]
    repository: String,
    #[serde(default = "default_branch")]
    branch: String,
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    auth_kind: GithubAuthKind,
    #[serde(default)]
    account_id: Option<u64>,
    #[serde(default)]
    credential_ref: Option<String>,
    #[serde(default)]
    token: String,
    #[serde(default)]
    last_synced_at: Option<u64>,
}

#[derive(Serialize)]
struct CredentialFileRef<'a> {
    repository: &'a str,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    login: Option<&'a str>,
    scopes: &'a [String],
    auth_kind: GithubAuthKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_ref: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_synced_at: Option<u64>,
}

fn default_branch() -> String {
    DEFAULT_BRANCH.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_round_trips_through_its_file() {
        let credential = GithubCredential {
            repository: "margen/vault".to_owned(),
            branch: "notes".to_owned(),
            login: Some("octocat".to_owned()),
            scopes: vec!["repo".to_owned()],
            token: "gho_example".to_owned(),
            last_synced_at: Some(1_790_000_000),
            ..GithubCredential::default()
        };
        let text = credential.to_toml().expect("writes TOML");
        assert_eq!(GithubCredential::parse(&text).unwrap(), credential);
    }

    #[test]
    fn legacy_toml_keeps_its_token_and_target() {
        let credential = GithubCredential::parse(
            "repository = 'owner/vault'\nbranch = 'Notes'\ntoken = 'legacy-example'",
        )
        .unwrap();
        assert_eq!(credential.auth_kind, GithubAuthKind::LegacyToken);
        assert_eq!(credential.token, "legacy-example");
        assert!(credential.is_linked());
        assert!(!credential.uses_keyring());
        assert!(credential.same_target("OWNER/VAULT", "Notes"));
        assert!(!credential.same_target("owner/vault", "notes"));
    }

    #[test]
    fn oauth_keyring_store_round_trips_metadata_without_the_token() {
        let mut credential = GithubCredential {
            auth_kind: GithubAuthKind::OAuthKeyring,
            account_id: Some(42),
            credential_ref: Some("local-keyring-id".to_owned()),
            token: "oauth-test-secret".to_owned(),
            ..GithubCredential::default()
        };
        let text = credential.to_toml().unwrap();
        assert!(!text.contains("token"));
        assert!(!text.contains("oauth-test-secret"));
        let debug = format!("{credential:?}");
        assert!(!debug.contains("oauth-test-secret"));
        assert!(!debug.contains("local-keyring-id"));
        credential.token.clear();
        let loaded = GithubCredential::parse(&text).unwrap();
        assert!(loaded.uses_keyring());
        assert!(loaded.is_linked());
        assert_eq!(loaded, credential);

        let missing_ref = GithubCredential::parse(
            "auth_kind = 'oauth_keyring'\ntoken = 'unexpected-token'\ncredential_ref = ''",
        )
        .unwrap();
        assert!(missing_ref.token.is_empty());
        assert!(!missing_ref.is_linked());
    }

    #[test]
    fn a_missing_file_content_is_an_unlinked_credential_on_main() {
        let credential = GithubCredential::parse("").unwrap();
        assert!(!credential.is_linked());
        assert_eq!(credential.branch, "main");
        assert_eq!(credential.repository, "");
        assert_eq!(credential.last_synced_at, None);
    }

    #[test]
    fn debug_never_shows_the_token() {
        let credential = GithubCredential {
            token: "gho_secret_value".to_owned(),
            ..GithubCredential::default()
        };
        let debug = format!("{credential:?}");
        assert!(!debug.contains("gho_secret_value"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
    }

    #[test]
    fn a_parse_error_never_quotes_the_token_line() {
        let error = GithubCredential::parse("token = gho_secret_value_unquoted\n")
            .expect_err("an unquoted value is not TOML");
        assert!(!error.to_string().contains("gho_secret_value"), "{error}");
    }

    #[test]
    fn text_that_is_not_toml_is_reported() {
        assert!(matches!(
            GithubCredential::parse("this is not = [ toml"),
            Err(ConfigError::Parse(_))
        ));
    }

    #[test]
    fn an_empty_branch_falls_back_to_main() {
        let credential = GithubCredential::parse("branch = \"\"").unwrap();
        assert_eq!(credential.branch, "main");
    }
}
