use std::collections::BTreeMap;
use std::sync::Arc;

use core_github::{GithubError, HttpClient, PairingPayload};
use core_index::Index;
use core_review::Rating;
use core_vault::{VaultPath, VaultTree};
use core_web::{CacheBackend, SessionQueue, WebStoreError, WebStudyOverview, WebVaultStore};
use time::{Date, OffsetDateTime};

/// What the views read: the vault, its derived views and today's study state.
///
/// The file map, the explorer tree and the note index are shared with the store, so publishing a
/// snapshot after a rating, a save or a sync copies three pointers instead of the whole vault.
#[derive(Default)]
pub(crate) struct Vault {
    pub files: Arc<BTreeMap<String, Vec<u8>>>,
    pub tree: Arc<VaultTree>,
    pub index: Arc<Index>,
    pub overview: WebStudyOverview,
    pub queue: SessionQueue,
    pub today: Option<Date>,
    pub revision: u64,
}

#[derive(Default)]
pub(crate) struct SyncStatus {
    pub pending: usize,
    pub conflicts: Vec<String>,
    /// `owner/name` and branch of the connected vault, empty before connecting.
    pub repo: String,
    pub branch: String,
    pub last_synced: Option<i64>,
}

impl SyncStatus {
    pub fn from_store<C: CacheBackend>(store: &WebVaultStore<C>) -> Self {
        Self {
            pending: store.dirty_paths().len() + store.deleted_paths().len(),
            conflicts: store.conflict_copies().to_vec(),
            repo: store
                .session
                .as_ref()
                .map(|s| s.repo_slug.clone())
                .unwrap_or_default(),
            branch: store
                .session
                .as_ref()
                .map(|s| s.branch.clone())
                .unwrap_or_default(),
            last_synced: store.meta.last_synced_unix,
        }
    }
}

impl Vault {
    pub fn from_store<C: CacheBackend>(store: &WebVaultStore<C>, today: Date) -> Self {
        let snapshot = core_web::study_snapshot(store, today);
        Self {
            files: Arc::clone(&store.files),
            tree: Arc::clone(&store.tree),
            index: Arc::clone(&store.index),
            overview: snapshot.overview,
            queue: snapshot.queue,
            today: Some(today),
            revision: store.content_revision(),
        }
    }

    pub fn note(&self, path: &VaultPath) -> Option<&str> {
        std::str::from_utf8(self.files.get(path.as_str())?).ok()
    }
}

