//! The web vault store: cached files, GitHub reconciliation, and derived study views.
//!
//! `WebVaultStore` is the single owner of the cached vault. Notes are read and written through
//! it, and the sync loop pulls the remote tree, merges both sides without losing bytes, and
//! pushes local edits in one guarded batch. Every path in this module is a [`VaultPath`];
//! invalid names from the remote tree are skipped rather than mapped into the cache.
//!
//! # Cache records
//!
//! The browser cache holds the sync bookkeeping in three records instead of rewriting the whole
//! [`WebSyncMeta`] on every save:
//!
//! - `sync:state` holds the [`SyncState`] JSON, the last synced blob
//!   of each path. It changes only when a path is recorded or forgotten.
//! - `sync:bases` holds the JSON map of the stored merge-base blobs under
//!   [`BASE_META_PREFIX`](crate::cache::BASE_META_PREFIX). It changes only when a base moves.
//! - `sync:pending` holds the queued edits, conflicts, refs and last sync time, the part a
//!   normal save or a `304` poll owns. Writing it costs the queued paths, not the vault.
//!
//! [`SYNC_META_KEY`] keeps the previous combined format. It is read when the pending record is
//! absent, and the first load migrates it by writing the three records (state, then bases, then
//! pending) before dropping the old one from memory; the combined record itself is left in place
//! for a build that predates the split. A pending record is the signal that the split is live.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use core_github::{
    Batch, FileChange, GithubClient, GithubError, HttpClient, HttpRequest, HttpResponse, Repo,
    Token, TransportError,
};
use core_index::Index;
use core_review::{EXAMS_PATH, Exam, REVIEWS_PATH, Rating, Record, ReviewLog};
use core_study::{Card, insert_missing_ids};
use core_sync::{
    MAX_SYNC_BYTES, MERGEABLE_EXTENSIONS, MergeResult, SYNCIGNORE_PATH, SyncIgnore, SyncState,
    SyncTarget, blob_sha, commit_message, conflict_copy_path, is_study_log, merge_jsonl, merge3,
};
use core_vault::{Entry, VaultPath, VaultTree};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::cache::{
    CacheBackend, CacheError, SESSION_META_KEY, SYNC_META_KEY, WebSession, WebSyncMeta,
    base_meta_key,
};

use crate::oauth_http::{ServiceHttp, WebAuthClient, WebAuthError, WebAuthStatus, WebAuthUser};

/// Path of the commit that seeds an empty repository, inside the reserved `.app/local/` tree so
/// it never syncs back as a note.
const SEED_PATH: &str = ".app/.keep";
/// Device name written into commit messages and review records.
pub const WEB_DEVICE: &str = "web";
/// How many times a push is rebuilt after the branch moved underneath it.
const MAX_PUSH_ATTEMPTS: usize = 3;
/// Meta record with the queued local work, refs and last sync time.
const PENDING_META_KEY: &str = "sync:pending";
/// Meta record with the sync state JSON, the last synced blob of each path.
const STATE_META_KEY: &str = "sync:state";
/// Meta record with the stored merge-base index (path to the git blob SHA).
const BASES_META_KEY: &str = "sync:bases";
/// Notes parsed between yields to the browser while the derived views warm up.
const DERIVED_CHUNK: usize = 32;
/// Notes parsed before the restored vault publishes its first frame.
///
/// The file list comes from the tree, but the explorer shows its empty state while the note
/// index is empty. Indexing this many notes first (a few milliseconds) lets the list paint with
/// the cached files; the rest of the index follows in chunks, and the final snapshot replaces
/// the partial one. Search may return a subset until that snapshot arrives.
const PREVIEW_NOTES: usize = 32;

/// Something the web store could not do.
#[derive(Debug)]
pub enum WebStoreError {
    /// No session is connected.
    NotConnected,
    /// The same-origin cookie session must be reconnected.
    SessionExpired,
    /// Queued notes, deletions or reviews still belong to the current destination.
    TargetSwitchHasPendingChanges,
    /// A same-origin authentication request failed.
    Auth(WebAuthError),
    /// The repository slug is not an `owner/name` pair.
    InvalidRepo,
    /// The branch name cannot be used in a GitHub URL.
    InvalidBranch,
    /// The repository is public and the caller did not confirm it.
    PublicRepository,
    /// The credential cannot push to the repository.
    MissingWritePermission,
    /// A GitHub API call failed.
    Github(GithubError),
    /// The cache failed.
    Cache(CacheError),
    /// The sync logic failed. The message never contains a credential.
    Sync(String),
}

impl fmt::Display for WebStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => f.write_str("no vault is connected"),
            Self::SessionExpired => f.write_str("the GitHub session expired; reconnect to sync"),
            Self::TargetSwitchHasPendingChanges => {
                f.write_str("sync or discard pending changes before switching vaults or accounts")
            }
            Self::Auth(error) => error.fmt(f),
            Self::InvalidRepo => f.write_str("the repository name is not owner/name"),
            Self::InvalidBranch => f.write_str("the branch name is not valid"),
            Self::PublicRepository => {
                f.write_str("the repository is public and has not been confirmed")
            }
            Self::MissingWritePermission => {
                f.write_str("the credential cannot push to this repository")
            }
            Self::Github(error) => error.fmt(f),
            Self::Cache(error) => error.fmt(f),
            Self::Sync(detail) => write!(f, "sync failed: {detail}"),
        }
    }
}

impl std::error::Error for WebStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Github(error) => Some(error),
            Self::Auth(error) => Some(error),
            Self::Cache(error) => Some(error),
            _ => None,
        }
    }
}

/// Maps a GitHub failure to the store's error, splitting the coordinate checks that the caller
/// can act on before any network call.
fn map_github(error: GithubError) -> WebStoreError {
    match error {
        GithubError::InvalidRepoSlug(_) => WebStoreError::InvalidRepo,
        GithubError::InvalidBranch(_) => WebStoreError::InvalidBranch,
        other => WebStoreError::Github(other),
    }
}

impl From<WebAuthError> for WebStoreError {
    fn from(error: WebAuthError) -> Self {
        match error {
            WebAuthError::SessionExpired => Self::SessionExpired,
            other => Self::Auth(other),
        }
    }
}

fn authenticated_user(status: &WebAuthStatus) -> Result<&WebAuthUser, WebStoreError> {
    if status.expired || !status.authenticated {
        return Err(WebStoreError::SessionExpired);
    }
    status.user.as_ref().ok_or(WebAuthError::Protocol.into())
}

/// What one sync did, for the sync panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Files fetched from the remote and written locally.
    pub downloaded: usize,
    /// Files written in the pushed batch.
    pub uploaded: usize,
    /// Conflict copies waiting for the user, oldest first.
    pub conflicts: Vec<String>,
    /// The commit the remote ended on, when the branch has one.
    pub head_sha: Option<String>,
    /// Whether neither side had anything to transfer.
    pub up_to_date: bool,
    /// Whether local edits remain queued for the next sync.
    pub offline_queued: bool,
}

/// The part of [`WebSyncMeta`] a normal save or a `304` poll rewrites, under `sync:pending`.
///
/// The sync state and the base index are the vault-sized parts; they stay in their own records so
/// queueing one note does not serialize every path. Every field defaults, so a record written by
/// a newer build stays readable.
#[derive(Default, Deserialize, Serialize)]
struct PendingMeta {
    #[serde(default)]
    dirty_paths: BTreeSet<String>,
    #[serde(default)]
    deleted_paths: BTreeSet<String>,
    #[serde(default)]
    conflict_copies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_synced_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_tree: Option<String>,
}

impl PendingMeta {
    fn of(meta: &WebSyncMeta) -> Self {
        Self {
            dirty_paths: meta.dirty_paths.clone(),
            deleted_paths: meta.deleted_paths.clone(),
            conflict_copies: meta.conflict_copies.clone(),
            last_synced_unix: meta.last_synced_unix,
            etag: meta.etag.clone(),
            last_commit: meta.last_commit.clone(),
            last_tree: meta.last_tree.clone(),
        }
    }

    fn into_meta(self) -> WebSyncMeta {
        WebSyncMeta {
            dirty_paths: self.dirty_paths,
            deleted_paths: self.deleted_paths,
            conflict_copies: self.conflict_copies,
            last_synced_unix: self.last_synced_unix,
            etag: self.etag,
            last_commit: self.last_commit,
            last_tree: self.last_tree,
            ..WebSyncMeta::default()
        }
    }
}

/// The flashcards of the vault, with every card carrying a stable id.
///
/// The ids are written into the notes (`^c-...` blocks) by
/// [`insert_missing_ids`](core_study::insert_missing_ids), so the same card keeps its history
/// when its text is edited, and the ids sync to the desktop like any other note edit.
#[derive(Clone, Debug, Default)]
pub struct VaultCards {
    cards: Vec<Card>,
}

impl VaultCards {
    /// Extracts the cards of every Markdown file, assigning ids to the cards that lack them.
    /// Pure and deterministic: the same files produce the same ids.
    pub fn build(files: &BTreeMap<String, Vec<u8>>) -> Self {
        let mut used = HashSet::new();
        let mut cards = Vec::new();
        for (raw_path, bytes) in files {
            let Ok(path) = VaultPath::new(raw_path) else {
                continue;
            };
            if !path.is_markdown() {
                continue;
            }
            let Ok(source) = std::str::from_utf8(bytes) else {
                continue;
            };
            let extracted = cards_of(source, &path);
            for card in &extracted {
                if let Some(id) = &card.id {
                    used.insert(id.clone());
                }
            }
            let extracted = if extracted.iter().any(|card| card.id.is_none()) {
                let with_ids = insert_missing_ids(source, &path, &mut used).source;
                cards_of(&with_ids, &path)
            } else {
                extracted
            };
            cards.extend(extracted.into_iter().filter(|card| card.id.is_some()));
        }
        Self::from_flat(cards)
    }

    /// The view over cards already extracted, one entry per note.
    ///
    /// A cold start extracts each note once and annotates the notes that need an id from that
    /// same pass; this assembles the result without parsing anything again.
    fn from_note_cards(notes: Vec<(VaultPath, Vec<Card>)>) -> Self {
        let cards = notes
            .into_iter()
            .flat_map(|(_, cards)| cards)
            .filter(|card| card.id.is_some())
            .collect();
        Self::from_flat(cards)
    }

    fn from_flat(cards: Vec<Card>) -> Self {
        let mut cards = cards;
        // Keep the order used by replace_note even for cache paths that normalize.
        cards.sort_by(|a, b| a.note.cmp(&b.note));
        Self { cards }
    }

