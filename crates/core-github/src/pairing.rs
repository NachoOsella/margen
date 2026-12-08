//! Whether a credential may travel to Margen Web through the pairing QR code, and how the link
//! that carries it is built and read.
//!
//! The desktop may hold a token that reaches more than the vault repository, and the pairing
//! guide forbids handing such a token to a browser. A fine-grained token scoped to the vault
//! reports no classic scopes; an OAuth token from the device flow carries at least `repo`, which
//! reaches every private repository the account can see. The check here reads the token's scopes
//! and its write access to one repository, and reports the first reason pairing must not happen.
//!
//! [`PairingPayload`] is the link itself: `token`, `repo` and `branch` travel in the URL fragment,
//! percent-encoded, so the browser never sends them to the page's server. The token never appears
//! in the address before the `#`, in a query string, or in an error message.

use std::fmt;

use crate::Repo;
use crate::account::RepoInfo;
use crate::repo::validate_ref_part;
use crate::token::Token;
use crate::url::encode_query;

/// Where the desktop sends a paired browser when the environment names no other address.
pub const DEFAULT_MARGEN_WEB_URL: &str = "https://nachoosella.github.io/margen/vault/";

/// What a pairing-scope check proved about a credential.
///
/// [`PairingScopeReport::SafeSingleRepo`] is the only answer that allows an automatic transfer
/// without asking the person to confirm a broader grant. The other answers keep the token on the
/// desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingScopeReport {
    /// A fine-grained token that can push to a private repository.
    ///
    /// A fine-grained token reports an empty `X-OAuth-Scopes` header, because its access comes
    /// from permissions rather than classic scopes. The API does not list the repositories the
    /// token can reach, so this proves the grant is not classic and can write here; the person
    /// must still have scoped the token to the vault.
    SafeSingleRepo,
    /// A classic OAuth or personal access token, whose scopes are repository-wide.
    ///
    /// The vector lists the scopes GitHub reported, in its order. No classic scope is limited to
    /// one private repository, so pairing needs a fine-grained token instead.
    BroadClassicScopes(Vec<String>),
    /// The token can read the repository but not push to it, so a paired browser could not save.
    MissingWritePermission,
    /// The repository is public. Notes are private, and sync refuses a public repository unless
    /// the person confirms it explicitly.
    PublicRepository,
}

impl PairingScopeReport {
    /// Whether the credential may travel to Margen Web without a confirmation.
    pub fn is_safe(&self) -> bool {
        matches!(self, Self::SafeSingleRepo)
    }

    /// Classifies one repository answer. Public is the first reason, because a public repository
    /// is refused whatever the token could do; write access comes next, and a classic token is
    /// broad even when it can push.
    pub(crate) fn classify(scopes: Vec<String>, info: &RepoInfo) -> Self {
        if !info.private {
            return Self::PublicRepository;
        }
        if !info.permissions.is_some_and(|permissions| permissions.push) {
            return Self::MissingWritePermission;
        }
        if !scopes.is_empty() {
            return Self::BroadClassicScopes(scopes);
        }
        Self::SafeSingleRepo
    }
}

/// Why a pairing link could not be built or read.
///
/// No variant carries a token, a URL or a fragment: a message about a credential that may be
/// secret is exactly where a credential must not be copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingError {
    /// The base address is not https, or is plain http somewhere other than loopback.
    InvalidBaseUrl,
    /// The fragment is not the `token`, `repo` and `branch` fields this client writes.
    InvalidFragment,
    /// The fragment does not name one of the three fields.
    MissingField(&'static str),
    /// The `repo` value is not an `owner/name` repository.
    InvalidRepo,
    /// The `branch` value is not a branch Git accepts.
    InvalidBranch,
    /// The `token` value is empty.
    EmptyToken,
    /// The `branch` value is empty.
    EmptyBranch,
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBaseUrl => {
                f.write_str("the pairing address must be https, or http on localhost")
            }
            Self::InvalidFragment => f.write_str("the pairing link is malformed"),
            Self::MissingField(field) => {
                write!(f, "the pairing link has no {field:?} field")
            }
            Self::InvalidRepo => {
                f.write_str("the pairing link does not name an owner/name repository")
            }
            Self::InvalidBranch => f.write_str("the pairing link does not name a valid branch"),
            Self::EmptyToken => f.write_str("the pairing link carries no token"),
            Self::EmptyBranch => f.write_str("the pairing link names no branch"),
        }
    }
}

impl std::error::Error for PairingError {}

