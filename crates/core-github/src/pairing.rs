//! Whether a credential may travel to Margen Web through the pairing QR code.
//!
//! The desktop may hold a token that reaches more than the vault repository, and the pairing
//! guide forbids handing such a token to a browser. A fine-grained token scoped to the vault
//! reports no classic scopes; an OAuth token from the device flow carries at least `repo`, which
//! reaches every private repository the account can see. The check here reads the token's scopes
//! and its write access to one repository, and reports the first reason pairing must not happen.

use crate::account::RepoInfo;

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
}
