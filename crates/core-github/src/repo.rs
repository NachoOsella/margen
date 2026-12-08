use std::fmt;

use crate::error::{GithubError, Result};

/// Owner and name of a GitHub repository, as in `margen/vault`.
///
/// The parts are validated when the value is built, so a repository can be put in an API URL
/// without escaping and cannot smuggle in a different path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Repo {
    owner: String,
    name: String,
}

impl Repo {
    /// Builds a repository from its parts.
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Result<Self> {
        let owner = owner.into();
        let name = name.into();
        validate_part(&owner, &format!("{owner}/{name}"))?;
        validate_part(&name, &format!("{owner}/{name}"))?;
        Ok(Self { owner, name })
    }

    /// Parses `owner/name`.
    pub fn parse(slug: &str) -> Result<Self> {
        let (owner, name) = slug
            .split_once('/')
            .ok_or_else(|| GithubError::InvalidRepoSlug(slug.to_owned()))?;
        if name.contains('/') {
            return Err(GithubError::InvalidRepoSlug(slug.to_owned()));
        }
        Self::new(owner, name)
    }

    /// The owner, a user or an organization.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// The repository name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `owner/name`.
    pub fn slug(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

impl fmt::Display for Repo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// Repository names use letters, digits, `-`, `_` and `.`; anything else would need escaping in
/// the URL path.
pub(crate) fn validate_part(part: &str, slug: &str) -> Result<()> {
    let valid = !part.is_empty()
        && part.len() <= 100
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(GithubError::InvalidRepoSlug(slug.to_owned()))
    }
}

/// Checks a branch name before it becomes a URL path. `url::encode_path` escapes the
/// characters that are legal in a ref but reserved in a URL, such as `#`; the checks here reject
/// names Git itself does not allow.
pub(crate) fn validate_ref_part(branch: &str) -> crate::error::Result<&str> {
    let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
    let valid = !branch.is_empty()
        && branch.len() <= 255
        && !branch.starts_with('/')
        && !branch.ends_with('/')
        && !branch.ends_with('.')
        && !branch.contains("//")
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch.ends_with(".lock")
        && branch != "@"
        && !branch.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\' | '%' | '\u{7f}')
        });
    if valid {
        Ok(branch)
    } else {
        Err(GithubError::InvalidBranch(branch.to_owned()))
    }
}

/// Checks a path before it becomes a request value. A vault path is relative to the repository
/// root and is never empty: an empty `path` parameter would ask GitHub for the whole history
/// instead of one note's.
pub(crate) fn validate_path(path: &str) -> Result<&str> {
    if path.is_empty() {
        Err(GithubError::InvalidPath(path.to_owned()))
    } else {
        Ok(path)
    }
}
