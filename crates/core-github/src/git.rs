//! The Git Data API resources this crate reads and writes.

use serde::{Deserialize, Serialize};

/// A reference to another Git object, as the API nests it inside refs and commits.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct GitObject {
    /// The object's SHA-1.
    pub sha: String,
    /// The object type the API reported: `commit`, `tree`, `blob` or `tag`.
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    /// The API URL of the object.
    #[serde(default)]
    pub url: Option<String>,
}

/// A branch ref, as returned by a read or an update.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct GitRef {
    /// The full ref name, such as `refs/heads/main`.
    #[serde(rename = "ref")]
    pub name: String,
    /// The commit the ref points at.
    pub object: GitObject,
}

impl GitRef {
    /// The commit SHA.
    pub fn commit_sha(&self) -> &str {
        &self.object.sha
    }
}

/// A commit and its tree and parents.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct CommitInfo {
    /// The commit SHA.
    pub sha: String,
    /// The message, as written.
    #[serde(default)]
    pub message: String,
    /// The root tree of the commit; pass its SHA as `base_tree`.
    pub tree: GitObject,
    /// The parents, empty for a root commit.
    #[serde(default)]
    pub parents: Vec<GitObject>,
}

impl CommitInfo {
    /// The root tree SHA.
    pub fn tree_sha(&self) -> &str {
        &self.tree.sha
    }

    /// The parent SHAs, in order.
    pub fn parent_shas(&self) -> Vec<&str> {
        self.parents
            .iter()
            .map(|parent| parent.sha.as_str())
            .collect()
    }
}

/// One commit that touched a path, as a note's history lists it.
///
/// The commits API nests the message and the author under `commit`; this is the flattened view a
/// history panel needs. The author fields are optional because a commit can carry an author
/// GitHub does not report.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(from = "PathCommitBody")]
pub struct PathCommit {
    /// The commit SHA. Pass it to [`GithubClient::get_file_at_ref`] to read the note as it was.
    ///
    /// [`GithubClient::get_file_at_ref`]: crate::GithubClient::get_file_at_ref
    pub sha: String,
    /// The commit message, as written.
    pub message: String,
    /// The Git author's name, when GitHub reported one.
    pub author_name: Option<String>,
    /// The author date as the API's ISO 8601 timestamp, such as `2026-11-29T10:00:00Z`.
    pub date: Option<String>,
}

#[derive(Deserialize)]
struct PathCommitBody {
    sha: String,
    commit: PathCommitDetails,
}

#[derive(Deserialize)]
struct PathCommitDetails {
    #[serde(default)]
    message: String,
    #[serde(default)]
    author: Option<PathCommitAuthor>,
}

#[derive(Deserialize)]
struct PathCommitAuthor {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

impl From<PathCommitBody> for PathCommit {
    fn from(body: PathCommitBody) -> Self {
        let (author_name, date) = match body.commit.author {
            Some(author) => (author.name, author.date),
            None => (None, None),
        };
        Self {
            sha: body.sha,
            message: body.commit.message,
            author_name,
            date,
        }
    }
}

/// A tree, recursively listed when fetched through [`GithubClient::get_tree`].
///
/// [`GithubClient::get_tree`]: crate::GithubClient::get_tree
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Tree {
    /// The tree SHA.
    pub sha: String,
    /// The entries, in the API's order. The API calls the array `tree`.
    #[serde(rename = "tree", default)]
    pub entries: Vec<TreeEntry>,
    /// Whether GitHub capped the listing because the tree is too large. A truncated tree is
    /// incomplete: walk subtrees instead of trusting the listing.
    #[serde(default)]
    pub truncated: bool,
}

/// One entry of a tree.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct TreeEntry {
    /// The path relative to the vault root, as Git stores it.
    pub path: String,
    /// The file mode Git recorded, such as `100644` for a regular file.
    pub mode: String,
    /// The object type: `blob`, `tree` or `commit`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The object SHA; the blob SHA of a file.
    pub sha: String,
    /// The blob size in bytes, when the API reports it for a recursive listing.
    #[serde(default)]
    pub size: Option<u64>,
}

impl TreeEntry {
    /// Whether the entry is a file.
    pub fn is_blob(&self) -> bool {
        self.kind == "blob"
    }

    /// Whether the entry is a submodule pointer, which the vault does not use.
    pub fn is_submodule(&self) -> bool {
        self.kind == "commit"
    }
}

