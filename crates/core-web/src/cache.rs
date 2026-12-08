//! The browser cache: one async interface over IndexedDB in the browser and memory in tests.
//!
//! The cache keeps two kinds of data. The `"meta"` store holds small records: the signed-in
//! session, the sync state, and the base contents of the last synced version of each path (for
//! three-way merges). The `"files"` store holds the vault itself, one entry per path. `clear_all`
//! wipes both, so signing out removes credentials and cached notes together.
//!
//! The trait follows the same pattern as `core_github::HttpClient`: futures are not declared
//! `Send`, because the wasm runtime is single-threaded and a `!Send` backend (a future IndexedDB
//! wrapper over `wasm_bindgen_futures`) must be usable.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Mutex;

use core_github::{Repo, Token};
use core_sync::SyncState;
use serde::{Deserialize, Serialize, ser::SerializeStruct};

/// Something the cache could not do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheError {
    /// The storage is not available, such as IndexedDB refused in a private window.
    Unavailable(String),
    /// A read or write below the cache failed.
    Io(String),
    /// Stored bytes are not the format the caller expects.
    Codec(String),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(detail) => write!(f, "the browser cache is unavailable: {detail}"),
            Self::Io(detail) => write!(f, "the browser cache failed: {detail}"),
            Self::Codec(detail) => write!(f, "the cached data is unreadable: {detail}"),
        }
    }
}

impl std::error::Error for CacheError {}

/// Key-value storage shared by the web store and the study engine.
///
/// The `meta` methods address small records such as the session and the sync state; the `file`
/// methods address the vault contents. Both stores are wiped together by
/// [`clear_all`](Self::clear_all).
#[allow(async_fn_in_trait)]
pub trait CacheBackend {
    /// Reads a meta record, or `None` when the key is absent.
    async fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>, CacheError>;
    /// Writes a meta record.
    async fn put_meta(&self, key: &str, value: &[u8]) -> Result<(), CacheError>;
    /// Removes a meta record.
    async fn delete_meta(&self, key: &str) -> Result<(), CacheError>;
    /// Reads a vault file, or `None` when the path is absent.
    async fn get_file(&self, path: &str) -> Result<Option<Vec<u8>>, CacheError>;
    /// Writes a vault file.
    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), CacheError>;
    /// Removes a vault file.
    async fn delete_file(&self, path: &str) -> Result<(), CacheError>;
    /// Lists every cached vault path, sorted.
    async fn list_files(&self) -> Result<Vec<String>, CacheError>;
    /// Reads cached files in bulk; backends can avoid a transaction per file.
    async fn read_files(&self) -> Result<BTreeMap<String, Vec<u8>>, CacheError> {
        let mut files = BTreeMap::new();
        for path in self.list_files().await? {
            if let Some(bytes) = self.get_file(&path).await? {
                files.insert(path, bytes);
            }
        }
        Ok(files)
    }
    /// Reads selected meta records in bulk, omitting missing keys.
    async fn read_meta(&self, keys: &[String]) -> Result<BTreeMap<String, Vec<u8>>, CacheError> {
        let mut records = BTreeMap::new();
        for key in keys {
            if let Some(bytes) = self.get_meta(key).await? {
                records.insert(key.clone(), bytes);
            }
        }
        Ok(records)
    }
    /// Removes every meta record and every cached file. Sign-out relies on this.
    async fn clear_all(&self) -> Result<(), CacheError>;
}

/// The meta key that holds the signed-in session.
pub const SESSION_META_KEY: &str = "session";
/// The meta key that holds the sync state and pending local changes.
pub const SYNC_META_KEY: &str = "sync";
/// Prefix of the meta keys that hold the last synced bytes of a path, for three-way merges.
pub const BASE_META_PREFIX: &str = "base:";

/// The meta key of the last synced bytes of `path`.
pub fn base_meta_key(path: &str) -> String {
    format!("{BASE_META_PREFIX}{path}")
}

