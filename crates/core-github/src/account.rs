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
    /// Whether the repository was archived.
    #[serde(default)]
    pub archived: bool,
    /// Whether the repository was disabled.
    #[serde(default)]
    pub disabled: bool,
    /// The owner's login when reported separately from the repository name.
    #[serde(default, alias = "owner", deserialize_with = "deserialize_owner")]
    pub owner_login: Option<String>,
}

impl RepoInfo {
    /// The owner login, falling back to the owner portion of `full_name`.
    pub fn owner_name(&self) -> &str {
        self.owner_login
            .as_deref()
            .filter(|owner| !owner.is_empty())
            .unwrap_or_else(|| {
                self.full_name
                    .split_once('/')
                    .map_or("", |(owner, _)| owner)
            })
    }

    /// Whether GitHub reports account-level push or admin permission.
    pub fn can_push(&self) -> bool {
        self.permissions.is_some_and(|p| p.push || p.admin)
    }

    /// Whether the repository is private and active. This does not check write access.
    pub fn is_selectable_private(&self) -> bool {
        self.private && !self.archived && !self.disabled
    }
}

fn deserialize_owner<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Owner {
        Login(String),
        Account { login: String },
    }

    Ok(
        Option::<Owner>::deserialize(deserializer)?.map(|owner| match owner {
            Owner::Login(login) | Owner::Account { login } => login,
        }),
    )
}

/// Active private repositories and discovery diagnostics.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivateRepoList {
    /// Repositories in the order GitHub returned them, including read-only repositories.
    pub repos: Vec<RepoInfo>,
    /// Public repositories omitted from the result.
    pub skipped_public: usize,
    /// Private repositories omitted because they are archived or disabled.
    pub skipped_archived: usize,
    /// GitHub reported that organization policy may have hidden repositories.
    pub org_restricted: bool,
}

/// An explicit request to create an empty, private repository in the user's account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRepoRequest {
    /// The new repository's name, without the owner.
    pub name: String,
    /// An optional repository description.
    pub description: Option<String>,
}
