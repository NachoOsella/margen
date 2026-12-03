//! The web vault store: cached files, GitHub reconciliation, and derived study views.
//!
//! `WebVaultStore` is the single owner of the cached vault. Notes are read and written through
//! it, and the sync loop pulls the remote tree, merges both sides without losing bytes, and
//! pushes local edits in one guarded batch. Every path in this module is a [`VaultPath`];
//! invalid names from the remote tree are skipped rather than mapped into the cache.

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
    MAX_SYNC_BYTES, MERGEABLE_EXTENSIONS, MergeResult, SYNCIGNORE_PATH, SyncIgnore, SyncTarget,
    blob_sha, commit_message, conflict_copy_path, is_study_log, merge_jsonl, merge3,
};
use core_vault::{Entry, VaultPath, VaultTree};
use time::OffsetDateTime;

use crate::cache::{
    CacheBackend, CacheError, SESSION_META_KEY, SYNC_META_KEY, WebSession, WebSyncMeta,
    base_meta_key,
};

/// Path of the commit that seeds an empty repository, inside the reserved `.app/local/` tree so
/// it never syncs back as a note.
const SEED_PATH: &str = ".app/local/.keep";
/// Device name written into commit messages and review records.
pub const WEB_DEVICE: &str = "web";
/// How many times a push is rebuilt after the branch moved underneath it.
const MAX_PUSH_ATTEMPTS: usize = 3;