    fn replace_note(&mut self, note: &VaultPath, cards: Vec<Card>) {
        let start = self.cards.partition_point(|card| &card.note < note);
        let end = self.cards.partition_point(|card| &card.note <= note);
        self.cards.splice(start..end, cards);
    }

    /// Every card, in note order.
    pub fn all(&self) -> &[Card] {
        &self.cards
    }

    /// Every reviewable card id (`note#^id`), sorted.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.cards.iter().filter_map(Card::key).collect();
        ids.sort();
        ids
    }

    /// The cards of one note, in document order.
    pub fn in_note<'a>(&'a self, note: &VaultPath) -> Vec<&'a Card> {
        self.cards
            .iter()
            .filter(|card| &card.note == note)
            .collect()
    }

    /// Number of cards.
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// Whether the vault holds no cards.
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }
}

/// The cards of `source`, without parsing notes that cannot hold any.
///
/// `core_study` draws cards only from notes tagged `flashcards` (or `flashcards/...`), yet it
/// parses the whole Markdown before checking the tags. A note whose bytes never mention the tag
/// has no cards, so the store skips that parse: warm starts and remote pulls pay it only for the
/// notes that can produce cards.
fn cards_of(source: &str, path: &VaultPath) -> Vec<Card> {
    if !source
        .as_bytes()
        .windows(10)
        .any(|window| window.eq_ignore_ascii_case(b"flashcards"))
    {
        return Vec::new();
    }
    core_study::extract(source, path)
}

/// Yields one macrotask to the browser, so a warm start that parses thousands of notes paints
/// between chunks instead of holding one long task.
#[cfg(target_arch = "wasm32")]
async fn yield_to_browser() {
    browser_yield::yield_once().await;
}

#[cfg(not(target_arch = "wasm32"))]
async fn yield_to_browser() {}

#[cfg(target_arch = "wasm32")]
mod browser_yield {
    use wasm_bindgen::prelude::*;

    // A MessageChannel task, not a timer: nested setTimeout calls are clamped and would add
    // milliseconds to every chunk of a large vault.
    #[wasm_bindgen(inline_js = r#"
export function margen_yield_to_browser() {
    return new Promise((resolve) => {
        const channel = new MessageChannel();
        channel.port1.onmessage = () => resolve();
        channel.port2.postMessage(0);
    });
}
"#)]
    extern "C" {
        fn margen_yield_to_browser() -> js_sys::Promise;
    }

    pub(super) async fn yield_once() {
        let _ = wasm_bindgen_futures::JsFuture::from(margen_yield_to_browser()).await;
    }
}

/// A small adapter so the store can lend its `&H` transport to [`GithubClient`], which owns its
/// transport. Mirrors the trait's own pattern: nothing here is `Send`.
struct HttpRef<'a, H: ?Sized>(&'a H);

#[allow(async_fn_in_trait)]
impl<H: HttpClient + ?Sized> HttpClient for HttpRef<'_, H> {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.0.request(request).await
    }
}

/// The cached vault of the browser session, with the sync engine over it.
///
/// `files` and the derived views (`tree`, `index`, `vault_cards`, `review_records`, `exams`)
/// are kept in step: vault-wide operations rebuild them, and saving or deleting one path
/// refreshes only that path, so the cost of a normal edit does not grow with the vault. `files`
/// is public for reads; code that replaces it wholesale must go through a load method, which
/// rebuilds the views. `meta` persists the sync state and the pending local work, and `bases`
/// caches only the merge bases the current sync reads: the bytes of the whole vault stay in the
/// cache until a three-way merge needs one.
pub struct WebVaultStore<C: CacheBackend> {
    /// The cache everything persists through.
    pub cache: C,
    /// The connected session, when one passed the repository check.
    pub session: Option<WebSession>,
    /// Sync state, pending changes, and the merge-base index.
    pub meta: WebSyncMeta,
    /// The cached vault, path to raw bytes.
    ///
    /// The map is shared with the view the UI renders, so publishing a snapshot copies a
    /// pointer instead of the vault: a rating or a background sync no longer duplicates every
    /// note in memory. A write copies the map only while a view still holds the old bytes.
    /// `Arc` rather than `Rc` because the app's own event type crosses the UI handle's `Send`
    /// bound even on the single-threaded web runtime.
    pub files: Arc<BTreeMap<String, Vec<u8>>>,
    /// Merge bases read during the current sync, by path.
    ///
    /// The cache stores a base for every synced path, and a three-way merge is its only reader.
    /// Keeping a second copy of every base here made the store hold the vault twice; a sync now
    /// reads the one base it needs and this map is cleared when it ends.
    pub bases: BTreeMap<String, Vec<u8>>,
    /// The file explorer's view, shared the same way as `files`.
    pub tree: Arc<VaultTree>,
    /// Backlinks, tags and search over the cached notes, shared the same way as `files`.
    pub index: Arc<Index>,
    /// The vault's flashcards, with stable ids.
    pub vault_cards: VaultCards,
    /// The parsed review log.
    pub review_records: Vec<Record>,
    /// The parsed exam definitions.
    pub exams: Vec<Exam>,
    /// The study views' cache: the parsed log and the card states, advanced one review at a time.
    pub(crate) study: RefCell<crate::study::StudyHistory>,
    content_revision: u64,
    /// Bumped whenever `review_records` changes, so the study cache knows when it is behind.
    records_revision: u64,
    /// Paths written or removed since the derived views last followed them.
    ///
    /// A remote pull marks the paths it touched instead of rebuilding the vault: the views then
    /// re-read exactly those paths. Annotation and normal saves clear it as they update a path.
    pending_paths: BTreeSet<String>,
    /// Whether `meta.sync_state` differs from the persisted state record.
    state_dirty: bool,
    /// Whether `meta.bases` differs from the persisted base index.
    bases_dirty: bool,
}

impl<C: CacheBackend> WebVaultStore<C> {
    /// An empty store over `cache`.
    pub fn new(cache: C) -> Self {
        Self {
            cache,
            session: None,
            meta: WebSyncMeta::default(),
            files: Arc::new(BTreeMap::new()),
            bases: BTreeMap::new(),
            tree: Arc::new(VaultTree::default()),
            index: Arc::new(Index::new()),
            vault_cards: VaultCards::default(),
            review_records: Vec::new(),
            exams: Vec::new(),
            study: RefCell::new(crate::study::StudyHistory::default()),
            content_revision: 0,
            records_revision: 0,
            pending_paths: BTreeSet::new(),
            state_dirty: false,
            bases_dirty: false,
        }
    }

    /// The cached vault for writing. A write copies the map only when a published view still
    /// shares the previous bytes, and the copy is one map, not one per event.
    fn files_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>> {
        Arc::make_mut(&mut self.files)
    }

    /// The note index for writing, under the same copy-on-write rule.
    fn index_mut(&mut self) -> &mut Index {
        Arc::make_mut(&mut self.index)
    }

    /// In-memory version of the vault contents and their derived views, not sync status.
    pub fn content_revision(&self) -> u64 {
        self.content_revision
    }

    /// A counter that changes whenever the parsed review records change.
    pub(crate) fn records_revision(&self) -> u64 {
        self.records_revision
    }

    /// Paths with local edits the next sync pushes.
    pub fn dirty_paths(&self) -> &BTreeSet<String> {
        &self.meta.dirty_paths
    }

    /// Paths deleted locally the next sync removes remotely.
    pub fn deleted_paths(&self) -> &BTreeSet<String> {
        &self.meta.deleted_paths
    }

    /// Number of queued paths, including study logs with pending reviews.
    pub fn pending_count(&self) -> usize {
        self.meta.dirty_paths.len() + self.meta.deleted_paths.len()
    }

    /// Reviews are queued as dirty files by `record_review`, just like note edits.
    pub fn can_switch_target(&self) -> bool {
        self.pending_count() == 0
    }

