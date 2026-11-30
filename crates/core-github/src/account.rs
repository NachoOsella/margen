//! The authenticated user and repository metadata the setup wizard reads.

use serde::Deserialize;

/// The user the token authenticates as.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct User {
    /// The login name.
    pub login: String,
    /// The numeric account id.
    pub id: u64,
    /// The display name, when the profile has one.
    #[serde(default)]
    pub name: Option<String>,
}

/// The permissions the token has on a repository.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct Permissions {
    /// Whether the token can change repository settings.
    pub admin: bool,
    /// Whether the token can push to the repository.
    pub push: bool,
    /// Whether the token can read from the repository.
    pub pull: bool,
}

/// A repository and the token's permissions on it.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct RepoInfo {
    /// The repository name.
    pub name: String,
    /// `owner/name`.
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// The default branch.
    pub default_branch: String,
    /// The token's permissions, when GitHub reports them.
    #[serde(default)]
    pub permissions: Option<Permissions>,
}

impl RepoInfo {
    /// Whether the token can write to the repository, so a batch commit is worth attempting.
    ///
    /// A missing permissions object means GitHub did not report one, not that the token cannot
    /// push; the caller learns the truth from the first ref update.
    pub fn can_push(&self) -> bool {
        self.permissions.is_none_or(|permissions| permissions.push)
    }
}
