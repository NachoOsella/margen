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

/// The permissions the token has on a repository, as GitHub reports them.
///
/// This is account metadata for the setup wizard. It is not a guarantee about a later call: the
/// token can be revoked or narrowed, and a missing object means GitHub did not report
/// permissions, not that every action fails.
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
    /// The token's permissions; `None` when GitHub did not report them.
    #[serde(default)]
    pub permissions: Option<Permissions>,
}