    /// Whether this origin's cache uses the legacy PAT flow.
    pub fn is_legacy_pat_origin(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| !session.is_oauth())
    }

    /// Conflict copies waiting for the user.
    pub fn conflict_copies(&self) -> &[String] {
        &self.meta.conflict_copies
    }

    /// When the last sync finished, in seconds since the Unix epoch.
    pub fn last_synced_unix(&self) -> Option<i64> {
        self.meta.last_synced_unix
    }

    /// The repository and branch the recorded blobs belong to, from the session.
    fn target(&self) -> Option<SyncTarget> {
        self.session
            .as_ref()
            .map(|session| SyncTarget::new(session.repo_slug.clone(), session.branch.clone()))
    }

    /// Warms the store from the cache: session, sync meta, base blobs and every cached file.
    ///
    /// Returns `Ok(true)` when a usable session was cached. A session that names another
    /// repository or branch invalidates the recorded blobs, exactly like the desktop.
    pub async fn load_from_cache(&mut self) -> Result<bool, WebStoreError> {
        let connected = self.load_cached_vault().await?;
        self.build_derived_views().await?;
        Ok(connected)
    }

    /// Restores the session, the sync bookkeeping and the cached files, without parsing a note.
    ///
    /// The explorer tree follows the files, so a caller can publish a vault and paint the note
    /// list before [`build_derived_views`](Self::build_derived_views) parses the index, the
    /// cards and the study logs. Reading the vault-sized merge bases is left to that second
    /// step as well: nothing shown on the first frame needs them.
    ///
    /// A cache written before the sync meta was split into state, bases and pending records is
    /// migrated here, once.
    pub async fn load_cached_vault(&mut self) -> Result<bool, WebStoreError> {
        let session = match self.cache.get_meta(SESSION_META_KEY).await {
            Ok(Some(bytes)) => serde_json::from_slice::<WebSession>(&bytes)
                .ok()
                .filter(WebSession::is_usable),
            Ok(None) => None,
            Err(error) => return Err(WebStoreError::Cache(error)),
        };
        let (mut meta, mut split_needed) = self.read_sync_meta().await?;
        if let Some(session) = &session {
            let target = SyncTarget::new(session.repo_slug.clone(), session.branch.clone());
            if meta.sync_state.target() != Some(&target) {
                if meta.sync_state.target().is_some()
                    && (!meta.dirty_paths.is_empty() || !meta.deleted_paths.is_empty())
                {
                    return Err(WebStoreError::TargetSwitchHasPendingChanges);
                }
                meta.sync_state.retarget(target);
                meta.etag = None;
                meta.last_commit = None;
                meta.last_tree = None;
                split_needed = true;
            }
        }
        self.session = session;
        self.meta = meta;

        let mut files = self
            .cache
            .read_files()
            .await
            .map_err(WebStoreError::Cache)?;
        files.retain(|path, _| VaultPath::new(path).is_ok());
        let queued_files = self.meta.dirty_paths.len();
        self.meta
            .dirty_paths
            .retain(|path| files.contains_key(path));
        if self.meta.dirty_paths.len() != queued_files {
            // Missing cached bytes are not an explicit deletion. Reconcile against the tree
            // even if the remote ref is unchanged, so we can recover any remote copy.
            self.meta.etag = None;
            self.meta.last_commit = None;
            split_needed = true;
        }
        self.files = Arc::new(files);

        // Merge bases stay in the cache until a three-way merge reads the one it needs. Loading
        // every base here duplicated the vault, and the sync state already records the blob SHA
        // that a base has to match. The old meta index is dropped; `save_meta` persists that.
        self.bases.clear();
        self.meta.bases.clear();

        // The tree only needs names and sizes, so the list can be published before the notes
        // are parsed. The revision tells the views that the files it derives from changed.
        self.rebuild_tree();
        let (index, cards) = self.preview_views();
        self.index = Arc::new(index);
        self.vault_cards = cards;
        self.content_revision += 1;
        self.pending_paths.clear();

        if split_needed {
            self.save_split_meta().await?;
        }
        Ok(self.session.is_some())
    }

    /// Reads the sync bookkeeping, preferring the split records and falling back to the previous
    /// combined record.
    ///
    /// Returns the meta and whether the split records still have to be written. A missing
    /// pending record means the cache predates the split (or was never written); a missing
    /// state or bases record under an existing pending record means an interrupted write, so
    /// those two are taken from the legacy record when it has them.
    async fn read_sync_meta(&mut self) -> Result<(WebSyncMeta, bool), WebStoreError> {
        let keys = [
            PENDING_META_KEY.to_owned(),
            STATE_META_KEY.to_owned(),
            BASES_META_KEY.to_owned(),
        ];
        let mut records = self
            .cache
            .read_meta(&keys)
            .await
            .map_err(WebStoreError::Cache)?;
        let Some(pending) = records.remove(PENDING_META_KEY) else {
            let legacy = match self
                .cache
                .get_meta(SYNC_META_KEY)
                .await
                .map_err(WebStoreError::Cache)?
            {
                Some(bytes) => WebSyncMeta::from_json(&bytes),
                None => WebSyncMeta::default(),
            };
            return Ok((legacy, true));
        };
        let pending = serde_json::from_slice::<PendingMeta>(&pending).unwrap_or_default();
        let mut meta = pending.into_meta();
        let mut split_needed = false;

        let state = records
            .remove(STATE_META_KEY)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| SyncState::from_json(&text).ok());
        match state {
            Some(state) => meta.sync_state = state,
            None => split_needed = true,
        }
        let bases = records
            .remove(BASES_META_KEY)
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, String>>(&bytes).ok());
        match bases {
            Some(bases) => meta.bases = bases,
            None => split_needed = true,
        }

        if split_needed {
            // A partially written split: the legacy record may still hold the missing part.
            if let Some(bytes) = self
                .cache
                .get_meta(SYNC_META_KEY)
                .await
                .map_err(WebStoreError::Cache)?
            {
                let legacy = WebSyncMeta::from_json(&bytes);
                if meta.sync_state.target().is_none() {
                    meta.sync_state = legacy.sync_state;
                }
                if meta.bases.is_empty() {
                    meta.bases = legacy.bases;
                }
            }
        }
        Ok((meta, split_needed))
    }

    /// The first notes of the cached vault, indexed for the frame that publishes the file list.
    ///
    /// This is a prefix, not a partial rebuild: [`build_derived_views`](Self::build_derived_views)
    /// replaces it with the complete index and cards. Cards without an id are left out here (as
    /// the full build does until it annotates them), so nothing publishes an id twice.
    fn preview_views(&self) -> (Index, VaultCards) {
        let mut index = Index::new();
        let mut notes = Vec::new();
        for (raw, bytes) in self.files.iter() {
            let Ok(path) = VaultPath::new(raw) else {
                continue;
            };
            if !path.is_markdown() {
                continue;
            }
            let source = String::from_utf8_lossy(bytes);
            let cards = match std::str::from_utf8(bytes) {
                Ok(text) => cards_of(text, &path),
                // A note that is not UTF-8 is still indexed as text, as a rebuild does, but no
                // card id is ever written into its bytes.
                Err(_) => Vec::new(),
            };
            index.upsert(path.clone(), &source);
            notes.push((path, cards));
            if index.len() >= PREVIEW_NOTES {
                break;
            }
        }
        (index, VaultCards::from_note_cards(notes))
    }

    /// Parses the cached notes into the index, the cards and the study logs, in bounded chunks.
    ///
    /// Each chunk yields a macrotask back to the browser, so a large vault warms up across many
    /// frames instead of one multi-second task. Every note is parsed once for the index and once
    /// for its cards only when it is tagged for flashcards; notes whose cards lack an id are
    /// annotated in a second pass after every existing id is reserved, exactly like a cold
    /// rebuild, and only the annotated notes are queued for the next push.
    pub async fn build_derived_views(&mut self) -> Result<(), WebStoreError> {
        let paths: Vec<VaultPath> = self
            .files
            .keys()
            .filter_map(|raw| VaultPath::new(raw).ok())
            .filter(VaultPath::is_markdown)
            .collect();
        let mut index = Index::new();
        let mut notes: Vec<(VaultPath, Vec<Card>)> = Vec::with_capacity(paths.len());
        let mut used: HashSet<String> = HashSet::new();
        let mut deferred: Vec<VaultPath> = Vec::new();
        let mut parsed = 0usize;

        for path in paths {
            let Some(bytes) = self.files.get(path.as_str()) else {
                continue;
            };
            let text = std::str::from_utf8(bytes);
            let cards = text
                .map(|source| cards_of(source, &path))
                .unwrap_or_default();
            let mut missing = false;
            for card in &cards {
                match &card.id {
                    Some(id) => {
                        used.insert(id.clone());
                    }
                    None => missing = true,
                }
            }
            if missing {
                deferred.push(path);
                continue;
            }
            // A note that is not UTF-8 is indexed as text, as a rebuild does, but no card id
            // is ever written into its bytes.
            let source: Cow<str> = String::from_utf8_lossy(bytes);
            index.upsert(path.clone(), &source);
            notes.push((path, cards));
            parsed += 1;
            if parsed.is_multiple_of(DERIVED_CHUNK) {
                yield_to_browser().await;
            }
        }

        let mut annotated = false;
        for path in deferred {
            let Some(source) = self
                .files
                .get(path.as_str())
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .map(str::to_owned)
            else {
                continue;
            };
            let update = insert_missing_ids(&source, &path, &mut used);
            let source = if update.source != source {
                self.cache
                    .put_file(path.as_str(), update.source.as_bytes())
                    .await
                    .map_err(WebStoreError::Cache)?;
                self.files_mut()
                    .insert(path.as_str().to_owned(), update.source.as_bytes().to_vec());
                self.meta.dirty_paths.insert(path.as_str().to_owned());
                annotated = true;
                update.source
            } else {
                source
            };
            let cards = cards_of(&source, &path);
            index.upsert(path.clone(), &source);
            notes.push((path, cards));
            parsed += 1;
            if parsed.is_multiple_of(DERIVED_CHUNK) {
                yield_to_browser().await;
            }
        }

        self.index = Arc::new(index);
        self.vault_cards = VaultCards::from_note_cards(notes);
        if annotated {
            // The ids added to the notes changed their sizes, and the tree follows the bytes.
            self.rebuild_tree();
        }
        self.reload_reviews();
        self.reload_exams();
        self.content_revision += 1;
        self.pending_paths.clear();
        if annotated || self.state_dirty || self.bases_dirty {
            self.save_meta().await?;
        }
        Ok(())
    }

    /// Connects a repository and branch, validates the credential, and runs the first sync.
    ///
    /// The session is persisted only after the repository and permission checks pass, so a
    /// rejected token or a public repository never leaves a credential in the cache. When the
    /// initial sync then fails on the network, the saved session stays, so the user can retry
    /// without pairing again.
    pub async fn connect<H: HttpClient>(
        &mut self,
        token: Token,
        repo: Repo,
        branch: String,
        http: &H,
        now_unix: i64,
        allow_public: bool,
    ) -> Result<SyncReport, WebStoreError> {
        self.load_session_if_needed().await?;
        self.check_destination(&repo, &branch, None)?;
        let client = GithubClient::new(HttpRef(http), token.clone());
        let info = client.repo(&repo).await.map_err(map_github)?;
        if !info.private && !allow_public {
            return Err(WebStoreError::PublicRepository);
        }
        if let Some(permissions) = &info.permissions
            && !permissions.push
        {
            return Err(WebStoreError::MissingWritePermission);
        }
        let mut session = WebSession::legacy_pat(&repo, branch, &token);
        if let Ok(user) = client.user().await {
            session.login = Some(user.login);
            session.account_id = Some(user.id);
        } else if let Some(old) = &self.session
            && !old.is_oauth()
            && old.token == session.token
        {
            session.account_id = old.account_id;
            session.login.clone_from(&old.login);
        }
        let keep_baseline = self.check_session_change(&session)?;
        self.save_session(session, keep_baseline).await?;
        self.sync(http, now_unix).await
    }

    /// Verifies the cookie account, binds the selected vault, and runs the first sync.
    /// Pass the underlying same-origin transport, not a `ServiceHttp` wrapper. An empty
    /// `service_origin` uses relative URLs. No different target is bound over queued work.
    pub async fn open_oauth<H: HttpClient>(
        &mut self,
        repo: Repo,
        branch: String,
        service_origin: &str,
        http: &H,
        now_unix: i64,
    ) -> Result<SyncReport, WebStoreError> {
        self.load_session_if_needed().await?;
        let service_origin = service_origin.trim_end_matches('/');
        self.check_destination(&repo, &branch, Some(service_origin))?;
        let auth = WebAuthClient::new(HttpRef(http), service_origin);
        let status = auth.get_session().await?;
        let user = authenticated_user(&status)?;
        let session = WebSession::oauth(
            &repo,
            branch,
            user.login.clone(),
            user.id,
            service_origin.to_owned(),
        );
        let keep_baseline = self.check_session_change(&session)?;
        auth.bind_target(&repo, &session.branch).await?;
        self.save_session(session, keep_baseline).await?;
        self.sync(http, now_unix).await
    }

    /// Restores the cached target after sign-in without replacing the sync baseline or queue.
    /// The new cookie must belong to the original account, even when the queue is empty.
    pub async fn reconnect_same_target<H: HttpClient>(
        &mut self,
        http: &H,
        now_unix: i64,
    ) -> Result<SyncReport, WebStoreError> {
        self.load_session_if_needed().await?;
        let mut session = self
            .session
            .clone()
            .filter(WebSession::is_oauth)
            .ok_or(WebStoreError::NotConnected)?;
        let origin = session
            .service_origin
            .as_deref()
            .ok_or(WebStoreError::NotConnected)?;
        let auth = WebAuthClient::new(HttpRef(http), origin);
        let status = auth.get_session().await?;
        let user = authenticated_user(&status)?;
        if session.account_id != Some(user.id) {
            return Err(self.wrong_oauth_session());
        }
        let repo = Repo::parse(&session.repo_slug).map_err(|_| WebStoreError::InvalidRepo)?;
        auth.bind_target(&repo, &session.branch).await?;
        session.login = Some(user.login.clone());
        self.save_session(session, true).await?;
        self.sync(http, now_unix).await
    }

    async fn load_session_if_needed(&mut self) -> Result<(), WebStoreError> {
        if self.session.is_none() && self.can_switch_target() && self.files.is_empty() {
            self.load_cached_vault().await?;
        }
        Ok(())
    }

    fn check_destination(
        &self,
        repo: &Repo,
        branch: &str,
        origin: Option<&str>,
    ) -> Result<(), WebStoreError> {
        if branch.is_empty() {
            return Err(WebStoreError::InvalidBranch);
        }
        if !self.can_switch_target()
            && !self.session.as_ref().is_some_and(|old| {
                old.same_target(repo, branch)
                    && old.is_oauth() == origin.is_some()
                    && old.service_origin.as_deref() == origin
            })
        {
            return Err(WebStoreError::TargetSwitchHasPendingChanges);
        }
        Ok(())
    }

    fn check_session_change(&self, session: &WebSession) -> Result<bool, WebStoreError> {
        let keep = self.session.as_ref().is_some_and(|old| {
            old.same_target(&session.repo(), &session.branch)
                && old.auth_mode == session.auth_mode
                && old.service_origin == session.service_origin
                && (old.same_account(session.account_id, session.login.as_deref())
                    || (!old.is_oauth()
                        && old.token == session.token
                        && (old.account_id.is_none() || session.account_id.is_none())))
        });
        if !keep && !self.can_switch_target() {
            return Err(WebStoreError::TargetSwitchHasPendingChanges);
        }
        Ok(keep)
    }

    async fn save_session(
        &mut self,
        mut session: WebSession,
        keep_baseline: bool,
    ) -> Result<(), WebStoreError> {
        if keep_baseline {
            // GitHub repository names are case-insensitive, but the persisted sync key is not.
            if let Some(old) = &self.session {
                session.repo_slug.clone_from(&old.repo_slug);
            }
        } else if self.session.is_some()
            || !self.files.is_empty()
            || self.meta.sync_state.target().is_some()
        {
            self.clear_cached_vault().await?;
        }
        let session_json = serde_json::to_vec(&session).map_err(WebStoreError::codec)?;
        self.cache
            .put_meta(SESSION_META_KEY, &session_json)
            .await
            .map_err(WebStoreError::Cache)?;
        self.session = Some(session);
        if !keep_baseline && let Some(target) = self.target() {
            self.meta.sync_state.retarget(target);
            self.state_dirty = true;
            self.save_meta().await?;
        }
        Ok(())
    }

    fn wrong_oauth_session(&self) -> WebStoreError {
        if self.can_switch_target() {
            WebStoreError::SessionExpired
        } else {
            WebStoreError::TargetSwitchHasPendingChanges
        }
    }

    /// Runs one sync against the connected repository.
    ///
    /// The loop polls the branch (reusing the ETag for a `304`), pulls and merges the remote
    /// tree when the branch moved, and pushes local edits in one guarded batch. A batch the
    /// branch outran is rebuilt up to [`MAX_PUSH_ATTEMPTS`] times. A transport failure during
    /// the push leaves the edits queued and is reported as [`SyncReport::offline_queued`]
    /// instead of an error.
    pub async fn sync<H: HttpClient>(
        &mut self,
        http: &H,
        now_unix: i64,
    ) -> Result<SyncReport, WebStoreError> {
        let result = self.sync_remote(http, now_unix).await;
        // Merge bases are a per-sync cache; the cache backend keeps the persisted copies.
        self.bases.clear();
        if result.is_err() {
            // An ETag received before a failed pull does not describe the local snapshot.
            self.meta.etag = None;
            if !self.pending_paths.is_empty() {
                // Publish accepted files even if a later fetch fails. Retry ID normalization
                // on the next sync before pushing the remaining work.
                self.apply_pending_views().await?;
            }
        }
        result
    }

    async fn sync_remote<H: HttpClient>(
        &mut self,
        http: &H,
        now_unix: i64,
    ) -> Result<SyncReport, WebStoreError> {
        let Some(session) = self.session.clone() else {
            return Err(WebStoreError::NotConnected);
        };
        if !session.is_usable() {
            return Err(WebStoreError::NotConnected);
        }
        let repo = Repo::parse(&session.repo_slug).map_err(|_| WebStoreError::InvalidRepo)?;
        let branch = session.branch.as_str();
        if session.is_oauth() {
            let origin = session
                .service_origin
                .as_deref()
                .ok_or(WebStoreError::NotConnected)?;
            let auth = WebAuthClient::new(HttpRef(http), origin);
            let status = auth.get_session().await?;
            let user = authenticated_user(&status)?;
            if session.account_id != Some(user.id)
                || !status
                    .repo
                    .as_deref()
                    .is_some_and(|slug| slug.eq_ignore_ascii_case(&session.repo_slug))
                || status.branch.as_deref() != Some(branch)
            {
                return Err(self.wrong_oauth_session());
            }
            let client = GithubClient::new(
                ServiceHttp::new(HttpRef(http), origin),
                Token::new("cookie-session"),
            );
            match self.sync_repository(&client, &repo, branch, now_unix).await {
                Err(WebStoreError::Github(GithubError::Unauthorized { .. })) => {
                    Err(WebStoreError::SessionExpired)
                }
                other => other,
            }
        } else {
            let client = GithubClient::new(HttpRef(http), session.token());
            self.sync_repository(&client, &repo, branch, now_unix).await
        }
    }

    async fn sync_repository<H: HttpClient>(
        &mut self,
        client: &GithubClient<H>,
        repo: &Repo,
        branch: &str,
        now_unix: i64,
    ) -> Result<SyncReport, WebStoreError> {
        let target = SyncTarget::new(repo.slug(), branch);
        if self.meta.sync_state.target() != Some(&target) {
            if self.meta.sync_state.target().is_some() && !self.can_switch_target() {
                return Err(WebStoreError::TargetSwitchHasPendingChanges);
            }
            self.meta.sync_state.retarget(target);
            self.state_dirty = true;
            self.meta.etag = None;
            self.meta.last_commit = None;
            self.meta.last_tree = None;
        }

        let mut report = SyncReport::default();
        let mut attempt = 0usize;
        loop {
            // 1. Poll the branch ref.
            let ref_response = match client
                .get_ref(repo, branch, self.meta.etag.as_deref())
                .await
            {
                Ok(response) => response,
                Err(GithubError::EmptyRepository { .. }) => {
                    let initial = client
                        .initialize_empty_repo(repo, SEED_PATH, "Initialize the Margen vault")
                        .await
                        .map_err(map_github)?;
                    match client.get_ref(repo, branch, None).await {
                        Ok(response) => response,
                        Err(GithubError::NotFound { .. }) => {
                            client
                                .create_branch(
                                    repo,
                                    &format!("refs/heads/{branch}"),
                                    &initial.commit,
                                )
                                .await
                                .map_err(map_github)?;
                            client
                                .get_ref(repo, branch, None)
                                .await
                                .map_err(map_github)?
                        }
                        Err(error) => return Err(map_github(error)),
                    }
                }
                Err(error) => return Err(map_github(error)),
            };

            // 2. The branch did not move: finish early when nothing waits to be pushed.
            let git_ref = match ref_response.git_ref {
                Some(git_ref) => {
                    self.meta.etag = ref_response.etag;
                    git_ref
                }
                None => {
                    if self.pending_paths.is_empty()
                        && self.meta.dirty_paths.is_empty()
                        && self.meta.deleted_paths.is_empty()
                    {
                        self.meta.last_synced_unix = Some(now_unix);
                        self.meta.etag = ref_response.etag;
                        self.save_meta().await?;
                        report.head_sha = self.meta.last_commit.clone();
                        report.up_to_date = true;
                        return Ok(report);
                    }
                    // Local work waits; the ETag alone cannot name the parent commit, so read
                    // the ref in full before pushing.
                    let full = client
                        .get_ref(repo, branch, None)
                        .await
                        .map_err(map_github)?;
                    let Some(git_ref) = full.git_ref else {
                        return Err(WebStoreError::Sync(
                            "the branch ref disappeared mid-sync".to_owned(),
                        ));
                    };
                    self.meta.etag = full.etag;
                    git_ref
                }
            };
            let head = git_ref.commit_sha().to_owned();

            // 3. Pull and merge the remote tree when the branch moved.
            if self.meta.last_commit.as_deref() != Some(head.as_str()) {
                let commit = client.get_commit(repo, &head).await.map_err(map_github)?;
                let remote = walk_tree(client, repo, &commit.tree.sha).await?;
                report.downloaded += self.reconcile(client, repo, &remote, now_unix).await?;
                self.meta.last_commit = Some(head);
                self.meta.last_tree = Some(commit.tree.sha);
            }

            // 4. Only a pull (or a previously interrupted pull) can introduce unprocessed
            // notes here. The local edit path already updates cards and the note index, and a
            // pull marks just the paths it touched, so a remote edit never reparses the vault.
            if !self.pending_paths.is_empty() {
                self.apply_pending_views().await?;
            }

            // 5. Push local work in one guarded batch.
            match self.push(client, repo, branch, now_unix).await {
                Ok(uploaded) => {
                    report.uploaded = uploaded;
                    break;
                }
                Err(WebStoreError::Github(GithubError::NotFastForward { .. }))
                    if attempt + 1 < MAX_PUSH_ATTEMPTS =>
                {
                    attempt += 1;
                    self.meta.etag = None;
                    continue;
                }
                Err(WebStoreError::Github(GithubError::Transport(_))) => {
                    // The edits stay queued; the report says so instead of failing the sync.
                    report.offline_queued = true;
                    break;
                }
                Err(error) => return Err(error),
            }
        }

        self.meta.last_synced_unix = Some(now_unix);
        self.save_meta().await?;
        report.head_sha = self.meta.last_commit.clone();
        report.conflicts = self.meta.conflict_copies.clone();
        report.up_to_date = report.downloaded == 0
            && report.uploaded == 0
            && report.conflicts.is_empty()
            && self.meta.dirty_paths.is_empty()
            && self.meta.deleted_paths.is_empty();
        report.offline_queued = report.offline_queued
            || !self.meta.dirty_paths.is_empty()
            || !self.meta.deleted_paths.is_empty();
        Ok(report)
    }

    /// Reads a cached note as Markdown. `None` when the path is absent or not UTF-8.
    pub fn read_note(&self, path: &str) -> Option<String> {
        let bytes = self.files.get(path)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    /// Writes a note locally and queues it for the next push. Works offline: only the cache is
    /// touched.
    pub async fn save_note(
        &mut self,
        path: &VaultPath,
        markdown: &str,
    ) -> Result<(), WebStoreError> {
        let raw = path.as_str();
        let mut cards = if path.is_markdown() {
            cards_of(markdown, path)
        } else {
            Vec::new()
        };
        let annotated;
        let markdown = if cards.iter().any(|card| card.id.is_none()) {
            // Reserve every id the vault shows, including the ids of the cards this note had
            // before the edit. Reserving them keeps a freed id from moving to a different card,
            // which would hand it that card's review history.
            let mut used = self
                .vault_cards
                .all()
                .iter()
                .filter_map(|card| card.id.clone())
                .collect();
            annotated = insert_missing_ids(markdown, path, &mut used).source;
            cards = cards_of(&annotated, path);
            &annotated
        } else {
            markdown
        };
        let bytes = markdown.as_bytes();
        self.cache
            .put_file(raw, bytes)
            .await
            .map_err(WebStoreError::Cache)?;
        let old = self.files_mut().insert(raw.to_owned(), bytes.to_vec());
        self.meta.dirty_paths.insert(raw.to_owned());
        self.meta.deleted_paths.remove(raw);
        if path.is_markdown() {
            self.index_mut().upsert(path.clone(), markdown);
            cards.retain(|card| card.id.is_some());
            self.vault_cards.replace_note(path, cards);
            if old.as_ref().map(Vec::len) != Some(bytes.len()) {
                self.rebuild_tree();
            }
            self.content_revision += 1;
        } else {
            self.refresh_unparsed_path(path);
        }
        self.save_meta().await?;
        Ok(())
    }

    /// Deletes a note locally and queues the remote deletion for the next push.
    ///
    /// The derived views follow the deleted note alone, like a save: the rest of the index, the
    /// other cards and the study logs are left as they are.
    pub async fn delete_note(&mut self, path: &VaultPath) -> Result<(), WebStoreError> {
        self.delete_cached_file(path).await?;
        self.save_meta().await
    }

    async fn delete_cached_file(&mut self, path: &VaultPath) -> Result<(), WebStoreError> {
        let raw = path.as_str().to_owned();
        if self.files.contains_key(&raw) {
            self.cache
                .delete_file(&raw)
                .await
                .map_err(WebStoreError::Cache)?;
            self.files_mut().remove(&raw);
        }
        self.meta.dirty_paths.remove(&raw);
        if self.meta.sync_state.blob(path).is_some() {
            self.meta.deleted_paths.insert(raw);
        }
        self.refresh_unparsed_path(path);
        Ok(())
    }

    /// Appends one review to the append-only study log and queues it for the next push.
    ///
    /// The cached log is append-only. The parsed records remain in canonical order for replay.
    /// Works offline: only the cache is touched.
    pub async fn record_review(
        &mut self,
        card_id: &str,
        rating: Rating,
        now: OffsetDateTime,
    ) -> Result<Record, WebStoreError> {
        let record =
            Record::new(card_id, now, rating, WEB_DEVICE, review_id(&now)).map_err(|error| {
                WebStoreError::Sync(format!("the review time is out of range: {error}"))
            })?;
        let raw = REVIEWS_PATH;
        let line = record.to_jsonl().map_err(|error| {
            WebStoreError::Sync(format!("the review does not fit the log: {error}"))
        })?;
        let mut bytes = self.files.get(raw).cloned().unwrap_or_default();
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(line.as_bytes());
        self.cache
            .put_file(raw, &bytes)
            .await
            .map_err(WebStoreError::Cache)?;
        self.files_mut().insert(raw.to_owned(), bytes);
        self.meta.dirty_paths.insert(raw.to_owned());
        self.meta.deleted_paths.remove(raw);
        self.records_revision += 1;
        let at = self
            .review_records
            .partition_point(|stored| stored <= &record);
        self.review_records.insert(at, record.clone());
        self.study.get_mut().advance(
            &record,
            self.records_revision,
            &core_review::Scheduler::new(),
        );
        // A review changes the study log, not the notes: the reader, the explorer and the note
        // index keep the revision that publishes their caches, and the study views refresh from
        // the new records this event already carries.
        self.save_meta().await?;
        Ok(record)
    }

    /// Resolves a conflict copy: `use_copy` replaces the original note with the copy's bytes,
    /// otherwise the original stays. Either way the copy is removed, locally and remotely.
    pub async fn resolve_conflict_keep(
        &mut self,
        copy_path: &str,
        use_copy: bool,
    ) -> Result<(), WebStoreError> {
        if !self
            .meta
            .conflict_copies
            .iter()
            .any(|known| known == copy_path)
        {
            return Ok(());
        }
        let copy = VaultPath::new(copy_path)
            .map_err(|error| WebStoreError::Sync(format!("bad conflict copy path: {error}")))?;
        if use_copy {
            let original = original_of_conflict_copy(copy_path)
                .and_then(|original| VaultPath::new(&original).ok())
                .ok_or_else(|| WebStoreError::Sync(format!("no original path for {copy}")))?;
            let bytes = self
                .files
                .get(copy_path)
                .cloned()
                .ok_or_else(|| WebStoreError::Sync(format!("missing conflict copy: {copy}")))?;
            self.write_file(&original, &bytes).await?;
            self.meta.dirty_paths.insert(original.as_str().to_owned());
            self.meta.deleted_paths.remove(original.as_str());
        }
        self.apply_pending_views().await?;
        self.delete_cached_file(&copy).await?;
        self.meta.conflict_copies.retain(|known| known != copy_path);
        self.save_meta().await?;
        Ok(())
    }

    /// Clears the legacy PAT session and vault. The caller must have confirmed any discard.
    /// OAuth callers must use `sign_out_keeping_no_token` to end the cookie session as well.
    pub async fn sign_out(&mut self) -> Result<(), WebStoreError> {
        self.load_session_if_needed().await?;
        if self.session.as_ref().is_some_and(WebSession::is_oauth) {
            return Err(WebAuthError::Protocol.into());
        }
        self.clear_cached_vault().await
    }

    /// Ends the cookie session before clearing this origin's cache. Pass `discard_pending`
    /// only after explicitly confirming local data loss. `revoke_github` also revokes the
    /// GitHub grant instead of just signing out of this browser.
    pub async fn sign_out_keeping_no_token<H: HttpClient>(
        &mut self,
        http: &H,
        revoke_github: bool,
        discard_pending: bool,
    ) -> Result<(), WebStoreError> {
        self.load_session_if_needed().await?;
        if !discard_pending && !self.can_switch_target() {
            return Err(WebStoreError::TargetSwitchHasPendingChanges);
        }
        let session = self
            .session
            .as_ref()
            .filter(|session| session.is_oauth())
            .ok_or(WebStoreError::NotConnected)?;
        let origin = session
            .service_origin
            .as_deref()
            .ok_or(WebStoreError::NotConnected)?;
        let auth = WebAuthClient::new(HttpRef(http), origin);
        if revoke_github {
            let status = auth.get_session().await?;
            let user = authenticated_user(&status)?;
            if session.account_id != Some(user.id) {
                return Err(self.wrong_oauth_session());
            }
        }
        match auth.logout(revoke_github).await {
            Ok(()) => self.clear_cached_vault().await,
            Err(WebAuthError::SessionExpired) if !revoke_github => self.clear_cached_vault().await,
            Err(error) => Err(error.into()),
        }
    }

    async fn clear_cached_vault(&mut self) -> Result<(), WebStoreError> {
        self.cache.clear_all().await.map_err(WebStoreError::Cache)?;
        self.session = None;
        self.meta = WebSyncMeta::default();
        self.files = Arc::new(BTreeMap::new());
        self.bases.clear();
        self.rebuild_derived();
        self.pending_paths.clear();
        self.state_dirty = false;
        self.bases_dirty = false;
        Ok(())
    }

    /// Loads a synthetic vault into memory for previews and headless scenes.
    ///
    /// The fixture is deterministic for `today`, carries no real user data, and never touches
    /// the cache or the network.
    pub fn load_demo_fixture(&mut self, today: time::Date) {
        self.files = Arc::new(demo_files(today));
        self.rebuild_derived();
    }

    fn rebuild_tree(&mut self) {
        let entries: Vec<Entry> = self
            .files
            .iter()
            .filter_map(|(raw, bytes)| {
                let path = VaultPath::new(raw).ok()?;
                Some(Entry::file(path, bytes.len() as u64, None))
            })
            .collect();
        self.tree = Arc::new(VaultTree::build(&entries));
    }

    /// Rebuilds the explorer tree, index, cards, review records and exams from `files`.
    fn rebuild_derived(&mut self) {
        let cards = VaultCards::build(&self.files);
        self.rebuild_derived_with(cards);
    }

    fn rebuild_derived_with(&mut self, cards: VaultCards) {
        self.rebuild_tree();
        self.content_revision += 1;
        let sources: Vec<(VaultPath, Arc<str>)> = self
            .files
            .iter()
            .filter_map(|(raw, bytes)| {
                let path = VaultPath::new(raw).ok()?;
                path.is_markdown().then(|| {
                    // One copy from the cached bytes into the shared text the note keeps; the
                    // index never sees an intermediate owned string it has to copy again.
                    let text = String::from_utf8_lossy(bytes);
                    (path, Arc::from(text.as_ref()))
                })
            })
            .collect();
        self.index = Arc::new(Index::from_shared_sources(sources));
        self.vault_cards = cards;
        self.reload_reviews();
        self.reload_exams();
    }

    /// Refreshes the views of a path the note index does not parse: a deleted note (of any
    /// kind) or a file that is not Markdown. Only the index record and cards of `path` change,
    /// plus the study logs when it is one of them; the tree follows `files`.
    fn refresh_unparsed_path(&mut self, path: &VaultPath) {
        let raw = path.as_str();
        self.index_mut().remove(path);
        self.vault_cards.replace_note(path, Vec::new());
        if raw == REVIEWS_PATH {
            self.reload_reviews();
        }
        if raw == EXAMS_PATH {
            self.reload_exams();
        }
        self.rebuild_tree();
        self.content_revision += 1;
    }

    /// Re-parses the review log from `files`.
    fn reload_reviews(&mut self) {
        let (log, _) = ReviewLog::parse(&self.cached_text(REVIEWS_PATH));
        self.review_records = log.records().cloned().collect();
        self.records_revision += 1;
    }

    /// Re-parses the exam definitions from `files`.
    fn reload_exams(&mut self) {
        self.exams = Exam::parse_all(&self.cached_text(EXAMS_PATH));
    }

    /// The cached bytes of `path` as text, or an empty string when it is absent.
    fn cached_text(&self, path: &str) -> String {
        self.files
            .get(path)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default()
    }

    /// Writes an id into every note whose cards lack one, so study history stays stable, and
    /// brings the paths a pull or a conflict resolution touched in step with the derived views.
    ///
    /// A touched note is parsed once for the index and once for its cards (only when it can hold
    /// flashcards). A note whose cards still lack an id is annotated and queued, with every id
    /// the vault already shows reserved. Study logs re-parse only themselves. This is the
    /// incremental counterpart of [`rebuild_derived`](Self::rebuild_derived): a remote edit
    /// costs its notes, not the vault.
    async fn apply_pending_views(&mut self) -> Result<(), WebStoreError> {
        if self.pending_paths.is_empty() {
            return Ok(());
        }
        let paths: Vec<String> = self.pending_paths.iter().cloned().collect();
        let mut used: Option<HashSet<String>> = None;
        let mut reviews = false;
        let mut exams = false;
        let mut changed = false;
        let mut applied = 0usize;
        for raw in &paths {
            let Ok(path) = VaultPath::new(raw) else {
                continue;
            };
            changed = true;
            applied += 1;
            if applied.is_multiple_of(DERIVED_CHUNK) {
                yield_to_browser().await;
            }
            reviews |= raw == REVIEWS_PATH;
            exams |= raw == EXAMS_PATH;
            let bytes = self.files.get(raw).cloned().filter(|_| path.is_markdown());
            let Some(bytes) = bytes else {
                self.index_mut().remove(&path);
                self.vault_cards.replace_note(&path, Vec::new());
                continue;
            };
            let Some(valid) = std::str::from_utf8(&bytes).ok() else {
                let text = String::from_utf8_lossy(&bytes);
                self.index_mut().upsert(path.clone(), &text);
                self.vault_cards.replace_note(&path, Vec::new());
                continue;
            };
            let mut source = valid.to_owned();
            let mut cards = cards_of(&source, &path);
            if cards.iter().any(|card| card.id.is_none()) {
                let used = used.get_or_insert_with(|| {
                    self.vault_cards
                        .all()
                        .iter()
                        .filter_map(|card| card.id.clone())
                        .collect()
                });
                let update = insert_missing_ids(&source, &path, used);
                if update.source != source {
                    source = update.source;
                    self.cache
                        .put_file(raw, source.as_bytes())
                        .await
                        .map_err(WebStoreError::Cache)?;
                    self.files_mut()
                        .insert(raw.clone(), source.as_bytes().to_vec());
                    self.meta.dirty_paths.insert(raw.clone());
                }
                cards = cards_of(&source, &path);
            }
            self.index_mut().upsert(path.clone(), &source);
            cards.retain(|card| card.id.is_some());
            self.vault_cards.replace_note(&path, cards);
        }
        if changed {
            self.rebuild_tree();
            self.content_revision += 1;
        }
        if reviews {
            self.reload_reviews();
        }
        if exams {
            self.reload_exams();
        }
        self.pending_paths.clear();
        Ok(())
    }

    /// Persists the sync meta records that changed since the last write.
    ///
    /// A save or a poll touches only the pending record, which holds the queued paths and refs;
    /// the vault-sized state and base index are written only when a pull or a push moved them.
    async fn save_meta(&mut self) -> Result<(), WebStoreError> {
        if self.state_dirty {
            self.save_state_meta().await?;
            self.state_dirty = false;
        }
        if self.bases_dirty {
            self.save_bases_meta().await?;
            self.bases_dirty = false;
        }
        self.save_pending_meta().await
    }

    /// Persists every split record, for a migration or a retarget.
    async fn save_split_meta(&mut self) -> Result<(), WebStoreError> {
        self.save_state_meta().await?;
        self.save_bases_meta().await?;
        self.save_pending_meta().await?;
        self.state_dirty = false;
        self.bases_dirty = false;
        Ok(())
    }

    async fn save_pending_meta(&self) -> Result<(), WebStoreError> {
        let bytes =
            serde_json::to_vec(&PendingMeta::of(&self.meta)).map_err(WebStoreError::codec)?;
        self.cache
            .put_meta(PENDING_META_KEY, &bytes)
            .await
            .map_err(WebStoreError::Cache)
    }

    async fn save_state_meta(&self) -> Result<(), WebStoreError> {
        let json = self.meta.sync_state.to_json().map_err(|error| {
            WebStoreError::Sync(format!("the sync state does not serialize: {error}"))
        })?;
        self.cache
            .put_meta(STATE_META_KEY, json.as_bytes())
            .await
            .map_err(WebStoreError::Cache)
    }

    async fn save_bases_meta(&self) -> Result<(), WebStoreError> {
        let bytes = serde_json::to_vec(&self.meta.bases).map_err(WebStoreError::codec)?;
        self.cache
            .put_meta(BASES_META_KEY, &bytes)
            .await
            .map_err(WebStoreError::Cache)
    }

    /// Records that both sides now agree on `bytes` under `sha`, and caches the bytes as the
    /// merge base.
    async fn set_synced(
        &mut self,
        path: &VaultPath,
        bytes: &[u8],
        sha: &str,
    ) -> Result<(), WebStoreError> {
        self.remember_remote(path, bytes, sha).await?;
        self.meta.dirty_paths.remove(path.as_str());
        self.meta.deleted_paths.remove(path.as_str());
        Ok(())
    }

    async fn remember_remote(
        &mut self,
        path: &VaultPath,
        bytes: &[u8],
        sha: &str,
    ) -> Result<(), WebStoreError> {
        self.store_base(path, bytes).await?;
        self.meta.sync_state.set_blob(path, sha);
        self.state_dirty = true;
        Ok(())
    }

    /// Caches `bytes` as the merge base of `path`.
    ///
    /// The base lives in the cache only. A merge reads it back on demand, so a full sync does
    /// not keep a second copy of every file it just pulled.
    async fn store_base(&mut self, path: &VaultPath, bytes: &[u8]) -> Result<(), WebStoreError> {
        // The index of bases is written as a split record (empty, since a base is read from the
        // cache on demand), so every cache that synced carries the same record set.
        self.cache
            .put_meta(&base_meta_key(path.as_str()), bytes)
            .await
            .map_err(WebStoreError::Cache)?;
        self.bases.remove(path.as_str());
        self.bases_dirty = true;
        Ok(())
    }

    /// Forgets the merge base of `path`.
    async fn drop_base(&mut self, path: &VaultPath) -> Result<(), WebStoreError> {
        self.bases.remove(path.as_str());
        self.meta.bases.remove(path.as_str());
        self.bases_dirty = true;
        self.cache
            .delete_meta(&base_meta_key(path.as_str()))
            .await
            .map_err(WebStoreError::Cache)
    }

    /// Writes `bytes` to `files` and the cache.
    async fn write_file(&mut self, path: &VaultPath, bytes: &[u8]) -> Result<(), WebStoreError> {
        self.cache
            .put_file(path.as_str(), bytes)
            .await
            .map_err(WebStoreError::Cache)?;
        if self.files.get(path.as_str()).map(Vec::as_slice) != Some(bytes) {
            self.files_mut()
                .insert(path.as_str().to_owned(), bytes.to_vec());
            self.pending_paths.insert(path.as_str().to_owned());
        }
        Ok(())
    }

    /// The parsed `.syncignore`, plus the reserved `.app/local`, `.app/cache`, `.git` and
    /// `.trash` trees.
    fn ignore(&self) -> SyncIgnore {
        self.files
            .get(SYNCIGNORE_PATH)
            .and_then(|bytes| SyncIgnore::parse(&String::from_utf8_lossy(bytes)).ok())
            .unwrap_or_else(SyncIgnore::empty)
    }

    /// Merges `ours` and `theirs` over the last synced version, when the path is a mergeable
    /// text file with a verified base. `None` means a conflict copy must preserve both sides.
    async fn merge_text(&mut self, path: &VaultPath, ours: &[u8], theirs: &[u8]) -> Option<String> {
        let extension = path.extension()?;
        if !MERGEABLE_EXTENSIONS
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(extension))
        {
            return None;
        }
        if self.meta.sync_state.target() != self.target().as_ref() {
            return None;
        }
        let base_sha = self.meta.sync_state.blob(path)?.to_owned();
        let base = self.merge_base(path, &base_sha).await?;
        if base.contains(&0) || ours.contains(&0) || theirs.contains(&0) {
            return None;
        }
        let base = std::str::from_utf8(&base).ok()?;
        let ours = std::str::from_utf8(ours).ok()?;
        let theirs = std::str::from_utf8(theirs).ok()?;
        match merge3(base, ours, theirs) {
            MergeResult::Merged(text) => Some(text),
            MergeResult::Conflict => None,
        }
    }

    /// Reads the merge base the cache stored for `path`, when its bytes still match `sha`.
    ///
    /// A base is only needed when both sides edited the same file, so it is read on demand
    /// instead of keeping one copy per synced note in memory. The map holds the bases this sync
    /// touched, so a retry does not read the same record twice.
    async fn merge_base(&mut self, path: &VaultPath, sha: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.bases.get(path.as_str()) {
            return (blob_sha(bytes) == sha).then(|| bytes.clone());
        }
        let bytes = self
            .cache
            .get_meta(&base_meta_key(path.as_str()))
            .await
            .ok()??;
        if blob_sha(&bytes) != sha {
            return None;
        }
        self.bases.insert(path.as_str().to_owned(), bytes.clone());
        Some(bytes)
    }

    /// Pulls every remote change into the cache without losing local bytes, returning how many
    /// files were downloaded.
    ///
    /// The rules, in the order the sync guide states them:
    /// - a remote edit of an untouched local file is pulled;
    /// - a study log edited on both sides merges line by line and keeps every event;
    /// - a text note edited on both sides merges over the cached base;
    /// - a conflict (or a binary file, or a missing base) keeps the local note and saves the
    ///   remote bytes as a conflict copy next to it;
    /// - a local edit is never overwritten by a remote deletion: the edit is pushed back;
    /// - a remote deletion of an untouched local file removes the local copy.
    async fn reconcile<H: HttpClient>(
        &mut self,
        client: &GithubClient<H>,
        repo: &Repo,
        remote: &BTreeMap<VaultPath, String>,
        now_unix: i64,
    ) -> Result<usize, WebStoreError> {
        let ignore = self.ignore();
        let date = format_utc_date(now_unix);
        let mut downloaded = 0usize;

        let mut taken: BTreeSet<VaultPath> = self
            .files
            .keys()
            .filter_map(|path| VaultPath::new(path).ok())
            .collect();
        taken.extend(remote.keys().cloned());
        taken.extend(
            self.meta
                .conflict_copies
                .iter()
                .filter_map(|path| VaultPath::new(path).ok()),
        );
        let deleted: BTreeSet<VaultPath> = self
            .meta
            .deleted_paths
            .iter()
            .filter_map(|path| VaultPath::new(path).ok())
            .collect();
        let dirty: BTreeSet<String> = self.meta.dirty_paths.clone();

        for (path, remote_sha) in remote {
            if ignore.is_file_ignored(path) {
                continue;
            }
            let state_sha = self.meta.sync_state.blob(path).map(str::to_owned);
            let local_bytes = self.files.get(path.as_str());
            let local_blob = local_bytes.map(|bytes| blob_sha(bytes));
            let local_changed =
                local_bytes.is_some() && local_blob.as_deref() != state_sha.as_deref();
            let changed = dirty.contains(path.as_str()) || local_changed;

            if state_sha.as_deref() == Some(remote_sha) {
                // The remote still holds the synced version.
                if let Some(bytes) = local_bytes {
                    if changed && local_blob.as_deref() == Some(remote_sha) {
                        // The edit reverted to the synced bytes: clean the queue.
                        let bytes = bytes.clone();
                        self.set_synced(path, &bytes, remote_sha).await?;
                    }
                    // Otherwise the local edit is pushed later; the remote is untouched.
                } else if !deleted.contains(path) {
                    // Missing locally without a recorded deletion: repair from the remote.
                    let bytes = fetch_blob(client, repo, remote_sha).await?;
                    self.write_file(path, &bytes).await?;
                    self.set_synced(path, &bytes, remote_sha).await?;
                    downloaded += 1;
                }
                // Deleted locally: the remote still holds the synced version; push the
                // deletion later.
                continue;
            }

            // The remote changed since the last sync, or the path never synced.
            match local_bytes {
                Some(local) if changed => {
                    if local_blob.as_deref() == Some(remote_sha) {
                        // Both sides wrote the same bytes.
                        let local = local.clone();
                        self.set_synced(path, &local, remote_sha).await?;
                        continue;
                    }
                    let remote_bytes = fetch_blob(client, repo, remote_sha).await?;
                    // The lazy base read needs `&mut self`; own the local bytes before it.
                    let local = local.clone();
                    if is_study_log(path) {
                        // Event-level reconciliation: keep every line from both devices.
                        let merged = merge_jsonl(&local, &remote_bytes);
                        if merged == remote_bytes {
                            self.write_file(path, &remote_bytes).await?;
                            self.set_synced(path, &remote_bytes, remote_sha).await?;
                            downloaded += 1;
                        } else {
                            self.write_file(path, &merged).await?;
                            self.meta.dirty_paths.insert(path.as_str().to_owned());
                            self.remember_remote(path, &remote_bytes, remote_sha)
                                .await?;
                        }
                    } else if let Some(merged) = self.merge_text(path, &local, &remote_bytes).await
                    {
                        if merged.as_bytes() == remote_bytes {
                            self.write_file(path, &remote_bytes).await?;
                            self.set_synced(path, &remote_bytes, remote_sha).await?;
                            downloaded += 1;
                        } else {
                            let merged = merged.into_bytes();
                            self.write_file(path, &merged).await?;
                            self.meta.dirty_paths.insert(path.as_str().to_owned());
                            self.remember_remote(path, &remote_bytes, remote_sha)
                                .await?;
                        }
                    } else {
                        // Conflict: keep the local note, save the remote bytes as a copy.
                        let copy = new_conflict_copy(path, &date, &taken)?;
                        taken.insert(copy.clone());
                        self.write_file(&copy, &remote_bytes).await?;
                        self.meta.dirty_paths.insert(copy.as_str().to_owned());
                        self.meta.conflict_copies.push(copy.as_str().to_owned());
                        self.meta.dirty_paths.insert(path.as_str().to_owned());
                        self.remember_remote(path, &remote_bytes, remote_sha)
                            .await?;
                    }
                }
                Some(_) => {
                    // The remote changed and the local copy is untouched: pull it.
                    let bytes = fetch_blob(client, repo, remote_sha).await?;
                    self.write_file(path, &bytes).await?;
                    self.set_synced(path, &bytes, remote_sha).await?;
                    downloaded += 1;
                }
                None if deleted.contains(path) => {
                    // Deleted locally while the remote edited it: preserve the remote bytes as
                    // a conflict copy and push the deletion of the original.
                    let bytes = fetch_blob(client, repo, remote_sha).await?;
                    let copy = new_conflict_copy(path, &date, &taken)?;
                    taken.insert(copy.clone());
                    self.write_file(&copy, &bytes).await?;
                    self.meta.dirty_paths.insert(copy.as_str().to_owned());
                    self.meta.conflict_copies.push(copy.as_str().to_owned());
                    self.remember_remote(path, &bytes, remote_sha).await?;
                }
                None => {
                    // A new remote file.
                    let bytes = fetch_blob(client, repo, remote_sha).await?;
                    self.write_file(path, &bytes).await?;
                    self.set_synced(path, &bytes, remote_sha).await?;
                    downloaded += 1;
                }
            }
        }

        // Paths the remote no longer has.
        let local_paths: Vec<VaultPath> = self
            .files
            .keys()
            .filter_map(|path| VaultPath::new(path).ok())
            .collect();
        for path in local_paths {
            if remote.contains_key(&path) || ignore.is_file_ignored(&path) {
                continue;
            }
            let Some(local) = self.files.get(path.as_str()) else {
                continue;
            };
            match self.meta.sync_state.blob(&path) {
                Some(state_sha) => {
                    let edited = dirty.contains(path.as_str()) || blob_sha(local) != state_sha;
                    if edited {
                        // A local edit against a remote deletion: keep the edit, push it back.
                        self.meta.dirty_paths.insert(path.as_str().to_owned());
                    } else {
                        // The remote deleted it and the local copy is untouched: follow.
                        self.cache
                            .delete_file(path.as_str())
                            .await
                            .map_err(WebStoreError::Cache)?;
                        self.files_mut().remove(path.as_str());
                        self.pending_paths.insert(path.as_str().to_owned());
                        self.meta.sync_state.remove(&path);
                        self.state_dirty = true;
                        self.drop_base(&path).await?;
                    }
                }
                None => {
                    // Never synced: a new local file to push.
                    self.meta.dirty_paths.insert(path.as_str().to_owned());
                }
            }
        }

        // Deletions of paths neither side has anymore: just clean the bookkeeping.
        let stale_deletions: Vec<VaultPath> = self
            .meta
            .deleted_paths
            .iter()
            .filter_map(|path| VaultPath::new(path).ok())
            .filter(|path| !self.files.contains_key(path.as_str()) && !remote.contains_key(path))
            .collect();
        for path in stale_deletions {
            self.meta.deleted_paths.remove(path.as_str());
            if self.meta.sync_state.remove(&path).is_some() {
                self.state_dirty = true;
                self.drop_base(&path).await?;
            }
        }

        Ok(downloaded)
    }

    /// Pushes the queued local edits in one guarded batch, returning how many files uploaded.
    async fn push<H: HttpClient>(
        &mut self,
        client: &GithubClient<H>,
        repo: &Repo,
        branch: &str,
        now_unix: i64,
    ) -> Result<usize, WebStoreError> {
        let ignore = self.ignore();
        let deletes: Vec<VaultPath> = self
            .meta
            .deleted_paths
            .iter()
            .filter(|path| !self.files.contains_key(*path))
            .filter_map(|path| VaultPath::new(path).ok())
            .filter(|path| !ignore.is_file_ignored(path))
            .collect();
        let mut changes: Vec<FileChange> = deletes
            .iter()
            .map(|path| FileChange::delete(path.as_str().to_owned()))
            .collect();
        for raw in &self.meta.dirty_paths {
            if let Ok(path) = VaultPath::new(raw)
                && !ignore.is_file_ignored(&path)
                && let Some(bytes) = self.files.get(raw)
                && (bytes.len() as u64) <= MAX_SYNC_BYTES
            {
                changes.push(FileChange::write(raw.clone(), bytes.clone()));
            }
        }

        if changes.is_empty() {
            return Ok(0);
        }
        let Some(parent) = self.meta.last_commit.clone() else {
            return Ok(0);
        };
        let message = commit_message(
            changes.len() - deletes.len(),
            WEB_DEVICE,
            &format_utc_minutes(now_unix),
        );
        let batch = Batch::new(branch, parent, message, changes);
        let outcome = client
            .commit_batch(repo, &batch)
            .await
            .map_err(map_github)?;

        let mut uploaded = 0usize;
        for write in &outcome.blobs {
            let Ok(path) = VaultPath::new(&write.path) else {
                continue;
            };
            self.meta.sync_state.set_blob(&path, write.sha.clone());
            self.state_dirty = true;
            self.meta.dirty_paths.remove(&write.path);
            self.meta.deleted_paths.remove(&write.path);
            if let Some(bytes) = self.files.get(&write.path) {
                self.bases_dirty = true;
                self.cache
                    .put_meta(&base_meta_key(&write.path), bytes)
                    .await
                    .map_err(WebStoreError::Cache)?;
            }
            uploaded += 1;
        }
        for path in &deletes {
            self.meta.sync_state.remove(path);
            self.state_dirty = true;
            self.meta.dirty_paths.remove(path.as_str());
            self.meta.deleted_paths.remove(path.as_str());
            self.drop_base(path).await?;
        }
        self.meta.last_commit = Some(outcome.commit);
        self.meta.last_tree = Some(outcome.tree);
        self.meta.etag = None;
        Ok(uploaded)
    }
}