/// The credential and target one pairing link carries to Margen Web.
///
/// [`Debug`] redacts the token, so a payload can pass through a log without leaking it.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingPayload {
    /// The credential the browser stores.
    pub token: Token,
    /// The vault repository.
    pub repo: Repo,
    /// The branch sync reads and writes.
    pub branch: String,
}

impl fmt::Debug for PairingPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingPayload")
            .field("token", &self.token)
            .field("repo", &self.repo)
            .field("branch", &self.branch)
            .finish()
    }
}

impl PairingPayload {
    /// The percent-encoded `token`, `repo` and `branch` fields, without the leading `#`.
    pub fn to_fragment(&self) -> String {
        format!(
            "token={}&repo={}&branch={}",
            encode_query(self.token.expose()),
            encode_query(&self.repo.slug()),
            encode_query(&self.branch)
        )
    }

    /// The address that opens Margen Web and hands it this credential.
    ///
    /// The fields always travel after `#`: a fragment stays in the browser, so the page's server
    /// and its logs never see the token. The base address is validated first, because a link is
    /// only as private as the page that reads it.
    pub fn to_url(&self, base_url: &str) -> Result<String, PairingError> {
        let base = valid_base_url(base_url)?;
        Ok(format!("{base}#{}", self.to_fragment()))
    }

    /// Reads a fragment written by [`PairingPayload::to_fragment`].
    ///
    /// A leading `#` is optional, so the caller can pass either the stored fragment or the whole
    /// address. `+` stays a literal plus: the fields are percent-encoded per RFC 3986, not form
    /// encoded.
    pub fn parse_fragment(fragment: &str) -> Result<Self, PairingError> {
        let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
        if fragment.trim().is_empty() {
            return Err(PairingError::InvalidFragment);
        }
        let mut token = None;
        let mut repo = None;
        let mut branch = None;
        for pair in fragment.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = decode_fragment_part(value).ok_or(PairingError::InvalidFragment)?;
            let key = decode_fragment_part(key).ok_or(PairingError::InvalidFragment)?;
            match key.as_str() {
                // The first occurrence wins, so a second `token` cannot overwrite the one the
                // desktop wrote.
                "token" if token.is_none() => token = Some(value),
                "repo" if repo.is_none() => repo = Some(value),
                "branch" if branch.is_none() => branch = Some(value),
                _ => {}
            }
        }
        let token = token.ok_or(PairingError::MissingField("token"))?;
        let repo = repo.ok_or(PairingError::MissingField("repo"))?;
        let branch = branch.ok_or(PairingError::MissingField("branch"))?;
        if token.is_empty() {
            return Err(PairingError::EmptyToken);
        }
        let repo = Repo::parse(&repo).map_err(|_| PairingError::InvalidRepo)?;
        if branch.is_empty() {
            return Err(PairingError::EmptyBranch);
        }
        validate_ref_part(&branch).map_err(|_| PairingError::InvalidBranch)?;
        Ok(Self {
            token: Token::new(token),
            repo,
            branch,
        })
    }
}

/// Checks the address a pairing link opens before the token is appended to it.
///
/// Only https and loopback http are accepted: a plain-http page on the network would put the
/// token on the wire, and the loopback addresses exist for the local build of Margen Web.
pub fn validate_base_url(base_url: &str) -> Result<(), PairingError> {
    valid_base_url(base_url).map(|_| ())
}

fn valid_base_url(base_url: &str) -> Result<&str, PairingError> {
    let base = base_url.trim();
    if base.is_empty()
        || base.chars().any(|c| c.is_control() || c.is_whitespace())
        || base.contains('?')
        || base.contains('#')
    {
        return Err(PairingError::InvalidBaseUrl);
    }
    if let Some(rest) = base.strip_prefix("https://") {
        let authority = rest.split('/').next().unwrap_or_default();
        if !authority.is_empty() && !authority.starts_with(':') {
            return Ok(base);
        }
        return Err(PairingError::InvalidBaseUrl);
    }
    if let Some(rest) = base.strip_prefix("http://")
        && is_loopback(rest)
    {
        return Ok(base);
    }
    Err(PairingError::InvalidBaseUrl)
}

/// Whether an `http://` authority is `localhost`, `127.0.0.1` or `[::1]`, with an optional port
/// and path.
fn is_loopback(rest: &str) -> bool {
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| {
        let Some(tail) = rest.strip_prefix(host) else {
            return false;
        };
        if tail.is_empty() {
            return true;
        }
        if let Some(tail) = tail.strip_prefix(':') {
            let (port, path) = tail.split_once('/').unwrap_or((tail, ""));
            let port_valid = !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
            return port_valid && !path.starts_with('/');
        }
        // `//host` would read as another authority, not as a path.
        tail.starts_with('/') && !tail.starts_with("//")
    })
}