/// The decoded contents of a blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    /// The blob SHA.
    pub sha: String,
    /// The raw bytes, base64 decoded.
    pub content: Vec<u8>,
}

/// The response of a blob creation.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct CreatedObject {
    pub sha: String,
}

/// One entry of a tree creation request.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NewTreeEntry {
    /// The path relative to the repository root.
    pub path: String,
    /// The file mode; `100644` for a regular file.
    pub mode: String,
    /// The object type; `blob` for a file.
    #[serde(rename = "type")]
    pub kind: String,
    /// The blob SHA. `null` deletes the path from the base tree.
    pub sha: Option<String>,
}

impl NewTreeEntry {
    /// Adds or replaces a file with the given blob SHA.
    pub fn file(path: impl Into<String>, sha: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            mode: "100644".to_owned(),
            kind: "blob".to_owned(),
            sha: Some(sha.into()),
        }
    }

    /// Deletes a path from the base tree.
    ///
    /// The Git Data API deletes with `sha: null` on the path; the mode and type are informational
    /// but GitHub's documented example includes them.
    pub fn delete(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            mode: "100644".to_owned(),
            kind: "blob".to_owned(),
            sha: None,
        }
    }
}

/// The body of a tree creation request.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NewTree {
    /// The tree the entries apply to. `None` starts an empty tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_tree: Option<String>,
    /// The entries to add, replace or delete.
    pub tree: Vec<NewTreeEntry>,
}

/// The body of a commit creation request.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NewCommit {
    /// The commit message.
    pub message: String,
    /// The root tree SHA.
    pub tree: String,
    /// The parent commit SHAs; empty for a root commit.
    pub parents: Vec<String>,
}

/// One change in a batch commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// Create or replace a file with these bytes.
    Write {
        /// Path relative to the repository root.
        path: String,
        /// The whole new contents.
        content: Vec<u8>,
    },
    /// Remove a file.
    Delete {
        /// Path relative to the repository root.
        path: String,
    },
}

impl FileChange {
    /// A write change.
    pub fn write(path: impl Into<String>, content: impl Into<Vec<u8>>) -> Self {
        Self::Write {
            path: path.into(),
            content: content.into(),
        }
    }

    /// A delete change.
    pub fn delete(path: impl Into<String>) -> Self {
        Self::Delete { path: path.into() }
    }

    /// The path the change touches.
    pub fn path(&self) -> &str {
        match self {
            Self::Write { path, .. } | Self::Delete { path } => path,
        }
    }
}

/// A blob created by a batch commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobWrite {
    /// The path the blob belongs to.
    pub path: String,
    /// The blob SHA, which the sync state records as the last synced version.
    pub sha: String,
}

/// One batch of file changes to commit to a branch.
///
/// The caller groups changes that belong in one commit; the client turns them into the blob,
/// tree, commit and ref calls the [sync guide](docs/sync.md) describes. An empty repository has
/// no branch to build on: initialize it first with
/// [`GithubClient::initialize_empty_repo`](crate::GithubClient::initialize_empty_repo).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// The branch to move, with or without the `refs/heads/` prefix.
    pub branch: String,
    /// The commit the batch builds on.
    pub parent: String,
    /// The commit message.
    pub message: String,
    /// The changes, applied in order.
    pub changes: Vec<FileChange>,
}

impl Batch {
    /// A batch on an existing commit.
    pub fn new(
        branch: impl Into<String>,
        parent: impl Into<String>,
        message: impl Into<String>,
        changes: Vec<FileChange>,
    ) -> Self {
        Self {
            branch: branch.into(),
            parent: parent.into(),
            message: message.into(),
            changes,
        }
    }
}

/// What a batch commit produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchOutcome {
    /// The new commit SHA.
    pub commit: String,
    /// The new root tree SHA.
    pub tree: String,
    /// The blob created for each written path, in change order. Deleted paths have no blob.
    pub blobs: Vec<BlobWrite>,
    /// The ref after the update, which is the point at which GitHub accepted the batch.
    pub git_ref: GitRef,
}

/// The first commit of an empty repository, created through the Contents API.
///
/// The repository's default branch now exists and points at this commit; subsequent batches
/// build on it like any other commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialCommit {
    /// The commit SHA that seeds the branch.
    pub commit: String,
    /// The root tree SHA of that commit.
    pub tree: String,
}