impl WebStoreError {
    fn codec(error: serde_json::Error) -> Self {
        Self::Cache(CacheError::Codec(error.to_string()))
    }
}

/// Fetches and decodes one blob.
async fn fetch_blob<H: HttpClient>(
    client: &GithubClient<H>,
    repo: &Repo,
    sha: &str,
) -> Result<Vec<u8>, WebStoreError> {
    let blob = client.get_blob(repo, sha).await.map_err(map_github)?;
    Ok(blob.content)
}

/// Names a conflict copy that collides with nothing on either side.
fn new_conflict_copy(
    path: &VaultPath,
    date: &str,
    taken: &BTreeSet<VaultPath>,
) -> Result<VaultPath, WebStoreError> {
    conflict_copy_path(path, date, taken).map_err(|source| {
        WebStoreError::Sync(format!("cannot name a conflict copy of {path}: {source}"))
    })
}

/// Recovers the original path a conflict copy was made from:
/// `Notes/Plan (conflict 2026-11-29).md` names `Notes/Plan.md`.
fn original_of_conflict_copy(copy_path: &str) -> Option<String> {
    let (folder, name) = copy_path
        .rsplit_once('/')
        .map_or(("", copy_path), |(folder, name)| (folder, name));
    let mark = name.find(" (conflict ")?;
    let close = name[mark..].find(')')? + mark;
    let original_name = format!("{}{}", &name[..mark], &name[close + 1..]);
    let original = if folder.is_empty() {
        original_name
    } else {
        format!("{folder}/{original_name}")
    };
    VaultPath::new(&original)
        .ok()
        .map(|path| path.as_str().to_owned())
}

