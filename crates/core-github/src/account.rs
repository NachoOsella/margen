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

/// The authenticated account's access to a repository, as GitHub reports it.
///
/// This is account access, not a token grant: it describes what the account may do on the
/// repository, while a fine-grained token can be narrower than that role. It is metadata for the
/// setup wizard, not a guarantee about a later call; a missing object means GitHub did not report
/// permissions, not that every action fails.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct Permissions {
    /// Whether the account can change repository settings.
    pub admin: bool,
    /// Whether the account can push to the repository.
    pub push: bool,
    /// Whether the account can read from the repository.
    pub pull: bool,
}

/// A repository and the authenticated account's access to it.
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
    /// The account's access to the repository; `None` when GitHub did not report it.
    #[serde(default)]
    pub permissions: Option<Permissions>,
}