/// Reads one percent-encoded fragment field.
///
/// `%XX` is decoded per RFC 3986 and `+` stays a literal plus, because the encoder never writes a
/// `+` for a space. A truncated or non-hex escape, or a decoded byte sequence that is not UTF-8,
/// makes the whole fragment invalid.
fn decode_fragment_part(value: &str) -> Option<String> {
    if !value.contains('%') {
        return Some(value.to_owned());
    }
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        let high = hex_digit(*bytes.get(index + 1)?)?;
        let low = hex_digit(*bytes.get(index + 2)?)?;
        decoded.push(high << 4 | low);
        index += 3;
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Splits the comma separated `X-OAuth-Scopes` header.
///
/// A fine-grained token sends the header empty, and some transports drop an empty header, so a
/// missing value and an empty one both mean "no classic scopes".
pub(crate) fn parse_scopes(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Permissions;

    fn info(private: bool, push: Option<bool>) -> RepoInfo {
        RepoInfo {
            name: "vault".to_owned(),
            full_name: "margen/vault".to_owned(),
            private,
            default_branch: "main".to_owned(),
            archived: false,
            disabled: false,
            owner_login: None,
            permissions: push.map(|push| Permissions {
                admin: false,
                push,
                pull: true,
            }),
        }
    }

    #[test]
    fn the_scope_header_is_split_and_trimmed() {
        assert_eq!(parse_scopes(None), Vec::<String>::new());
        assert_eq!(parse_scopes(Some("")), Vec::<String>::new());
        assert_eq!(
            parse_scopes(Some("repo, workflow")),
            vec!["repo".to_owned(), "workflow".to_owned()]
        );
        assert_eq!(
            parse_scopes(Some("repo, ,  read:org ")),
            vec!["repo".to_owned(), "read:org".to_owned()]
        );
    }

    #[test]
    fn only_a_writable_private_repository_without_classic_scopes_is_safe() {
        assert_eq!(
            PairingScopeReport::classify(Vec::new(), &info(true, Some(true))),
            PairingScopeReport::SafeSingleRepo
        );
        assert_eq!(
            PairingScopeReport::classify(vec!["repo".to_owned()], &info(true, Some(true))),
            PairingScopeReport::BroadClassicScopes(vec!["repo".to_owned()])
        );
        assert_eq!(
            PairingScopeReport::classify(Vec::new(), &info(true, Some(false))),
            PairingScopeReport::MissingWritePermission
        );
        assert_eq!(
            PairingScopeReport::classify(Vec::new(), &info(true, None)),
            PairingScopeReport::MissingWritePermission
        );
        assert_eq!(
            PairingScopeReport::classify(vec!["repo".to_owned()], &info(false, Some(false))),
            PairingScopeReport::PublicRepository,
            "a public repository is refused whatever the token can do"
        );
    }

    #[test]
    fn an_oauth_repo_grant_never_passes_the_pairing_gate() {
        let scopes = parse_scopes(Some("repo"));
        let report = PairingScopeReport::classify(scopes, &info(true, Some(true)));
        assert_eq!(
            report,
            PairingScopeReport::BroadClassicScopes(vec!["repo".into()])
        );
        assert!(!report.is_safe());
    }

    fn payload() -> PairingPayload {
        PairingPayload {
            token: Token::new("ghp_secret/&=?% value"),
            repo: Repo::parse("margen/vault").expect("a repository"),
            branch: "feat/sync#1-ñ".to_owned(),
        }
    }

    #[test]
    fn a_fragment_round_trips_reserved_characters_and_unicode() {
        let payload = payload();
        let fragment = payload.to_fragment();
        assert!(fragment.starts_with("token="), "{fragment}");
        assert!(
            !fragment.contains("ghp_secret/&=?% value"),
            "the token is encoded: {fragment}"
        );
        assert_eq!(
            PairingPayload::parse_fragment(&fragment),
            Ok(payload.clone())
        );
        assert_eq!(
            PairingPayload::parse_fragment(&format!("#{fragment}")),
            Ok(payload),
            "a leading # is optional"
        );
    }

    #[test]
    fn the_fragment_names_all_three_fields_in_a_fixed_order() {
        let fragment = PairingPayload {
            token: Token::new("abc"),
            repo: Repo::parse("margen/vault").expect("a repository"),
            branch: "main".to_owned(),
        }
        .to_fragment();
        assert_eq!(fragment, "token=abc&repo=margen%2Fvault&branch=main");
    }

    #[test]
    fn a_plus_stays_a_literal_plus() {
        let payload = PairingPayload {
            token: Token::new("a+b"),
            repo: Repo::parse("margen/vault").expect("a repository"),
            branch: "main".to_owned(),
        };
        assert_eq!(
            PairingPayload::parse_fragment(&payload.to_fragment()),
            Ok(payload)
        );
    }

    #[test]
    fn debug_and_display_never_carry_the_token() {
        let payload = payload();
        let debug = format!("{payload:?}");
        assert!(debug.contains("Token(<redacted>)"), "{debug}");
        assert!(!debug.contains("ghp_secret"), "{debug}");
        assert!(!format!("{}", payload.token).contains("ghp_secret"));
        for error in [
            PairingError::InvalidBaseUrl,
            PairingError::InvalidFragment,
            PairingError::MissingField("token"),
            PairingError::InvalidRepo,
            PairingError::InvalidBranch,
            PairingError::EmptyToken,
            PairingError::EmptyBranch,
        ] {
            let text = format!("{error} {error:?}");
            assert!(!text.contains("ghp_secret"), "{text}");
        }
    }

    #[test]
    fn the_link_keeps_the_token_after_the_hash_and_never_in_a_query() {
        let payload = payload();
        let url = payload
            .to_url(DEFAULT_MARGEN_WEB_URL)
            .expect("a valid base address");
        assert!(url.starts_with("https://nachoosella.github.io/margen/vault/#token="));
        let (head, fragment) = url.split_once('#').expect("a fragment");
        assert!(!head.contains('?'), "{head}");
        assert!(!head.contains("ghp_secret"), "{head}");
        assert_eq!(
            PairingPayload::parse_fragment(fragment),
            Ok(payload),
            "the whole address keeps the credential in the fragment"
        );
    }

    #[test]
    fn only_https_and_loopback_http_are_valid_base_urls() {
        for base in [
            "https://margen.app/",
            "https://example.com/margen",
            "http://localhost",
            "http://localhost:8000/",
            "http://localhost:8000/margen/",
            "http://127.0.0.1:5173/",
            "http://[::1]:8080/",
        ] {
            assert_eq!(validate_base_url(base), Ok(()), "{base}");
        }
        for base in [
            "",
            "   ",
            "margen.app",
            "ftp://margen.app/",
            "http://example.com/",
            "http://localhost.evil.com/",
            "http://127.0.0.1.evil.com/",
            "https://",
            "https:///path",
            "https://margen.app/?x=1",
            "https://margen.app/#token=abc",
            "https://margen app/",
        ] {
            assert_eq!(
                validate_base_url(base),
                Err(PairingError::InvalidBaseUrl),
                "{base}"
            );
            assert_eq!(
                payload().to_url(base),
                Err(PairingError::InvalidBaseUrl),
                "{base}"
            );
        }
    }

    #[test]
    fn a_missing_or_empty_field_is_rejected() {
        assert_eq!(
            PairingPayload::parse_fragment("repo=margen%2Fvault&branch=main"),
            Err(PairingError::MissingField("token"))
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&branch=main"),
            Err(PairingError::MissingField("repo"))
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&repo=margen%2Fvault"),
            Err(PairingError::MissingField("branch"))
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=&repo=margen%2Fvault&branch=main"),
            Err(PairingError::EmptyToken)
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&repo=margen%2Fvault&branch="),
            Err(PairingError::EmptyBranch)
        );
        assert_eq!(
            PairingPayload::parse_fragment(""),
            Err(PairingError::InvalidFragment)
        );
        assert_eq!(
            PairingPayload::parse_fragment("#"),
            Err(PairingError::InvalidFragment)
        );
    }

    #[test]
    fn an_invalid_repository_branch_or_escape_is_rejected() {
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&repo=vault&branch=main"),
            Err(PairingError::InvalidRepo)
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&repo=margen%2Fvault&branch=a%20b"),
            Err(PairingError::InvalidBranch)
        );
        assert_eq!(
            PairingPayload::parse_fragment("token=abc&repo=margen%2Fvault&branch=ma%ZZin"),
            Err(PairingError::InvalidFragment)
        );
        assert_eq!(
            PairingPayload::parse_fragment("to%6Ben=abc&repo=margen%2Fvault&branch=main"),
            Ok(PairingPayload {
                token: Token::new("abc"),
                repo: Repo::parse("margen/vault").expect("a repository"),
                branch: "main".to_owned(),
            })
        );
    }

    #[test]
    fn the_first_field_wins_and_unknown_fields_are_ignored() {
        let payload = PairingPayload::parse_fragment(
            "token=first&token=second&repo=margen%2Fvault&branch=main&extra=1",
        )
        .expect("a valid fragment");
        assert_eq!(payload.token.expose(), "first");
    }
}