/// A cache that lives only in memory, for native tests and headless previews.
///
/// The inner maps sit in a `Mutex` so the cache works on a multithreaded native test runtime
/// and on the single-threaded wasm runtime alike. No method awaits while holding the lock.
#[derive(Debug, Default)]
pub struct MemoryCache {
    inner: Mutex<MemoryCacheInner>,
}

#[derive(Clone, Debug, Default)]
struct MemoryCacheInner {
    meta: BTreeMap<String, Vec<u8>>,
    files: BTreeMap<String, Vec<u8>>,
}

impl Clone for MemoryCache {
    fn clone(&self) -> Self {
        Self {
            inner: Mutex::new(
                self.inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            ),
        }
    }
}

impl MemoryCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }
}

#[allow(async_fn_in_trait)]
impl CacheBackend for MemoryCache {
    async fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>, CacheError> {
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .meta
            .get(key)
            .cloned())
    }

    async fn put_meta(&self, key: &str, value: &[u8]) -> Result<(), CacheError> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .meta
            .insert(key.to_owned(), value.to_vec());
        Ok(())
    }

    async fn delete_meta(&self, key: &str) -> Result<(), CacheError> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .meta
            .remove(key);
        Ok(())
    }

    async fn get_file(&self, path: &str) -> Result<Option<Vec<u8>>, CacheError> {
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .files
            .get(path)
            .cloned())
    }

    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), CacheError> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .files
            .insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }

    async fn delete_file(&self, path: &str) -> Result<(), CacheError> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .files
            .remove(path);
        Ok(())
    }

    async fn list_files(&self) -> Result<Vec<String>, CacheError> {
        Ok(self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .files
            .keys()
            .cloned()
            .collect())
    }

    async fn clear_all(&self) -> Result<(), CacheError> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.meta.clear();
        inner.files.clear();
        Ok(())
    }
}

/// How the browser authenticates to the vault.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebAuthMode {
    #[default]
    LegacyPat,
    OAuthCookie,
}

/// The signed-in session persisted in the cache. Cookie sessions persist only metadata.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct WebSession {
    /// `owner/name` of the vault repository.
    pub repo_slug: String,
    /// Branch to sync, for example `main`.
    pub branch: String,
    /// The fine-grained token, scoped to the vault repository. Unused for OAuth.
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub auth_mode: WebAuthMode,
    #[serde(default)]
    pub account_id: Option<u64>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub service_origin: Option<String>,
}

impl WebSession {
    /// A session for `repo` and `branch` under `token`.
    pub fn new(repo: &Repo, branch: String, token: &Token, login: Option<String>) -> Self {
        let mut session = Self::legacy_pat(repo, branch, token);
        session.login = login;
        session
    }

    pub fn legacy_pat(repo: &Repo, branch: String, token: &Token) -> Self {
        Self {
            repo_slug: repo.slug(),
            branch,
            token: token.expose().to_owned(),
            auth_mode: WebAuthMode::LegacyPat,
            account_id: None,
            login: None,
            service_origin: None,
        }
    }

    /// Session metadata for a vault authenticated by a same-origin cookie.
    /// An empty origin uses paths relative to the current origin.
    pub fn oauth(
        repo: &Repo,
        branch: String,
        login: String,
        account_id: u64,
        service_origin: String,
    ) -> Self {
        Self {
            repo_slug: repo.slug(),
            branch,
            token: String::new(),
            auth_mode: WebAuthMode::OAuthCookie,
            account_id: Some(account_id),
            login: Some(login),
            service_origin: Some(service_origin.trim_end_matches('/').to_owned()),
        }
    }

    pub fn is_oauth(&self) -> bool {
        self.auth_mode == WebAuthMode::OAuthCookie
    }

    pub fn same_target(&self, repo: &Repo, branch: &str) -> bool {
        self.repo_slug.eq_ignore_ascii_case(&repo.slug()) && self.branch == branch
    }