pub(crate) enum Command {
    #[cfg(any(target_arch = "wasm32", test))]
    Boot(Result<Option<PairingPayload>, ()>),
    /// Parses the cached notes once the first frame of a restored vault is on screen.
    #[cfg(any(target_arch = "wasm32", test))]
    FinishWarmStart,
    Connect(PairingPayload),
    Sync,
    Save {
        path: VaultPath,
        base: String,
        draft: String,
    },
    Review {
        id: String,
        rating: Rating,
    },
    Resolve {
        path: String,
        use_copy: bool,
    },
    SignOut {
        discard_pending: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Issue {
    Fields,
    Coordinates,
    #[cfg(any(target_arch = "wasm32", test))]
    Pairing,
    OtherVault,
    Denied,
    Public,
    Offline,
    Sync,
    Cache,
    Changed,
    PendingSignOut,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Session,
    Sync,
    Save,
    Review,
    Resolve,
    SignOut,
}

pub(crate) struct WebEvent {
    pub action: Action,
    pub result: Result<(), Issue>,
    pub vault: Option<Vault>,
    pub status: SyncStatus,
    pub connected: bool,
}

#[cfg(target_arch = "wasm32")]
impl WebEvent {
    pub fn should_sync(&self) -> bool {
        self.connected
            && self.result.is_ok()
            && matches!(self.action, Action::Save | Action::Review | Action::Resolve)
    }
}

pub(crate) async fn execute<C: CacheBackend + Default, H: HttpClient>(
    store: &mut WebVaultStore<C>,
    command: Command,
    http: &H,
    now: OffsetDateTime,
    snapshot: Option<(Date, u64)>,
) -> WebEvent {
    let (action, result) = match command {
        #[cfg(any(target_arch = "wasm32", test))]
        Command::Boot(pair) => {
            // A restored vault shows its files before the notes are parsed: the browser queues
            // FinishWarmStart as soon as this event publishes the list. A pairing (or a rejected
            // fragment) needs the complete views before it can sync, so it keeps the full load.
            let fast = matches!(&pair, Ok(None));
            let restored = if fast {
                store.load_cached_vault().await
            } else {
                store.load_from_cache().await
            };
            if restored.is_err() {
                // A partial cache read must not expose a partially restored vault.
                *store = WebVaultStore::new(std::mem::take(&mut store.cache));
                return WebEvent {
                    action: Action::Session,
                    result: Err(Issue::Cache),
                    vault: None,
                    status: SyncStatus::default(),
                    connected: false,
                };
            }
            let result = match pair {
                Ok(Some(pair)) => connect(store, pair, http, now).await,
                Ok(None) => Ok(()),
                Err(()) => Err(Issue::Pairing),
            };
            (Action::Session, result)
        }
        #[cfg(any(target_arch = "wasm32", test))]
        Command::FinishWarmStart => (
            Action::Session,
            store.build_derived_views().await.map_err(issue),
        ),
        Command::Connect(pair) => {
            let result = if store.load_from_cache().await.is_ok() {
                connect(store, pair, http, now).await
            } else {
                *store = WebVaultStore::new(std::mem::take(&mut store.cache));
                Err(Issue::Cache)
            };
            (Action::Session, result)
        }
        Command::Sync => (
            Action::Sync,
            sync_result(store.sync(http, now.unix_timestamp()).await),
        ),
        Command::Save { path, base, draft } => {
            let current = store.files.get(path.as_str()).map(Vec::as_slice);
            let result = if current != Some(base.as_bytes()) && current != Some(draft.as_bytes()) {
                Err(Issue::Changed)
            } else {
                store.save_note(&path, &draft).await.map_err(issue)
            };
            (Action::Save, result)
        }
        Command::Review { id, rating } => (
            Action::Review,
            store
                .record_review(&id, rating, now)
                .await
                .map(|_| ())
                .map_err(issue),
        ),
        Command::Resolve { path, use_copy } => (
            Action::Resolve,
            store
                .resolve_conflict_keep(&path, use_copy)
                .await
                .map_err(issue),
        ),
        Command::SignOut { discard_pending } => {
            let pending = !store.dirty_paths().is_empty() || !store.deleted_paths().is_empty();
            let result = if pending && !discard_pending {
                Err(Issue::PendingSignOut)
            } else {
                store.sign_out().await.map_err(issue)
            };
            (Action::SignOut, result)
        }
    };
    let connected = store.session.is_some();
    let refresh = match action {
        Action::Sync => snapshot != Some((now.date(), store.content_revision())),
        Action::Session => true,
        _ => result.is_ok(),
    };
    let vault = (connected && refresh).then(|| Vault::from_store(store, now.date()));
    WebEvent {
        action,
        result,
        vault,
        status: SyncStatus::from_store(store),
        connected,
    }
}

async fn connect<C: CacheBackend, H: HttpClient>(
    store: &mut WebVaultStore<C>,
    pair: PairingPayload,
    http: &H,
    now: OffsetDateTime,
) -> Result<(), Issue> {
    let previous = store.session.clone();
    if previous
        .as_ref()
        .is_some_and(|s| s.repo_slug != pair.repo.slug() || s.branch != pair.branch)
    {
        return Err(Issue::OtherVault);
    }
    let result = store
        .connect(
            pair.token,
            pair.repo,
            pair.branch,
            http,
            now.unix_timestamp(),
            false,
        )
        .await;
    if matches!(&result, Err(WebStoreError::Cache(_))) {
        // Do not enter a new session if the store could not finish persisting its credentials.
        store.session = previous;
    }
    sync_result(result)
}

fn sync_result(result: Result<core_web::SyncReport, WebStoreError>) -> Result<(), Issue> {
    match result {
        Ok(report) if report.offline_queued => Err(Issue::Offline),
        Ok(_) => Ok(()),
        Err(error) => Err(issue(error)),
    }
}

fn issue(error: WebStoreError) -> Issue {
    match error {
        WebStoreError::InvalidRepo | WebStoreError::InvalidBranch => Issue::Coordinates,
        WebStoreError::PublicRepository => Issue::Public,
        WebStoreError::MissingWritePermission
        | WebStoreError::Github(
            GithubError::Unauthorized { .. }
            | GithubError::Forbidden { .. }
            | GithubError::NotFound { .. },
        ) => Issue::Denied,
        WebStoreError::Github(GithubError::Transport(_)) => Issue::Offline,
        WebStoreError::Cache(_) => Issue::Cache,
        _ => Issue::Sync,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod preview {
    use core_github::{HttpRequest, HttpResponse, TransportError};
    use std::{
        future::Future,
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::*;

    pub(crate) struct DemoHttp;

    impl HttpClient for DemoHttp {
        async fn request(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
            let body = if req.url.ends_with("/repos/demo/vault") {
                br#"{"name":"vault","full_name":"demo/vault","private":true,"default_branch":"main","permissions":{"admin":false,"pull":true,"push":true}}"#.as_slice()
            } else {
                return Err(TransportError::new("the preview has no network"));
            };
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: body.to_vec(),
            })
        }
    }

    pub(crate) fn ready<F: Future>(future: F) -> F::Output {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => {
                unreachable!("preview operations only use synchronous memory and fixture responses")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_github::{HttpRequest, HttpResponse, Repo, Token, TransportError};
    use core_web::{MemoryCache, WebSession};
    use preview::ready;

    struct NotModified;

    impl HttpClient for NotModified {
        async fn request(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
            assert!(req.url.ends_with("/git/ref/heads/main"));
            assert!(
                req.headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("if-none-match") && v == "\"fixture\"")
            );
            Ok(HttpResponse {
                status: 304,
                headers: vec![("etag".to_owned(), "\"fixture\"".to_owned())],
                body: Vec::new(),
            })
        }
    }

    #[test]
    fn unchanged_poll_updates_status_without_rebuilding_the_snapshot() {
        let mut store = WebVaultStore::new(MemoryCache::new());
        let now = crate::demo_now();
        store.load_demo_fixture(now.date());
        store.session = Some(WebSession::new(
            &Repo::parse("demo/vault").unwrap(),
            "main".to_owned(),
            &Token::new("fixture"),
            None,
        ));
        store
            .meta
            .sync_state
            .retarget(core_sync::SyncTarget::new("demo/vault", "main"));
        store.meta.etag = Some("\"fixture\"".to_owned());

        let snapshot = Some((now.date(), store.content_revision()));
        let event = ready(execute(
            &mut store,
            Command::Sync,
            &NotModified,
            now,
            snapshot,
        ));
        assert!(event.result.is_ok());
        assert_eq!(event.status.last_synced, Some(now.unix_timestamp()));
        assert!(event.vault.is_none());

        let tomorrow = now + time::Duration::days(1);
        let event = ready(execute(
            &mut store,
            Command::Sync,
            &NotModified,
            tomorrow,
            snapshot,
        ));
        assert_eq!(event.vault.unwrap().today, Some(tomorrow.date()));
    }

    #[test]
    fn a_cached_boot_publishes_the_files_before_the_index() {
        let now = crate::demo_now();
        let cache = MemoryCache::new();
        const NOTES: usize = 40;
        for number in 0..NOTES {
            let path = format!("Note {number:02}.md");
            let source = format!("# Note {number:02}\n\nBody {number:02}.\n");
            ready(cache.put_file(&path, source.as_bytes())).unwrap();
        }
        let session = WebSession::new(
            &Repo::parse("demo/vault").unwrap(),
            "main".to_owned(),
            &Token::new("fixture"),
            None,
        );
        let session_json = format!(
            "{{\"repo_slug\":\"{}\",\"branch\":\"{}\",\"token\":\"{}\"}}",
            session.repo_slug, session.branch, session.token
        );
        ready(cache.put_meta("session", session_json.as_bytes())).unwrap();
        let mut store = WebVaultStore::new(cache);

        let event = ready(execute(
            &mut store,
            Command::Boot(Ok(None)),
            &NotModified,
            now,
            None,
        ));
        assert!(event.connected, "the cached session is restored");
        let early = event.vault.expect("the first frame publishes the files");
        assert_eq!(
            early.note(&VaultPath::new("Note 00.md").unwrap()),
            Some("# Note 00\n\nBody 00.\n")
        );
        assert_eq!(early.files.len(), NOTES, "every cached file is restored");
        assert_eq!(
            early.tree.children().len(),
            NOTES,
            "the tree follows the files"
        );
        assert!(
            !early.index.is_empty() && early.index.len() < NOTES,
            "the first frame carries a prefix of the index, not the whole vault"
        );

        let event = ready(execute(
            &mut store,
            Command::FinishWarmStart,
            &NotModified,
            now,
            None,
        ));
        assert!(event.result.is_ok());
        let ready_vault = event
            .vault
            .expect("the derived views publish a second snapshot");
        assert_eq!(ready_vault.index.len(), NOTES, "the full index arrived");
        assert_eq!(ready_vault.revision, store.content_revision());
        assert_eq!(
            ready_vault.files.as_ref(),
            store.files.as_ref(),
            "both snapshots share the cached files"
        );
    }
}