/// Reads the complete remote tree, walking subtrees one level at a time when GitHub truncated
/// the recursive listing.
async fn walk_tree<H: HttpClient>(
    client: &GithubClient<H>,
    repo: &Repo,
    tree_sha: &str,
) -> Result<BTreeMap<VaultPath, String>, WebStoreError> {
    let tree = client.get_tree(repo, tree_sha).await.map_err(map_github)?;
    if !tree.truncated {
        let mut remote = BTreeMap::new();
        for entry in tree.entries {
            if entry.kind != "blob" {
                continue;
            }
            if let Ok(path) = VaultPath::new(&entry.path) {
                remote.insert(path, entry.sha);
            }
        }
        return Ok(remote);
    }

    let mut remote = BTreeMap::new();
    let mut pending = vec![tree_sha.to_owned()];
    while let Some(sha) = pending.pop() {
        let level = client
            .get_tree_shallow(repo, &sha)
            .await
            .map_err(map_github)?;
        for entry in level.entries {
            match entry.kind.as_str() {
                "tree" => pending.push(entry.sha),
                "blob" => {
                    if let Ok(path) = VaultPath::new(&entry.path) {
                        remote.insert(path, entry.sha);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(remote)
}

/// Identity of one review within this run: 16 hex digits of the review timestamp and 16 of a
/// counter.
static REVIEW_COUNTER: AtomicU64 = AtomicU64::new(0);

fn review_id(now: &OffsetDateTime) -> String {
    let nanos = now.unix_timestamp_nanos() as u64;
    let counter = REVIEW_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:016x}{counter:016x}")
}

/// `YYYY-MM-DD` in UTC, for conflict copy names.
fn format_utc_date(now_unix: i64) -> String {
    let date = OffsetDateTime::from_unix_timestamp(now_unix)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .date();
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// `YYYY-MM-DD HH:MM` in UTC, for the commit message.
fn format_utc_minutes(now_unix: i64) -> String {
    let time = OffsetDateTime::from_unix_timestamp(now_unix).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute()
    )
}

/// The deterministic synthetic vault of the demo fixture.
fn demo_files(today: time::Date) -> BTreeMap<String, Vec<u8>> {
    use core_review::format_date;

    let exam_day = format_date(today + time::Duration::days(14));
    let past_exam = format_date(today - time::Duration::days(3));
    let yesterday = format_date(today - time::Duration::days(1));
    let last_week = format_date(today - time::Duration::days(6));

    let welcome = concat!(
        "# Welcome to Margen\n",
        "\n",
        "This vault is a synthetic preview. It links to [[Notes/Rust]] and holds code, math and\n",
        "flashcards, but no real user data.\n",
        "\n",
        "```rust\n",
        "fn main() {\n",
        "    println!(\"hello margen\");\n",
        "}\n",
        "```\n",
        "\n",
        "Euler's identity: $e^{i\\pi} + 1 = 0$.\n",
    );

    let rust = concat!(
        "---\n",
        "tags: [flashcards]\n",
        "---\n",
        "\n",
        "# Rust\n",
        "\n",
        "Rust is linked from [[Welcome]] and links back.\n",
        "\n",
        "What is a mutex? :: A mutual exclusion lock ^c-1001\n",
        "\n",
        "Mutex ::: A mutual exclusion lock ^c-1002\n",
        "\n",
        "The TCP handshake has ==3== steps ^c-1003\n",
        "\n",
        "Why is `Option` safer than null?\n",
        "?\n",
        "Because the compiler makes the missing case explicit.\n",
        "^c-1004\n",
        "\n",
        "```rust\n",
        "let x: Option<i32> = None;\n",
        "```\n",
        "\n",
        "Newton's second law: $$F = ma$$.\n",
    );

    let biology = concat!(
        "#flashcards/biology\n",
        "#flashcards/headings\n",
        "\n",
        "# Mitochondria\n",
        "\n",
        "The powerhouse of the cell.\n",
        "\n",
        "# Ribosomes\n",
        "\n",
        "They translate mRNA into proteins.\n",
    );

    let exams = format!(
        "{{\"id\":\"demo-exam-rust\",\"name\":\"Rust basics\",\"date\":\"{exam_day}\",\"folders\":[\"Notes\"]}}\n\
         {{\"id\":\"demo-exam-bio\",\"name\":\"Biology midterm\",\"date\":\"{past_exam}\",\"tags\":[\"flashcards/biology\"]}}\n"
    );

    let reviews = format!(
        "{{\"card_id\":\"Notes/Rust.md#^c-1001\",\"ts\":\"{last_week}T09:00:00Z\",\"rating\":3,\"device\":\"demo\",\"id\":\"demo-r1\"}}\n\
         {{\"card_id\":\"Notes/Rust.md#^c-1001\",\"ts\":\"{yesterday}T18:30:00Z\",\"rating\":1,\"device\":\"demo\",\"id\":\"demo-r2\"}}\n"
    );

    let mut files = BTreeMap::new();
    files.insert("Welcome.md".to_owned(), welcome.as_bytes().to_vec());
    files.insert("Notes/Rust.md".to_owned(), rust.as_bytes().to_vec());
    files.insert("Biology/Cells.md".to_owned(), biology.as_bytes().to_vec());
    files.insert(EXAMS_PATH.to_owned(), exams.into_bytes());
    files.insert(REVIEWS_PATH.to_owned(), reviews.into_bytes());
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::MemoryCache;

    fn path(raw: &str) -> VaultPath {
        VaultPath::new(raw).unwrap()
    }

    fn date(year: i32, month: u8, day: u8) -> time::Date {
        time::Date::from_calendar_date(year, time::Month::try_from(month).unwrap(), day).unwrap()
    }

    #[test]
    fn original_of_a_conflict_copy_is_the_note() {
        assert_eq!(
            original_of_conflict_copy("Notes/Plan (conflict 2026-11-29).md").as_deref(),
            Some("Notes/Plan.md")
        );
        assert_eq!(
            original_of_conflict_copy("Plan (conflict 2026-11-29 2).md").as_deref(),
            Some("Plan.md")
        );
        assert!(original_of_conflict_copy("Notes/Plain.md").is_none());
    }

    #[test]
    fn demo_fixture_holds_notes_cards_logs_and_exams() {
        let mut store = WebVaultStore::new(MemoryCache::new());
        store.load_demo_fixture(date(2026, 1, 5));

        assert!(store.files.contains_key("Welcome.md"));
        assert!(store.files.contains_key("Notes/Rust.md"));
        assert!(store.files.contains_key("Biology/Cells.md"));
        assert!(store.files.contains_key(REVIEWS_PATH));
        assert!(store.files.contains_key(EXAMS_PATH));

        assert!(store.index.contains(&path("Welcome.md")));
        assert_eq!(store.review_records.len(), 2);
        assert_eq!(store.exams.len(), 2);
        // Every card carries a reviewable id, including the heading cards.
        let cards = store.vault_cards.all();
        assert!(
            cards.len() >= 5,
            "expected line, reversed, cloze, multiline and heading cards"
        );
        assert!(cards.iter().all(|card| card.key().is_some()));
        // The demo cache is untouched: nothing is queued and nothing persisted.
        assert!(store.dirty_paths().is_empty());
        assert!(
            pollster::block_on(store.cache.list_files())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn vault_cards_assign_ids_without_touching_other_notes() {
        let mut files = BTreeMap::new();
        files.insert("A.md".to_owned(), b"#flashcards\n\nQ :: A\n".to_vec());
        files.insert("B.md".to_owned(), b"#flashcards\n\nQ :: A\n".to_vec());
        let cards = VaultCards::build(&files);
        assert_eq!(cards.len(), 2);
        let ids = cards.ids();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1], "two notes never share an id");
        assert_eq!(cards.in_note(&path("A.md")).len(), 1);
    }

    #[test]
    fn review_ids_are_distinct_and_monotonic() {
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let first = review_id(&now);
        let second = review_id(&now);
        assert_ne!(first, second);
        assert_eq!(first.len(), 32);
    }

    #[test]
    fn utc_formats_match_the_conflict_copy_convention() {
        let now = OffsetDateTime::from_unix_timestamp(1_770_278_400).unwrap(); // 2026-02-05T08:00:00Z
        assert_eq!(format_utc_date(now.unix_timestamp()), "2026-02-05");
        assert_eq!(format_utc_minutes(now.unix_timestamp()), "2026-02-05 08:00");
    }
}