    /// Prefer stable GitHub account IDs. Old PAT records only had the login.
    pub fn same_account(&self, account_id: Option<u64>, login: Option<&str>) -> bool {
        match (self.account_id, account_id) {
            (Some(old), Some(new)) => old == new,
            _ => self
                .login
                .as_deref()
                .zip(login)
                .is_some_and(|(old, new)| !old.is_empty() && old.eq_ignore_ascii_case(new)),
        }
    }

    /// The repository the session syncs.
    pub fn repo(&self) -> Repo {
        Repo::parse(&self.repo_slug)
            .unwrap_or_else(|_| Repo::new("invalid", "invalid").expect("fallback parts are valid"))
    }

    /// The credential the transport uses.
    pub fn token(&self) -> Token {
        Token::new(if self.is_oauth() { "" } else { &self.token })
    }

    /// Whether the stored coordinates name a usable session (not whether its cookie is live).
    pub fn is_usable(&self) -> bool {
        let has_auth = if self.is_oauth() {
            self.account_id.is_some() && self.service_origin.is_some()
        } else {
            !self.token.is_empty()
        };
        has_auth && !self.branch.is_empty() && Repo::parse(&self.repo_slug).is_ok()
    }
}

impl Serialize for WebSession {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state =
            serializer.serialize_struct("WebSession", if self.is_oauth() { 6 } else { 7 })?;
        state.serialize_field("repo_slug", &self.repo_slug)?;
        state.serialize_field("branch", &self.branch)?;
        state.serialize_field("auth_mode", &self.auth_mode)?;
        state.serialize_field("account_id", &self.account_id)?;
        state.serialize_field("login", &self.login)?;
        state.serialize_field("service_origin", &self.service_origin)?;
        if !self.is_oauth() {
            state.serialize_field("token", &self.token)?;
        }
        state.end()
    }
}

impl fmt::Debug for WebSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSession")
            .field("repo_slug", &self.repo_slug)
            .field("branch", &self.branch)
            .field("token", &"<redacted>")
            .field("auth_mode", &self.auth_mode)
            .field("account_id", &self.account_id)
            .field("login", &self.login)
            .finish()
    }
}

/// Everything the sync engine persists between sessions, under [`SYNC_META_KEY`].
///
/// The `sync_state` records the last synced git blob per path; `dirty_paths` and
/// `deleted_paths` are the local edits the next push sends; `conflict_copies` names the copies
/// a conflicted sync wrote so the UI can offer to resolve them; `etag`, `last_commit` and
/// `last_tree` make the next poll and push cheap; `bases` indexes the meta records of
/// [`BASE_META_PREFIX`] that hold the last synced bytes of each path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSyncMeta {
    /// The last synced git blob of every path, for one repository and branch.
    pub sync_state: SyncState,
    /// Paths with local edits that the next sync pushes.
    pub dirty_paths: BTreeSet<String>,
    /// Paths deleted locally that the next sync removes remotely.
    pub deleted_paths: BTreeSet<String>,
    /// When the last sync finished, in seconds since the Unix epoch.
    pub last_synced_unix: Option<i64>,
    /// Conflict copies written by a previous sync, oldest first.
    pub conflict_copies: Vec<String>,
    /// The ETag of the last ref poll, sent back as `If-None-Match`.
    pub etag: Option<String>,
    /// The commit the last sync ended on, the parent of the next push.
    pub last_commit: Option<String>,
    /// The root tree of `last_commit`.
    pub last_tree: Option<String>,
    /// Index of the stored base blobs: path to the git blob SHA of the stored bytes.
    pub bases: BTreeMap<String, String>,
}