/// Something the web store could not do.
#[derive(Debug)]
pub enum WebStoreError {
    /// No session is connected.
    NotConnected,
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
            let extracted = core_study::extract(source, &path);
            for card in &extracted {
                if let Some(id) = &card.id {
                    used.insert(id.clone());
                }
            }
            let extracted = if extracted.iter().any(|card| card.id.is_none()) {
                let with_ids = insert_missing_ids(source, &path, &mut used).source;
                core_study::extract(&with_ids, &path)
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
    sync_needs_rebuild: bool,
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
            sync_needs_rebuild: false,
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
        let session = match self.cache.get_meta(SESSION_META_KEY).await {
            Ok(Some(bytes)) => serde_json::from_slice::<WebSession>(&bytes)
                .ok()
                .filter(WebSession::is_usable),
            Ok(None) => None,
            Err(error) => return Err(WebStoreError::Cache(error)),
        };
        self.session = session.clone();

        self.meta = match self.cache.get_meta(SYNC_META_KEY).await {
            Ok(Some(bytes)) => WebSyncMeta::from_json(&bytes),
            Ok(None) => WebSyncMeta::default(),
            Err(error) => return Err(WebStoreError::Cache(error)),
        };

        if let Some(session) = &self.session {
            let target = SyncTarget::new(session.repo_slug.clone(), session.branch.clone());
            if self.meta.sync_state.target() != Some(&target) {
                self.meta.sync_state.retarget(target);
                self.meta.etag = None;
                self.meta.last_commit = None;
                self.meta.last_tree = None;
            }
        }

        let mut files = self
            .cache
            .read_files()
            .await
            .map_err(WebStoreError::Cache)?;
        files.retain(|path, _| VaultPath::new(path).is_ok());
        self.files = Arc::new(files);

        // Merge bases stay in the cache until a three-way merge reads the one it needs. Loading
        // every base here duplicated the vault, and the sync state already records the blob SHA
        // that a base has to match. The old meta index is dropped; `save_meta` persists that.
        self.bases.clear();
        self.meta.bases.clear();

        self.rebuild_derived_annotated().await?;
        self.sync_needs_rebuild = false;
        self.save_meta().await?;
        Ok(self.session.is_some())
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
        let login = client.user().await.ok().map(|user| user.login);

        let session = WebSession::new(&repo, branch.clone(), &token, login);
        self.session = Some(session.clone());
        let session_json = serde_json::to_vec(&session).map_err(WebStoreError::codec)?;
        self.cache
            .put_meta(SESSION_META_KEY, &session_json)
            .await
            .map_err(WebStoreError::Cache)?;

        let target = SyncTarget::new(repo.slug(), branch);
        if self.meta.sync_state.target() != Some(&target) {
            self.meta.sync_state.retarget(target);
            self.meta.etag = None;
            self.meta.last_commit = None;
            self.meta.last_tree = None;
            self.save_meta().await?;
        }

        self.sync(http, now_unix).await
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
            if self.sync_needs_rebuild {
                // Publish accepted files even if a later fetch fails. Retry ID normalization
                // on the next sync before pushing the remaining work.
                self.rebuild_derived();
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
        let branch = session.branch.clone();
        let client = GithubClient::new(HttpRef(http), Token::new(session.token.clone()));

        let target = SyncTarget::new(repo.slug(), branch.clone());
        if self.meta.sync_state.target() != Some(&target) {
            self.meta.sync_state.retarget(target);
            self.meta.etag = None;
            self.meta.last_commit = None;
            self.meta.last_tree = None;
        }

        let mut report = SyncReport::default();
        let mut attempt = 0usize;
        loop {
            // 1. Poll the branch ref.
            let ref_response = match client
                .get_ref(&repo, &branch, self.meta.etag.as_deref())
                .await
            {
                Ok(response) => response,
                Err(GithubError::EmptyRepository { .. }) => {
                    let initial = client
                        .initialize_empty_repo(&repo, SEED_PATH, "Initialize the Margen vault")
                        .await
                        .map_err(map_github)?;
                    match client.get_ref(&repo, &branch, None).await {
                        Ok(response) => response,
                        Err(GithubError::NotFound { .. }) => {
                            client
                                .create_branch(
                                    &repo,
                                    &format!("refs/heads/{branch}"),
                                    &initial.commit,
                                )
                                .await
                                .map_err(map_github)?;
                            client
                                .get_ref(&repo, &branch, None)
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
                    if !self.sync_needs_rebuild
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
                        .get_ref(&repo, &branch, None)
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
                let commit = client.get_commit(&repo, &head).await.map_err(map_github)?;
                let remote = walk_tree(&client, &repo, &commit.tree.sha).await?;
                report.downloaded += self.reconcile(&client, &repo, &remote, now_unix).await?;
                self.meta.last_commit = Some(head);
                self.meta.last_tree = Some(commit.tree.sha);
            }

            // 4. Only a pull (or a previously interrupted pull) can introduce unprocessed
            // notes here. The local edit path already updates cards and the note index.
            if self.sync_needs_rebuild {
                self.rebuild_derived_annotated().await?;
                self.sync_needs_rebuild = false;
            }

            // 5. Push local work in one guarded batch.
            match self.push(&client, &repo, &branch, now_unix).await {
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
            core_study::extract(markdown, path)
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
            cards = core_study::extract(&annotated, path);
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
        let raw = path.as_str().to_owned();
        if self.files_mut().remove(&raw).is_some() {
            self.cache
                .delete_file(&raw)
                .await
                .map_err(WebStoreError::Cache)?;
        }
        self.meta.dirty_paths.remove(&raw);
        self.meta.deleted_paths.insert(raw);
        self.refresh_unparsed_path(path);
        self.save_meta().await?;
        Ok(())
    }

    /// Appends one review to the append-only study log and queues it for the next push.
    ///
    /// The log keeps its canonical order and a retried line with the same bytes stays one line.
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
        let current = self.files.get(raw).cloned().unwrap_or_default();
        // A review newer than every line already recorded keeps the log canonical by gaining one
        // line at the end, so the history does not have to be parsed and rewritten for it.
        let (bytes, grew) = match appended_line(&current, &record) {
            Some(bytes) => (bytes, true),
            None => {
                let (mut log, _) = ReviewLog::parse(&String::from_utf8_lossy(&current));
                let before = log.len();
                log.push(record.clone()).map_err(|error| {
                    WebStoreError::Sync(format!("the review does not fit the log: {error}"))
                })?;
                // A byte-identical retry keeps one line, and its record is already in the view.
                (log.to_jsonl().into_bytes(), log.len() == before + 1)
            }
        };
        self.files_mut().insert(raw.to_owned(), bytes.clone());
        self.cache
            .put_file(raw, &bytes)
            .await
            .map_err(WebStoreError::Cache)?;
        self.meta.dirty_paths.insert(raw.to_owned());
        self.records_revision += 1;
        if grew {
            // One line joined the log, so one record joins the parsed view: cloning the whole
            // history per rating is what made a review cost scale with the vault's age.
            let at = self
                .review_records
                .partition_point(|stored| stored < &record);
            self.review_records.insert(at, record.clone());
            self.study.get_mut().advance(
                &record,
                self.records_revision,
                &core_review::Scheduler::new(),
            );
        }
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
        self.meta.conflict_copies.retain(|known| known != copy_path);
        if use_copy
            && let (Some(original), Some(bytes)) = (
                original_of_conflict_copy(copy_path),
                self.files.get(copy_path).cloned(),
            )
        {
            self.files_mut().insert(original.clone(), bytes.clone());
            self.cache
                .put_file(&original, &bytes)
                .await
                .map_err(WebStoreError::Cache)?;
            self.meta.dirty_paths.insert(original);
        }
        if self.files_mut().remove(copy_path).is_some() {
            self.cache
                .delete_file(copy_path)
                .await
                .map_err(WebStoreError::Cache)?;
            let copy = VaultPath::new(copy_path)
                .map_err(|error| WebStoreError::Sync(format!("bad conflict copy path: {error}")))?;
            if self.meta.sync_state.blob(&copy).is_some() {
                // The copy reached the remote; removing it locally must remove it there too.
                self.meta.deleted_paths.insert(copy_path.to_owned());
            }
            self.meta.sync_state.remove(&copy);
            self.drop_base(&copy).await?;
        }
        self.rebuild_derived_annotated().await?;
        self.sync_needs_rebuild = false;
        self.save_meta().await?;
        Ok(())
    }

    /// Signs out: wipes the cache (credential, sync state, and cached vault) and every derived
    /// view. The remote vault is untouched; a fresh sign-in pulls it again.
    pub async fn sign_out(&mut self) -> Result<(), WebStoreError> {
        self.cache.clear_all().await.map_err(WebStoreError::Cache)?;
        self.session = None;
        self.meta = WebSyncMeta::default();
        self.files = Arc::new(BTreeMap::new());
        self.bases.clear();
        self.rebuild_derived();
        self.sync_needs_rebuild = false;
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

    /// Rebuilds the explorer tree, index, cards, review records and exams from `files`, writing a
    /// generated id into every note whose cards lack one.
    ///
    /// The cards are extracted once and the notes that need an id are annotated from that same
    /// pass, so a cold start parses each note for its cards once instead of twice.
    async fn rebuild_derived_annotated(&mut self) -> Result<(), WebStoreError> {
        let cards = self.annotated_cards().await?;
        self.rebuild_derived_with(cards);
        Ok(())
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
    /// returns the vault's cards from the same parse. The annotated notes are queued for the next
    /// push like any other edit.
    async fn annotated_cards(&mut self) -> Result<VaultCards, WebStoreError> {
        // Every id the vault already shows is reserved first, so a note annotated later cannot
        // take an id another note owns.
        let mut used: HashSet<String> = HashSet::new();
        let mut notes: Vec<(VaultPath, Vec<Card>)> = Vec::new();
        let mut unannotated: Vec<usize> = Vec::new();
        for (raw, bytes) in self.files.iter() {
            let Ok(path) = VaultPath::new(raw) else {
                continue;
            };
            if !path.is_markdown() {
                continue;
            }
            let Ok(source) = std::str::from_utf8(bytes) else {
                continue;
            };
            let cards = core_study::extract(source, &path);
            let mut missing = false;
            for card in &cards {
                if let Some(id) = &card.id {
                    used.insert(id.clone());
                } else {
                    missing = true;
                }
            }
            if missing {
                unannotated.push(notes.len());
            }
            notes.push((path, cards));
        }

        for position in unannotated {
            let note = notes[position].0.clone();
            let Some(source) = self
                .files
                .get(note.as_str())
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
            else {
                continue;
            };
            let update = insert_missing_ids(source, &note, &mut used);
            if update.source == source {
                continue;
            }
            self.write_file(&note, update.source.as_bytes()).await?;
            self.meta.dirty_paths.insert(note.as_str().to_owned());
            notes[position].1 = core_study::extract(&update.source, &note);
        }

        Ok(VaultCards::from_note_cards(notes))
    }

    /// Persists the sync meta record.
    async fn save_meta(&mut self) -> Result<(), WebStoreError> {
        self.cache
            .put_meta(SYNC_META_KEY, &self.meta.to_json())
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
        self.meta.sync_state.set_blob(path, sha);
        self.meta.dirty_paths.remove(path.as_str());
        self.meta.deleted_paths.remove(path.as_str());
        self.store_base(path, bytes).await
    }

    /// Caches `bytes` as the merge base of `path`.
    ///
    /// The base lives in the cache only. A merge reads it back on demand, so a full sync does
    /// not keep a second copy of every file it just pulled.
    async fn store_base(&self, path: &VaultPath, bytes: &[u8]) -> Result<(), WebStoreError> {
        self.cache
            .put_meta(&base_meta_key(path.as_str()), bytes)
            .await
            .map_err(WebStoreError::Cache)
    }

    /// Forgets the merge base of `path`.
    async fn drop_base(&mut self, path: &VaultPath) -> Result<(), WebStoreError> {
        self.bases.remove(path.as_str());
        self.meta.bases.remove(path.as_str());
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
            self.sync_needs_rebuild = true;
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
        client: &GithubClient<HttpRef<'_, H>>,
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
                            self.store_base(path, &remote_bytes).await?;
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
                            self.store_base(path, &remote_bytes).await?;
                        }
                    } else {
                        // Conflict: keep the local note, save the remote bytes as a copy.
                        let copy = new_conflict_copy(path, &date, &taken)?;
                        taken.insert(copy.clone());
                        self.write_file(&copy, &remote_bytes).await?;
                        self.store_base(&copy, &remote_bytes).await?;
                        self.meta.dirty_paths.insert(copy.as_str().to_owned());
                        self.meta.conflict_copies.push(copy.as_str().to_owned());
                        self.meta.dirty_paths.insert(path.as_str().to_owned());
                        self.store_base(path, &remote_bytes).await?;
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
                    self.store_base(&copy, &bytes).await?;
                    self.meta.dirty_paths.insert(copy.as_str().to_owned());
                    self.meta.conflict_copies.push(copy.as_str().to_owned());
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
                        self.sync_needs_rebuild = true;
                        self.meta.sync_state.remove(&path);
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
                self.drop_base(&path).await?;
            }
        }

        Ok(downloaded)
    }

    /// Pushes the queued local edits in one guarded batch, returning how many files uploaded.
    async fn push<H: HttpClient>(
        &mut self,
        client: &GithubClient<HttpRef<'_, H>>,
        repo: &Repo,
        branch: &str,
        now_unix: i64,
    ) -> Result<usize, WebStoreError> {
        let ignore = self.ignore();
        let mut deletes: Vec<String> = Vec::new();
        let mut writes: Vec<(String, Vec<u8>)> = Vec::new();

        for path in &self.meta.dirty_paths {
            match self.files.get(path) {
                Some(bytes) if (bytes.len() as u64) <= MAX_SYNC_BYTES => {
                    writes.push((path.clone(), bytes.clone()));
                }
                Some(_) => {
                    // Too large to upload; stays queued for the user to exclude or move.
                }
                None => deletes.push(path.clone()),
            }
        }
        for path in &self.meta.deleted_paths {
            if !self.files.contains_key(path) {
                deletes.push(path.clone());
            }
        }

        let mut changes: Vec<FileChange> = Vec::new();
        for path in &deletes {
            if let Ok(vault_path) = VaultPath::new(path)
                && !ignore.is_file_ignored(&vault_path)
            {
                changes.push(FileChange::delete(path.clone()));
            }
        }
        for (path, bytes) in &writes {
            if let Ok(vault_path) = VaultPath::new(path)
                && !ignore.is_file_ignored(&vault_path)
            {
                changes.push(FileChange::write(path.clone(), bytes.clone()));
            }
        }

        if changes.is_empty() {
            return Ok(0);
        }
        let Some(parent) = self.meta.last_commit.clone() else {
            return Ok(0);
        };
        let message = commit_message(writes.len(), WEB_DEVICE, &format_utc_minutes(now_unix));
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
            self.meta.dirty_paths.remove(&write.path);
            self.meta.deleted_paths.remove(&write.path);
            if let Some(bytes) = self.files.get(&write.path) {
                self.cache
                    .put_meta(&base_meta_key(&write.path), bytes)
                    .await
                    .map_err(WebStoreError::Cache)?;
            }
            uploaded += 1;
        }
        for path in &deletes {
            let Ok(vault_path) = VaultPath::new(path) else {
                continue;
            };
            self.meta.sync_state.remove(&vault_path);
            self.meta.dirty_paths.remove(path);
            self.meta.deleted_paths.remove(path);
            self.drop_base(&vault_path).await?;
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
    client: &GithubClient<HttpRef<'_, H>>,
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
    client: &GithubClient<HttpRef<'_, H>>,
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

/// Monotonic identity of one review, unique per device per run: 16 hex digits of the review
/// timestamp and 16 of a counter. A retry of the same review reuses the same line, which the
/// log deduplicates by bytes.
static REVIEW_COUNTER: AtomicU64 = AtomicU64::new(0);

fn review_id(now: &OffsetDateTime) -> String {
    let nanos = now.unix_timestamp_nanos() as u64;
    let counter = REVIEW_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:016x}{counter:016x}")
}

/// `current` with `record` as its last line, when the record belongs after every line there.
///
/// Only the tail of the log is parsed: a review newer than everything recorded keeps the log in
/// canonical order by gaining one line, which is the case for every rating. An empty or unreadable
/// tail, a record that belongs earlier, and a byte-identical retry all return `None`, so the
/// caller keeps the full parse-and-rewrite path for them.
fn appended_line(current: &[u8], record: &Record) -> Option<Vec<u8>> {
    let line = record.to_jsonl().ok()?;
    if current.is_empty() {
        return Some(line.into_bytes());
    }
    let text = std::str::from_utf8(current).ok()?;
    let tail = text.trim_end_matches('\n').rsplit('\n').next()?;
    let (log, problems) = ReviewLog::parse(tail);
    if !problems.is_empty() {
        return None;
    }
    let last = log.records().last()?;
    if last >= record {
        return None;
    }
    let mut bytes = current.to_vec();
    if !text.ends_with('\n') {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(line.as_bytes());
    Some(bytes)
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