impl Default for WebSyncMeta {
    fn default() -> Self {
        Self {
            sync_state: SyncState::new(),
            dirty_paths: BTreeSet::new(),
            deleted_paths: BTreeSet::new(),
            last_synced_unix: None,
            conflict_copies: Vec::new(),
            etag: None,
            last_commit: None,
            last_tree: None,
            bases: BTreeMap::new(),
        }
    }
}

impl WebSyncMeta {
    /// Serializes, keeping a future format readable by older builds: every field has a default.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(&MetaFile::from(self)).expect("the meta record always serializes")
    }

    /// Deserializes; a missing or unreadable sync state starts over instead of losing the
    /// cache.
    pub fn from_json(bytes: &[u8]) -> Self {
        serde_json::from_slice::<MetaFile>(bytes)
            .map(Self::from)
            .unwrap_or_default()
    }
}

impl Serialize for WebSyncMeta {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        MetaFile::from(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for WebSyncMeta {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from(MetaFile::deserialize(deserializer)?))
    }
}

/// The JSON shape of [`WebSyncMeta`]. The sync state travels as its own JSON document, because
/// `core_sync::SyncState` owns its format and version.
#[derive(Serialize, Deserialize)]
struct MetaFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sync_state: Option<String>,
    #[serde(default)]
    dirty_paths: BTreeSet<String>,
    #[serde(default)]
    deleted_paths: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_synced_unix: Option<i64>,
    #[serde(default)]
    conflict_copies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_tree: Option<String>,
    #[serde(default)]
    bases: BTreeMap<String, String>,
}

impl From<&WebSyncMeta> for MetaFile {
    fn from(meta: &WebSyncMeta) -> Self {
        Self {
            sync_state: meta.sync_state.to_json().ok(),
            dirty_paths: meta.dirty_paths.clone(),
            deleted_paths: meta.deleted_paths.clone(),
            last_synced_unix: meta.last_synced_unix,
            conflict_copies: meta.conflict_copies.clone(),
            etag: meta.etag.clone(),
            last_commit: meta.last_commit.clone(),
            last_tree: meta.last_tree.clone(),
            bases: meta.bases.clone(),
        }
    }
}

impl From<MetaFile> for WebSyncMeta {
    fn from(file: MetaFile) -> Self {
        let sync_state = file
            .sync_state
            .as_deref()
            .and_then(|json| SyncState::from_json(json).ok())
            .unwrap_or_default();
        Self {
            sync_state,
            dirty_paths: file.dirty_paths,
            deleted_paths: file.deleted_paths,
            last_synced_unix: file.last_synced_unix,
            conflict_copies: file.conflict_copies,
            etag: file.etag,
            last_commit: file.last_commit,
            last_tree: file.last_tree,
            bases: file.bases,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_debug_redacts_the_token_and_serde_round_trips() {
        let repo = Repo::parse("owner/vault").unwrap();
        let session = WebSession::new(
            &repo,
            "main".to_owned(),
            &Token::new("github_pat_secret_value"),
            Some("nacho".to_owned()),
        );

        let debug = format!("{session:?}");
        assert!(!debug.contains("github_pat_secret_value"));
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains("owner/vault"));

        let json = serde_json::to_vec(&session).unwrap();
        let restored: WebSession = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored, session);
        assert_eq!(restored.token, "github_pat_secret_value");
        assert!(restored.is_usable());
        assert_eq!(restored.repo().slug(), "owner/vault");
        assert_eq!(restored.token().expose(), "github_pat_secret_value");
    }

    #[test]
    fn meta_round_trips_and_tolerates_an_unreadable_state() {
        use core_sync::SyncTarget;
        use core_vault::VaultPath;

        let mut meta = WebSyncMeta::default();
        meta.sync_state
            .set_target(SyncTarget::new("owner/vault", "main"));
        meta.sync_state
            .set_blob(&VaultPath::new("Notes/One.md").unwrap(), "sha-one");
        meta.dirty_paths.insert("Notes/One.md".to_owned());
        meta.deleted_paths.insert("Notes/Gone.md".to_owned());
        meta.last_synced_unix = Some(1_700_000_000);
        meta.conflict_copies
            .push("Notes/One (conflict 2026-01-05).md".to_owned());
        meta.etag = Some("\"et-1\"".to_owned());
        meta.last_commit = Some("c1".to_owned());
        meta.last_tree = Some("t1".to_owned());
        meta.bases
            .insert("Notes/One.md".to_owned(), "sha-one".to_owned());

        let json = meta.to_json();
        let restored = WebSyncMeta::from_json(&json);
        assert_eq!(restored, meta);

        let empty = WebSyncMeta::from_json(b"not json");
        assert_eq!(empty, WebSyncMeta::default());
    }

    #[test]
    fn memory_cache_holds_and_clears_everything() {
        pollster::block_on(async {
            let cache = MemoryCache::new();
            assert_eq!(cache.list_files().await.unwrap(), Vec::<String>::new());

            cache.put_meta("session", b"token-bytes").await.unwrap();
            cache.put_file("Notes/One.md", b"# One\n").await.unwrap();
            cache.put_file("Notes/Two.md", b"# Two\n").await.unwrap();

            assert_eq!(
                cache.get_meta("session").await.unwrap().unwrap(),
                b"token-bytes"
            );
            assert_eq!(
                cache.get_file("Notes/One.md").await.unwrap().unwrap(),
                b"# One\n"
            );
            assert_eq!(
                cache.list_files().await.unwrap(),
                ["Notes/One.md", "Notes/Two.md"]
            );

            cache.delete_meta("session").await.unwrap();
            cache.delete_file("Notes/One.md").await.unwrap();
            assert!(cache.get_meta("session").await.unwrap().is_none());
            assert_eq!(cache.list_files().await.unwrap(), ["Notes/Two.md"]);

            cache.clear_all().await.unwrap();
            assert!(cache.list_files().await.unwrap().is_empty());
            assert!(cache.get_file("Notes/Two.md").await.unwrap().is_none());
        });
    }

    #[test]
    fn unusable_sessions_are_rejected() {
        for data in [
            r#"{"repo_slug":"owner/vault","branch":"main","token":""}"#,
            r#"{"repo_slug":"not-a-slug","branch":"main","token":"t"}"#,
        ] {
            assert!(
                !serde_json::from_str::<WebSession>(data)
                    .unwrap()
                    .is_usable()
            );
        }
    }

    #[test]
    fn old_pat_records_remain_usable() {
        let data =
            r#"{"repo_slug":"owner/vault","branch":"main","token":"old-pat","login":"Alice"}"#;
        let session: WebSession = serde_json::from_str(data).unwrap();
        assert!(session.is_usable());
        assert_eq!(session.auth_mode, WebAuthMode::LegacyPat);
        assert_eq!(session.token().expose(), "old-pat");
        assert!(session.same_account(None, Some("alice")));
        assert!(session.same_target(&Repo::parse("OWNER/Vault").unwrap(), "main"));
        assert_eq!(serde_json::to_value(&session).unwrap()["token"], "old-pat");
    }

    #[test]
    fn oauth_metadata_never_serializes_a_token() {
        let repo = Repo::parse("owner/vault").unwrap();
        let mut session = WebSession::oauth(&repo, "main".into(), "alice".into(), 42, "".into());
        assert!(session.is_usable());
        assert!(session.token.is_empty());
        session.token = "must-not-persist".into();
        let data = serde_json::to_string(&session).unwrap();
        assert!(!data.contains("token"));
        assert!(!data.contains("must-not-persist"));
        let restored: WebSession = serde_json::from_str(&data).unwrap();
        assert!(restored.is_oauth());
        assert!(restored.same_account(Some(42), Some("renamed")));
        assert!(!restored.same_account(Some(41), Some("alice")));
        assert!(restored.token().expose().is_empty());
    }
}
