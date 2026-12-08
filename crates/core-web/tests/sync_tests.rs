//! End-to-end tests of the web store against a scripted GitHub, over an in-memory cache.
//!
//! The mock serves responses in the exact order they are scripted and asserts each request's
//! method and URL, so a test that expects a `304` short-circuit fails when the store sends one
//! request more. Everything runs through `pollster::block_on`; no network, no real repository,
//! no real credential.

use std::cell::RefCell;
use std::collections::VecDeque;

use core_github::{HttpClient, HttpRequest, HttpResponse, Method, Repo, Token, TransportError};
use core_review::{EXAMS_PATH, REVIEWS_PATH, Rating};
use core_sync::blob_sha;
use core_vault::VaultPath;
use core_web::{
    CacheBackend, MemoryCache, WebSession, WebStoreError, WebSyncMeta, WebVaultStore, base_meta_key,
};
use time::OffsetDateTime;

const BASE: &str = "https://api.github.com";
const REPO: &str = "owner/vault";
const BRANCH: &str = "main";

fn path(raw: &str) -> VaultPath {
    VaultPath::new(raw).unwrap()
}

fn step(
    method: Method,
    url: &str,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) -> Step {
    Step {
        method,
        url: url.to_owned(),
        status,
        headers,
        body,
    }
}

fn get(url: &str, body: Vec<u8>) -> Step {
    step(Method::Get, url, 200, Vec::new(), body)
}

/// A scripted GitHub: consumes `script` in order, asserting each request's method and URL.
struct Mock {
    script: RefCell<VecDeque<Step>>,
    log: RefCell<Vec<HttpRequest>>,
}

impl Mock {
    fn new(script: Vec<Step>) -> Self {
        Self {
            script: RefCell::new(script.into()),
            log: RefCell::new(Vec::new()),
        }
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.log.borrow().clone()
    }

    fn requests_of(&self, method: Method, url: &str) -> usize {
        self.log
            .borrow()
            .iter()
            .filter(|request| request.method == method && request.url == url)
            .count()
    }
}

#[allow(async_fn_in_trait)]
impl HttpClient for Mock {
    async fn request(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.log.borrow_mut().push(request.clone());
        let step = self
            .script
            .borrow_mut()
            .pop_front()
            .expect("no scripted response left for this request");
        assert_eq!(step.method, request.method, "method of {}", request.url);
        assert_eq!(step.url, request.url, "unexpected request");
        Ok(HttpResponse {
            status: step.status,
            headers: step.headers,
            body: step.body,
        })
    }
}

fn repo() -> Repo {
    Repo::parse(REPO).unwrap()
}

// --- scripted responses ---------------------------------------------------

fn repo_info() -> Step {
    get(
        &format!("{BASE}/repos/{REPO}"),
        br#"{
            "name": "vault",
            "full_name": "owner/vault",
            "private": true,
            "default_branch": "main",
            "permissions": { "admin": true, "push": true, "pull": true }
        }"#
        .to_vec(),
    )
}

fn repo_info_public() -> Step {
    get(
        &format!("{BASE}/repos/{REPO}"),
        br#"{"name":"vault","full_name":"owner/vault","private":false,"default_branch":"main",
            "permissions": {"admin":true,"push":true,"pull":true}}"#
            .to_vec(),
    )
}

fn repo_info_no_push() -> Step {
    get(
        &format!("{BASE}/repos/{REPO}"),
        br#"{"name":"vault","full_name":"owner/vault","private":true,"default_branch":"main",
            "permissions": {"admin":false,"push":false,"pull":true}}"#
            .to_vec(),
    )
}

fn repo_unauthorized() -> Step {
    step(
        Method::Get,
        &format!("{BASE}/repos/{REPO}"),
        401,
        Vec::new(),
        br#"{"message":"Bad credentials"}"#.to_vec(),
    )
}

fn user() -> Step {
    get(
        &format!("{BASE}/user"),
        br#"{"login":"nacho","id":1,"name":"Nacho"}"#.to_vec(),
    )
}

fn ref_response(commit: &str, etag: Option<&str>) -> Step {
    step(
        Method::Get,
        &format!("{BASE}/repos/{REPO}/git/ref/heads/{BRANCH}"),
        200,
        etag.map(|tag| vec![("ETag".to_owned(), tag.to_owned())])
            .unwrap_or_default(),
        format!(r#"{{"ref":"refs/heads/main","object":{{"sha":"{commit}","type":"commit"}}}}"#)
            .into_bytes(),
    )
}

fn ref_not_modified(etag: &str) -> Step {
    step(
        Method::Get,
        &format!("{BASE}/repos/{REPO}/git/ref/heads/{BRANCH}"),
        304,
        vec![("ETag".to_owned(), etag.to_owned())],
        Vec::new(),
    )
}

fn ref_empty_repository() -> Step {
    step(
        Method::Get,
        &format!("{BASE}/repos/{REPO}/git/ref/heads/{BRANCH}"),
        409,
        Vec::new(),
        br#"{"message":"Git Repository is empty."}"#.to_vec(),
    )
}

fn commit_info(commit: &str, tree: &str) -> Step {
    get(
        &format!("{BASE}/repos/{REPO}/git/commits/{commit}"),
        format!(r#"{{"sha":"{commit}","tree":{{"sha":"{tree}","type":"tree"}},"parents":[]}}"#)
            .into_bytes(),
    )
}

fn tree_recursive(tree: &str, entries: &[(&str, &str)]) -> Step {
    let tree_json: Vec<String> = entries
        .iter()
        .map(|(entry_path, sha)| {
            format!(r#"{{"path":"{entry_path}","mode":"100644","type":"blob","sha":"{sha}"}}"#)
        })
        .collect();
    get(
        &format!("{BASE}/repos/{REPO}/git/trees/{tree}?recursive=1"),
        format!(
            r#"{{"sha":"{tree}","truncated":false,"tree":[{}]}}"#,
            tree_json.join(",")
        )
        .into_bytes(),
    )
}

fn blob(sha: &str, content: &[u8]) -> Step {
    get(
        &format!("{BASE}/repos/{REPO}/git/blobs/{sha}"),
        format!(
            r#"{{"sha":"{sha}","content":"{}"}}"#,
            base64_encode(content)
        )
        .into_bytes(),
    )
}

fn blob_created(sha: &str) -> Step {
    step(
        Method::Post,
        &format!("{BASE}/repos/{REPO}/git/blobs"),
        201,
        Vec::new(),
        format!(r#"{{"sha":"{sha}"}}"#).into_bytes(),
    )
}

fn tree_created(sha: &str) -> Step {
    step(
        Method::Post,
        &format!("{BASE}/repos/{REPO}/git/trees"),
        201,
        Vec::new(),
        format!(r#"{{"sha":"{sha}"}}"#).into_bytes(),
    )
}

fn commit_created(sha: &str) -> Step {
    step(
        Method::Post,
        &format!("{BASE}/repos/{REPO}/git/commits"),
        201,
        Vec::new(),
        format!(r#"{{"sha":"{sha}"}}"#).into_bytes(),
    )
}

fn ref_updated(commit: &str) -> Step {
    step(
        Method::Patch,
        &format!("{BASE}/repos/{REPO}/git/refs/heads/{BRANCH}"),
        200,
        Vec::new(),
        format!(r#"{{"ref":"refs/heads/main","object":{{"sha":"{commit}","type":"commit"}}}}"#)
            .into_bytes(),
    )
}

fn ref_not_fast_forward() -> Step {
    step(
        Method::Patch,
        &format!("{BASE}/repos/{REPO}/git/refs/heads/{BRANCH}"),
        422,
        Vec::new(),
        br#"{"message":"Update is not a fast forward"}"#.to_vec(),
    )
}

fn contents_seeded(commit: &str, tree: &str) -> Step {
    step(
        Method::Put,
        &format!("{BASE}/repos/{REPO}/contents/.app/.keep"),
        201,
        Vec::new(),
        format!(r#"{{"commit":{{"sha":"{commit}","tree":{{"sha":"{tree}"}}}}}}"#).into_bytes(),
    )
}

fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let value = (u32::from(first) << 16) | (u32::from(second) << 8) | u32::from(third);
        out.push(char::from(ALPHABET[((value >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((value >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((value >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(value & 63) as usize])
        } else {
            '='
        });
    }
    out
}

// --- helpers ---------------------------------------------------------------

fn token() -> Token {
    Token::new("github_pat_synthetic_test_only")
}

/// Connects and pulls the initial tree: one welcome note on `main`.
async fn initial_pull(store: &mut WebVaultStore<MemoryCache>, mock: &Mock) -> core_web::SyncReport {
    store
        .connect(token(), repo(), BRANCH.to_owned(), mock, NOW, false)
        .await
        .expect("the initial pull succeeds")
}

const NOW: i64 = 1_767_603_600; // 2026-01-05T09:00:00Z

/// One scripted response, expected to match the next request exactly.
struct Step {
    method: Method,
    url: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn initial_script() -> Vec<Step> {
    vec![
        repo_info(),
        user(),
        ref_response("c1", Some("\"et-1\"")),
        commit_info("c1", "t1"),
        tree_recursive("t1", &[("Welcome.md", "b1")]),
        blob("b1", b"# Welcome\n"),
    ]
}

fn connected_store() -> (WebVaultStore<MemoryCache>, Mock) {
    let mock = Mock::new(initial_script());
    let mut store = WebVaultStore::new(MemoryCache::new());
    let report = pollster::block_on(initial_pull(&mut store, &mock));
    assert_eq!(report.downloaded, 1);
    assert_eq!(report.head_sha.as_deref(), Some("c1"));
    assert_eq!(
        store.read_note("Welcome.md").as_deref(),
        Some("# Welcome\n")
    );
    (store, mock)
}

fn seeded_cache() -> MemoryCache {
    let cache = MemoryCache::new();
    let welcome = b"# Welcome\n".to_vec();
    let notes = b"#flashcards\n\nQ :: A\n".to_vec();
    let mut meta = WebSyncMeta::default();
    meta.sync_state
        .set_target(core_sync::SyncTarget::new(REPO, BRANCH));
    meta.sync_state
        .set_blob(&path("Welcome.md"), blob_sha(&welcome));
    meta.bases
        .insert("Welcome.md".to_owned(), blob_sha(&welcome));
    meta.last_commit = Some("c1".to_owned());
    meta.last_tree = Some("t1".to_owned());

    pollster::block_on(async {
        cache.put_file("Welcome.md", &welcome).await.unwrap();
        cache.put_file("Notes/One.md", &notes).await.unwrap();
        cache
            .put_meta(
                "session",
                &serde_json::to_vec(&WebSession::new(
                    &repo(),
                    BRANCH.to_owned(),
                    &token(),
                    Some("nacho".to_owned()),
                ))
                .unwrap(),
            )
            .await
            .unwrap();
        cache.put_meta("sync", &meta.to_json()).await.unwrap();
        cache.put_meta("base:Welcome.md", &welcome).await.unwrap();
    });
    cache
}

fn oauth_status(id: u64, target: Option<(&str, &str)>) -> Step {
    get(
        "/api/session",
        serde_json::json!({
            "authenticated": true, "expired": false, "user": {"id": id, "login": "owner"},
            "repo": target.map(|(repo, _)| repo), "branch": target.map(|(_, branch)| branch),
        })
        .to_string()
        .into_bytes(),
    )
}

fn oauth_bind() -> Step {
    step(
        Method::Post,
        "/api/session/target",
        200,
        Vec::new(),
        Vec::new(),
    )
}

fn via_service(mut step: Step) -> Step {
    step.url = format!("/api/github/vault{}", step.url.strip_prefix(BASE).unwrap());
    step
}

#[test]
fn oauth_expiry_keeps_edits_and_reviews_and_reconnect_pushes_the_original_queue() {
    pollster::block_on(async {
        let bound = Some((REPO, BRANCH));
        let mock = Mock::new(
            vec![
                oauth_status(42, None),
                oauth_bind(),
                oauth_status(42, bound),
            ]
            .into_iter()
            .chain(initial_script().into_iter().skip(2).map(via_service))
            .collect(),
        );
        let mut store = WebVaultStore::new(MemoryCache::new());
        store
            .open_oauth(repo(), BRANCH.into(), "", &mock, NOW)
            .await
            .unwrap();
        let baseline = store.meta.sync_state.clone();
        let cached = store.cache.get_meta("session").await.unwrap().unwrap();
        assert!(!String::from_utf8(cached.clone()).unwrap().contains("token"));
        assert!(!store.is_legacy_pat_origin());

        let note = "# Edited offline\n";
        store.save_note(&path("Welcome.md"), note).await.unwrap();
        let record = store
            .record_review(
                "Study.md#^c-test",
                Rating::Good,
                OffsetDateTime::from_unix_timestamp(NOW).unwrap(),
            )
            .await
            .unwrap();
        let review_bytes = store.files[REVIEWS_PATH].clone();
        assert_eq!(store.pending_count(), 2);

        let mut rejected_write = blob_created("rejected");
        rejected_write.status = 401;
        rejected_write.body = b"{\"error\":\"session_expired\"}".to_vec();
        *mock.script.borrow_mut() = [
            oauth_status(42, bound),
            via_service(ref_response("c1", None)),
            via_service(commit_info("c1", "t1")),
            via_service(rejected_write),
        ]
        .into();
        assert!(matches!(
            store.sync(&mock, NOW + 1).await,
            Err(WebStoreError::SessionExpired)
        ));
        assert_eq!(store.meta.sync_state, baseline);
        assert_eq!(store.pending_count(), 2);
        assert_eq!(
            store.cache.get_meta("session").await.unwrap().unwrap(),
            cached
        );

        // Reload from persistent storage before reconnecting, as on a return from OAuth.
        let mut store = WebVaultStore::new(store.cache);
        assert!(store.load_from_cache().await.unwrap());
        assert_eq!(store.review_records, [record]);
        assert_eq!(store.read_note("Welcome.md").as_deref(), Some(note));
        assert_eq!(store.meta.sync_state, baseline);
        assert!(matches!(
            store
                .open_oauth(repo(), "other-branch".into(), "", &mock, NOW + 2)
                .await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        assert!(matches!(
            store
                .open_oauth(
                    Repo::parse("owner/another-vault").unwrap(),
                    BRANCH.into(),
                    "",
                    &mock,
                    NOW + 2
                )
                .await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        *mock.script.borrow_mut() = [oauth_status(43, None)].into();
        assert!(matches!(
            store
                .open_oauth(repo(), BRANCH.into(), "", &mock, NOW + 2)
                .await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        *mock.script.borrow_mut() = [oauth_status(43, bound)].into();
        assert!(matches!(
            store.sync(&mock, NOW + 2).await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        *mock.script.borrow_mut() = [oauth_status(43, None)].into();
        assert!(matches!(
            store.reconnect_same_target(&mock, NOW + 2).await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        assert!(matches!(
            store.sign_out_keeping_no_token(&mock, false, false).await,
            Err(WebStoreError::TargetSwitchHasPendingChanges)
        ));
        assert!(!store.can_switch_target());

        let note_sha = blob_sha(note.as_bytes());
        let review_sha = blob_sha(&review_bytes);
        *mock.script.borrow_mut() = [
            oauth_status(42, None),
            oauth_bind(),
            oauth_status(42, bound),
        ]
        .into_iter()
        .chain(
            [
                ref_response("c1", None),
                commit_info("c1", "t1"),
                blob_created(&review_sha),
                blob_created(&note_sha),
                tree_created("t2"),
                commit_created("c2"),
                ref_updated("c2"),
            ]
            .into_iter()
            .map(via_service),
        )
        .collect();
        let report = store.reconnect_same_target(&mock, NOW + 3).await.unwrap();
        assert_eq!(report.uploaded, 2);
        assert_eq!(report.downloaded, 0);
        assert_eq!(report.head_sha.as_deref(), Some("c2"));
        assert!(store.can_switch_target());
        assert_eq!(store.files[REVIEWS_PATH], review_bytes);
        assert_eq!(store.read_note("Welcome.md").as_deref(), Some(note));
        assert_eq!(
            store.meta.sync_state.blob(&path(REVIEWS_PATH)),
            Some(review_sha.as_str())
        );
        assert!(mock.requests().iter().all(|request| {
            request
                .headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("Authorization"))
        }));
        assert!(mock.script.borrow().is_empty());

        *mock.script.borrow_mut() = [step(
            Method::Post,
            "/api/session/logout",
            204,
            Vec::new(),
            Vec::new(),
        )]
        .into();
        store
            .sign_out_keeping_no_token(&mock, false, false)
            .await
            .unwrap();
        assert!(store.session.is_none());
        assert!(store.cache.list_files().await.unwrap().is_empty());
        assert!(store.cache.get_meta("session").await.unwrap().is_none());
    });
}

// --- tests -----------------------------------------------------------------

#[test]
fn warm_start_rebuilds_files_index_and_cards_from_the_cache_alone() {
    let cache = seeded_cache();
    let mut store = WebVaultStore::new(cache);
    let has_session = pollster::block_on(store.load_from_cache()).expect("the cache loads");

    assert!(has_session);
    let session = store.session.as_ref().expect("the session is cached");
    assert_eq!(session.repo_slug, REPO);
    assert_eq!(session.branch, BRANCH);
    assert_eq!(session.login.as_deref(), Some("nacho"));

    assert_eq!(
        store.read_note("Welcome.md").as_deref(),
        Some("# Welcome\n")
    );
    assert!(store.index.contains(&path("Welcome.md")));
    assert!(store.index.contains(&path("Notes/One.md")));
    assert_eq!(store.vault_cards.len(), 1);
    let card = &store.vault_cards.all()[0];
    assert!(card.key().is_some(), "the card got its id while warming up");
    assert!(
        store.dirty_paths().contains("Notes/One.md"),
        "the id annotation is queued for the next push"
    );
    // The base stays in the cache; the store does not hold a copy of every synced file.
    // A three-way merge reads the one base it needs and verifies its blob SHA.
    assert!(
        store.bases.is_empty(),
        "a warm start does not load merge bases eagerly"
    );
    assert!(
        store.meta.bases.is_empty(),
        "the sync state alone records the blob SHAs"
    );
    assert_eq!(
        pollster::block_on(store.cache.get_meta("base:Welcome.md"))
            .unwrap()
            .as_deref(),
        Some(b"# Welcome\n".as_slice())
    );
    assert_eq!(store.last_synced_unix(), None, "no sync has run yet");
}

#[test]
fn etag_304_short_circuits_without_any_extra_request() {
    let (mut store, mock) = connected_store();
    let before = mock.requests().len();
    let revision = store.content_revision();

    let script = vec![ref_not_modified("\"et-1\"")];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).expect("the poll succeeds");

    assert!(report.up_to_date);
    assert_eq!(store.content_revision(), revision);
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.uploaded, 0);
    assert_eq!(
        mock.requests().len(),
        before + 1,
        "no request after the 304"
    );

    let poll = mock.requests().last().expect("the 304 poll").clone();
    assert_eq!(
        poll.url,
        format!("{BASE}/repos/{REPO}/git/ref/heads/{BRANCH}")
    );
    let sent_etag = poll
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("if-none-match"))
        .map(|(_, value)| value.as_str());
    assert_eq!(sent_etag, Some("\"et-1\""));
    assert_eq!(store.last_synced_unix(), Some(NOW + 60));
}

#[test]
fn local_edit_pushes_in_one_batch_and_tracks_the_new_base() {
    let (mut store, mock) = connected_store();
    let edited = "# Welcome\n\nEdited offline.\n";

    pollster::block_on(store.save_note(&path("Welcome.md"), edited)).expect("the save works");
    assert!(store.dirty_paths().contains("Welcome.md"));

    let revision = store.content_revision();
    let edited_blob = blob_sha(edited.as_bytes());
    let script = vec![
        ref_response("c1", Some("\"et-2\"")),
        // commit_batch: base tree, blob, tree, commit, guarded ref update
        commit_info("c1", "t1"),
        blob_created(&edited_blob),
        tree_created("t2"),
        commit_created("c2"),
        ref_updated("c2"),
    ];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW + 120)).expect("the push succeeds");

    assert_eq!(report.uploaded, 1);
    assert_eq!(
        store.content_revision(),
        revision,
        "a push alone changes only sync status"
    );
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.head_sha.as_deref(), Some("c2"));
    assert!(!report.up_to_date);
    assert!(!report.offline_queued);
    assert!(store.dirty_paths().is_empty());

    assert_eq!(
        store.meta.sync_state.blob(&path("Welcome.md")),
        Some(edited_blob.as_str()),
        "the state records the pushed blob"
    );
    assert_eq!(
        pollster::block_on(store.cache.get_meta("base:Welcome.md"))
            .unwrap()
            .as_deref(),
        Some(edited.as_bytes()),
        "the pushed bytes persist as the next merge base"
    );
    assert!(
        store.bases.is_empty(),
        "the pushed base is read from the cache only when a merge needs it"
    );
    assert_eq!(store.meta.last_commit.as_deref(), Some("c2"));
    assert_eq!(store.last_synced_unix(), Some(NOW + 120));
    // No tree walk happened: the unchanged branch needed no remote reads.
    assert_eq!(
        mock.requests_of(
            Method::Get,
            &format!("{BASE}/repos/{REPO}/git/trees/t1?recursive=1")
        ),
        1,
        "only the initial pull walked the tree"
    );
}

#[test]
fn conflicting_edits_preserve_both_versions_as_a_conflict_copy() {
    let base = b"hello\n";
    let mut initial = initial_script();
    *initial.last_mut().unwrap() = blob("b1", base);

    let mock = Mock::new(initial);
    let mut store = WebVaultStore::new(MemoryCache::new());
    pollster::block_on(initial_pull(&mut store, &mock));

    let local = "hello LOCAL\n";
    pollster::block_on(store.save_note(&path("Welcome.md"), local)).expect("the local edit saves");

    let remote = b"hello REMOTE\n";
    let remote_blob = blob_sha(remote);
    let local_blob = blob_sha(local.as_bytes());
    let script = vec![
        ref_response("c2", None),
        commit_info("c2", "t2"),
        tree_recursive("t2", &[("Welcome.md", &remote_blob)]),
        blob(&remote_blob, remote),
        // push: the copy and the local note, in path order
        commit_info("c2", "t2"),
        blob_created(&remote_blob),
        blob_created(&local_blob),
        tree_created("t3"),
        commit_created("c3"),
        ref_updated("c3"),
    ];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW)).expect("the sync reconciles");

    let copy = "Welcome (conflict 2026-01-05).md";
    assert_eq!(report.conflicts, [copy]);
    assert_eq!(report.uploaded, 2, "both versions are pushed");
    assert_eq!(report.downloaded, 0);
    assert_eq!(
        store.files.get("Welcome.md").map(Vec::as_slice),
        Some(local.as_bytes())
    );
    assert_eq!(
        store.files.get(copy).map(Vec::as_slice),
        Some(remote.as_slice())
    );
    assert_eq!(
        store.meta.sync_state.blob(&path("Welcome.md")),
        Some(local_blob.as_str())
    );
    assert_eq!(
        store.meta.sync_state.blob(&path(copy)),
        Some(remote_blob.as_str())
    );
    assert!(!store.dirty_paths().contains("Welcome.md"));

    // Resolving with the copy replaces the local note and removes the copy.
    pollster::block_on(store.resolve_conflict_keep(copy, true)).expect("the copy resolves");
    assert_eq!(
        store.files.get("Welcome.md").map(Vec::as_slice),
        Some(remote.as_slice())
    );
    assert!(!store.files.contains_key(copy));
    assert!(
        store.deleted_paths().contains(copy),
        "the pushed copy is deleted remotely"
    );
    assert!(store.dirty_paths().contains("Welcome.md"));
    assert!(store.conflict_copies().is_empty());
}

#[test]
fn concurrent_reviews_merge_line_by_line_and_retry_after_the_branch_moved() {
    let (mut store, mock) = connected_store();
    let review_time = OffsetDateTime::from_unix_timestamp(NOW).unwrap();
    pollster::block_on(store.record_review("Welcome.md#^c-1", Rating::Good, review_time))
        .expect("the review records");
    assert!(store.dirty_paths().contains(REVIEWS_PATH));

    let remote_review =
        br#"{"card_id":"Welcome.md#^c-1","ts":"2026-01-04T18:30:00Z","rating":3,"device":"phone","id":"phone-r1"}"#;
    let remote_blob = blob_sha(remote_review);
    let script = vec![
        // First attempt: the branch is where we left it, but the push loses the race.
        ref_response("c1", None),
        commit_info("c1", "t1"),
        blob_created("bA"),
        tree_created("tX"),
        commit_created("cX"),
        ref_not_fast_forward(),
        // Retry: the phone advanced the branch and appended its review.
        ref_response("c3", None),
        commit_info("c3", "t3"),
        tree_recursive("t3", &[("Welcome.md", "b1"), (REVIEWS_PATH, &remote_blob)]),
        blob(&remote_blob, remote_review),
        // Second attempt builds on the fetched head.
        commit_info("c3", "t3"),
        blob_created("bM"),
        tree_created("t4"),
        commit_created("c4"),
        ref_updated("c4"),
    ];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).expect("the retry wins");

    assert_eq!(report.head_sha.as_deref(), Some("c4"));
    assert_eq!(report.uploaded, 1, "the merged log is pushed once");
    assert!(report.conflicts.is_empty());
    assert!(!report.offline_queued);
    assert_eq!(
        mock.requests_of(
            Method::Patch,
            &format!("{BASE}/repos/{REPO}/git/refs/heads/{BRANCH}")
        ),
        2,
        "the ref update is retried once"
    );

    let log = store.read_note(REVIEWS_PATH).expect("the log is text");
    assert!(
        log.contains("\"device\":\"web\""),
        "the laptop review survives: {log}"
    );
    assert!(
        log.contains("\"device\":\"phone\""),
        "the phone review survives: {log}"
    );
    assert_eq!(store.review_records.len(), 2, "both reviews are recorded");
    assert!(store.dirty_paths().is_empty());
}

#[test]
fn sign_out_wipes_the_session_and_every_cached_file() {
    let cache = seeded_cache();
    let mut store = WebVaultStore::new(cache);
    assert!(pollster::block_on(store.load_from_cache()).expect("the cache loads"));
    assert!(store.files.contains_key("Welcome.md"));

    pollster::block_on(store.sign_out()).expect("the sign-out wipes the cache");
    assert!(store.session.is_none());
    assert!(store.files.is_empty());
    assert!(store.vault_cards.is_empty());
    assert!(store.review_records.is_empty());

    // A fresh store over the wiped cache starts from nothing.
    let mut reopened = WebVaultStore::new(store.cache.clone());
    let has_session = pollster::block_on(reopened.load_from_cache()).expect("the cache loads");
    assert!(!has_session, "no credential survives the sign-out");
    assert!(reopened.files.is_empty(), "no note survives the sign-out");
    assert!(reopened.meta.bases.is_empty());
    assert_eq!(reopened.last_synced_unix(), None);
}

#[test]
fn connect_refuses_bad_credentials_and_public_repositories_without_saving_a_session() {
    let mock = Mock::new(vec![repo_unauthorized()]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    let error =
        pollster::block_on(store.connect(token(), repo(), BRANCH.to_owned(), &mock, NOW, false))
            .expect_err("the token is rejected");
    assert!(
        matches!(
            error,
            WebStoreError::Github(core_github::GithubError::Unauthorized { .. })
        ),
        "{error}"
    );
    assert!(store.session.is_none());
    assert!(
        pollster::block_on(store.cache.get_meta("session"))
            .unwrap()
            .is_none()
    );

    let mock = Mock::new(vec![repo_info_public()]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    let error =
        pollster::block_on(store.connect(token(), repo(), BRANCH.to_owned(), &mock, NOW, false))
            .expect_err("a public repository needs a confirmation");
    assert!(matches!(error, WebStoreError::PublicRepository), "{error}");
    assert!(
        pollster::block_on(store.cache.get_meta("session"))
            .unwrap()
            .is_none()
    );

    let mock = Mock::new(vec![repo_info_no_push()]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    let error =
        pollster::block_on(store.connect(token(), repo(), BRANCH.to_owned(), &mock, NOW, false))
            .expect_err("a read-only credential cannot sync");
    assert!(
        matches!(error, WebStoreError::MissingWritePermission),
        "{error}"
    );
    assert!(
        pollster::block_on(store.cache.get_meta("session"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_empty_repository_is_seeded_and_accepts_the_first_push() {
    let mock = Mock::new(vec![
        repo_info(),
        user(),
        ref_empty_repository(),
        contents_seeded("c1", "t1"),
        ref_response("c1", Some("\"et-1\"")),
        commit_info("c1", "t1"),
        tree_recursive("t1", &[]),
    ]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    let report =
        pollster::block_on(store.connect(token(), repo(), BRANCH.to_owned(), &mock, NOW, false))
            .expect("the empty repository is seeded");
    assert_eq!(report.downloaded, 0);
    assert_eq!(report.head_sha.as_deref(), Some("c1"));
    assert!(report.up_to_date);
    assert_eq!(store.meta.last_commit.as_deref(), Some("c1"));

    let note = "# First note\n";
    pollster::block_on(store.save_note(&path("Notes/One.md"), note)).expect("the note saves");
    let note_blob = blob_sha(note.as_bytes());
    let script = vec![
        ref_response("c1", None),
        commit_info("c1", "t1"),
        blob_created(&note_blob),
        tree_created("t2"),
        commit_created("c2"),
        ref_updated("c2"),
    ];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).expect("the first push works");
    assert_eq!(report.uploaded, 1);
    assert_eq!(report.head_sha.as_deref(), Some("c2"));
}

#[test]
fn the_clock_reads_the_platform_wall_clock() {
    let secs = core_web::now_unix_secs();
    assert!(
        (1_600_000_000..=4_100_000_000).contains(&secs),
        "unexpected wall clock: {secs}"
    );
    let utc = core_web::now_utc();
    assert_eq!(utc.unix_timestamp(), secs);
    assert_eq!(core_web::today_utc(), utc.date());
}

#[test]
fn deleting_a_note_pushes_a_remote_deletion() {
    let (mut store, mock) = connected_store();
    pollster::block_on(store.delete_note(&path("Welcome.md"))).expect("the deletion records");
    assert!(store.deleted_paths().contains("Welcome.md"));
    assert!(!store.files.contains_key("Welcome.md"));

    let script = vec![
        ref_response("c1", None),
        commit_info("c1", "t1"),
        tree_created("t2"),
        commit_created("c2"),
        ref_updated("c2"),
    ];
    *mock.script.borrow_mut() = script.into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).expect("the deletion pushes");
    assert_eq!(report.uploaded, 0, "a deletion uploads no blob");
    assert!(store.deleted_paths().is_empty());
    assert!(store.meta.sync_state.blob(&path("Welcome.md")).is_none());
}

#[test]
fn merge_retry_uses_the_last_remote_edit_as_its_base() {
    pollster::block_on(async {
        let base = b"First\n\nMiddle\n\nLast\n";
        let remote = b"First\n\nRemote\n\nLast\n";
        let newer = b"First\n\nRemote changed again\n\nLast\n";
        let base_sha = blob_sha(base);
        let remote_sha = blob_sha(remote);
        let newer_sha = blob_sha(newer);
        let final_note = "Local\n\nRemote changed again\n\nLast\n";
        let final_sha = blob_sha(final_note.as_bytes());
        let mut store = WebVaultStore::new(MemoryCache::new());
        initial_pull(
            &mut store,
            &Mock::new(vec![
                repo_info(),
                user(),
                ref_response("c1", None),
                commit_info("c1", "t1"),
                tree_recursive("t1", &[("Note.md", &base_sha)]),
                blob(&base_sha, base),
            ]),
        )
        .await;
        store
            .save_note(&path("Note.md"), "Local\n\nMiddle\n\nLast\n")
            .await
            .unwrap();

        let mock = Mock::new(vec![
            ref_response("c2", None),
            commit_info("c2", "t2"),
            tree_recursive("t2", &[("Note.md", &remote_sha)]),
            blob(&remote_sha, remote),
            commit_info("c2", "t2"),
            blob_created(&blob_sha(b"Local\n\nRemote\n\nLast\n")),
            tree_created("attempt-tree"),
            commit_created("attempt-commit"),
            ref_not_fast_forward(),
            ref_response("c3", None),
            commit_info("c3", "t3"),
            tree_recursive("t3", &[("Note.md", &newer_sha)]),
            blob(&newer_sha, newer),
            commit_info("c3", "t3"),
            blob_created(&final_sha),
            tree_created("t4"),
            commit_created("c4"),
            ref_updated("c4"),
        ]);
        let report = store.sync(&mock, NOW).await.unwrap();
        assert!(report.conflicts.is_empty());
        assert_eq!(report.uploaded, 1);
        assert_eq!(store.read_note("Note.md").as_deref(), Some(final_note));
    });
}

#[test]
fn a_dirty_path_missing_from_the_cache_is_not_a_remote_deletion() {
    pollster::block_on(async {
        let cache = seeded_cache();
        cache.delete_file("Notes/One.md").await.unwrap();
        cache.delete_file("Welcome.md").await.unwrap();
        let mut meta = WebSyncMeta::from_json(&cache.get_meta("sync").await.unwrap().unwrap());
        meta.dirty_paths.insert("Welcome.md".into());
        cache.put_meta("sync", &meta.to_json()).await.unwrap();
        let mut store = WebVaultStore::new(cache);
        store.load_from_cache().await.unwrap();

        let sha = blob_sha(b"# Welcome\n");
        let mock = Mock::new(vec![
            ref_response("c1", None),
            commit_info("c1", "t1"),
            tree_recursive("t1", &[("Welcome.md", &sha)]),
            blob(&sha, b"# Welcome\n"),
        ]);
        let report = store.sync(&mock, NOW).await.unwrap();
        assert_eq!(report.downloaded, 1);
        assert_eq!(
            store.read_note("Welcome.md").as_deref(),
            Some("# Welcome\n")
        );
        assert!(store.dirty_paths().is_empty());
    });
}

#[test]
fn deleting_a_new_note_does_not_send_a_deletion_for_a_path_github_never_had() {
    let (mut store, _) = connected_store();
    pollster::block_on(async {
        let new = path("New.md");
        store.save_note(&new, "Not pushed yet").await.unwrap();
        store.delete_note(&new).await.unwrap();
        let mock = Mock::new(vec![ref_not_modified("\"et-1\"")]);
        assert!(store.sync(&mock, NOW).await.unwrap().up_to_date);
        assert!(!store.files.contains_key(new.as_str()));
    });
}

#[test]
fn pushing_an_edit_does_not_acknowledge_an_excluded_deletion() {
    let (mut store, _) = connected_store();
    pollster::block_on(async {
        let ignore = "Welcome.md\n";
        store.save_note(&path(".syncignore"), ignore).await.unwrap();
        store.delete_note(&path("Welcome.md")).await.unwrap();

        let mock = Mock::new(vec![
            ref_response("c1", None),
            commit_info("c1", "t1"),
            blob_created(&blob_sha(ignore.as_bytes())),
            tree_created("t2"),
            commit_created("c2"),
            ref_updated("c2"),
        ]);
        assert_eq!(store.sync(&mock, NOW).await.unwrap().uploaded, 1);
        assert!(store.deleted_paths().contains("Welcome.md"));
        assert!(store.meta.sync_state.blob(&path("Welcome.md")).is_some());
    });
}

#[test]
fn a_rating_preserves_malformed_log_bytes_and_the_append_order() {
    pollster::block_on(async {
        let cache = seeded_cache();
        let previous = b"{\"card_id\":\"Note.md#^q\",\"ts\":\"2026-01-06T00:00:00Z\",\"rating\":3,\"device\":\"other\"}\ninvalid \xff";
        cache.put_file(REVIEWS_PATH, previous).await.unwrap();
        let mut store = WebVaultStore::new(cache);
        store.load_from_cache().await.unwrap();
        let earlier = OffsetDateTime::from_unix_timestamp(NOW).unwrap();
        let record = store
            .record_review("Note.md#^q", Rating::Again, earlier)
            .await
            .unwrap();
        let mut expected = previous.to_vec();
        expected.push(b'\n');
        expected.extend_from_slice(record.to_jsonl().unwrap().as_bytes());
        assert_eq!(store.files[REVIEWS_PATH], expected);
        assert_eq!(store.review_records.len(), 2);
        assert_eq!(store.review_records[0], record);
    });
}

#[test]
fn session_and_meta_records_round_trip_through_the_cache() {
    let session = WebSession::legacy_pat(&repo(), BRANCH.to_owned(), &token());
    let json = serde_json::to_vec(&session).unwrap();
    let restored: WebSession = serde_json::from_slice(&json).unwrap();
    assert_eq!(restored, session);
    assert!(!format!("{restored:?}").contains("synthetic"));

    let mut meta = WebSyncMeta::default();
    meta.dirty_paths.insert("Notes/One.md".to_owned());
    meta.deleted_paths.insert("Notes/Gone.md".to_owned());
    meta.conflict_copies
        .push("Notes/One (conflict 2026-01-05).md".to_owned());
    let restored = WebSyncMeta::from_json(&meta.to_json());
    assert_eq!(restored, meta);
    assert_eq!(EXAMS_PATH, ".app/study/exams.jsonl");
}

#[test]
fn editing_one_note_preserves_other_index_records_and_card_ids() {
    pollster::block_on(async {
        let mut store = WebVaultStore::new(seeded_cache());
        store.load_from_cache().await.unwrap();
        let untouched = path("Welcome.md");
        let edited = path("Notes/One.md");
        let source_ptr = store.index.note(&untouched).unwrap().source().as_ptr();
        let existing_key = store.vault_cards.in_note(&edited)[0].key().unwrap();
        let draft = format!(
            "{}\nNew question :: New answer\n\n[[Welcome]]\n",
            store.read_note(edited.as_str()).unwrap(),
        );
        store.save_note(&edited, &draft).await.unwrap();

        assert_eq!(
            store.index.note(&untouched).unwrap().source().as_ptr(),
            source_ptr
        );
        assert_eq!(store.index.note(&edited).unwrap().links.len(), 1);
        let cards = store.vault_cards.in_note(&edited);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].key().as_deref(), Some(existing_key.as_str()));
        assert!(cards[1].key().is_some());
        assert_eq!(
            store.cache.get_file(edited.as_str()).await.unwrap(),
            store.files.get(edited.as_str()).cloned()
        );
        assert!(store.dirty_paths().contains(edited.as_str()));
    });
}

#[test]
fn a_failed_pull_retries_without_sending_the_unapplied_etag() {
    let welcome = b"# Welcome\n";
    let sha = blob_sha(welcome);
    let mut script = initial_script();
    script.truncate(4);
    script.extend([
        tree_recursive("t1", &[("Welcome.md", &sha)]),
        blob(&sha, welcome),
    ]);
    let mock = Mock::new(script);
    let mut store = WebVaultStore::new(MemoryCache::new());
    pollster::block_on(initial_pull(&mut store, &mock));
    let changed = b"# Remote update\n";
    let changed_sha = blob_sha(changed);
    let commit_url = format!("{BASE}/repos/{REPO}/git/commits/c2");
    *mock.script.borrow_mut() = vec![
        ref_response("c2", Some("\"et-2\"")),
        step(Method::Get, &commit_url, 500, Vec::new(), Vec::new()),
    ]
    .into();
    let revision = store.content_revision();
    assert!(pollster::block_on(store.sync(&mock, NOW + 60)).is_err());
    assert_eq!(store.content_revision(), revision);

    let before = mock.requests().len();
    *mock.script.borrow_mut() = vec![
        ref_response("c2", Some("\"et-2\"")),
        commit_info("c2", "t2"),
        tree_recursive("t2", &[("Welcome.md", &changed_sha)]),
        blob(&changed_sha, changed),
    ]
    .into();
    let report = pollster::block_on(store.sync(&mock, NOW + 120)).unwrap();
    assert!(
        !mock.requests()[before]
            .headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("if-none-match"))
    );
    assert_eq!(report.downloaded, 1);
    assert_ne!(store.content_revision(), revision);
    assert_eq!(
        store
            .index
            .note(&path("Welcome.md"))
            .unwrap()
            .source()
            .as_bytes(),
        changed
    );
}

/// The derived views a full reload builds from the same bytes.
fn assert_same_derived_views(
    left: &WebVaultStore<MemoryCache>,
    right: &WebVaultStore<MemoryCache>,
) {
    assert_eq!(left.files, right.files, "the file map matches");
    assert_eq!(left.tree, right.tree, "the explorer tree matches");
    assert_eq!(
        left.vault_cards.all(),
        right.vault_cards.all(),
        "the cards match"
    );
    assert_eq!(
        left.review_records, right.review_records,
        "the review records match"
    );
    assert_eq!(left.exams, right.exams, "the exams match");
    assert_eq!(
        left.index
            .notes()
            .map(|note| format!("{note:?}"))
            .collect::<Vec<_>>(),
        right
            .index
            .notes()
            .map(|note| format!("{note:?}"))
            .collect::<Vec<_>>(),
        "the index records match"
    );
}

fn reloaded_store(
    files: &std::collections::BTreeMap<String, Vec<u8>>,
) -> WebVaultStore<MemoryCache> {
    let cache = MemoryCache::new();
    pollster::block_on(async {
        for (raw, bytes) in files {
            cache.put_file(raw, bytes).await.unwrap();
        }
    });
    let mut store = WebVaultStore::new(cache);
    pollster::block_on(store.load_from_cache()).unwrap();
    store
}

#[test]
fn a_remote_edit_updates_only_its_note_and_matches_a_rebuild() {
    let welcome = b"# Welcome\n";
    let note = b"# One\n\nSee [[Welcome]].\n";
    let changed = b"# One\n\nSee [[Welcome]] and [[Notes/Gone]].\n";
    let welcome_sha = blob_sha(welcome);
    let note_sha = blob_sha(note);
    let changed_sha = blob_sha(changed);

    let mut script = vec![
        repo_info(),
        user(),
        ref_response("c1", Some("\"et-1\"")),
        commit_info("c1", "t1"),
        tree_recursive(
            "t1",
            &[("Welcome.md", &welcome_sha), ("Notes/One.md", &note_sha)],
        ),
        blob(&note_sha, note),
        blob(&welcome_sha, welcome),
    ];
    let mock = Mock::new(std::mem::take(&mut script));
    let mut store = WebVaultStore::new(MemoryCache::new());
    pollster::block_on(initial_pull(&mut store, &mock));

    let welcome_source = store
        .index
        .note(&path("Welcome.md"))
        .unwrap()
        .source()
        .as_ptr() as usize;
    let revision = store.content_revision();
    *mock.script.borrow_mut() = vec![
        ref_response("c2", Some("\"et-2\"")),
        commit_info("c2", "t2"),
        tree_recursive(
            "t2",
            &[("Welcome.md", &welcome_sha), ("Notes/One.md", &changed_sha)],
        ),
        blob(&changed_sha, changed),
    ]
    .into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).unwrap();

    assert_eq!(report.downloaded, 1);
    assert_eq!(
        store
            .index
            .note(&path("Welcome.md"))
            .unwrap()
            .source()
            .as_ptr() as usize,
        welcome_source,
        "the untouched note keeps its parsed record"
    );
    assert_eq!(
        store.index.note(&path("Notes/One.md")).unwrap().links.len(),
        2,
        "the pulled note is re-indexed"
    );
    assert_eq!(store.content_revision(), revision + 1, "one view batch");
    assert_same_derived_views(&store, &reloaded_store(&store.files));
}

#[test]
fn a_remote_note_without_card_ids_is_annotated_alone() {
    let welcome = b"# Welcome\n";
    let welcome_sha = blob_sha(welcome);
    let cards = b"#flashcards\n\nRemote question :: Remote answer\n";
    let cards_sha = blob_sha(cards);

    let mock = Mock::new(vec![
        repo_info(),
        user(),
        ref_response("c1", Some("\"et-1\"")),
        commit_info("c1", "t1"),
        tree_recursive("t1", &[("Welcome.md", &welcome_sha)]),
        blob(&welcome_sha, welcome),
    ]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    pollster::block_on(initial_pull(&mut store, &mock));

    *mock.script.borrow_mut() = vec![
        ref_response("c2", Some("\"et-2\"")),
        commit_info("c2", "t2"),
        tree_recursive(
            "t2",
            &[("Welcome.md", &welcome_sha), ("Notes/New.md", &cards_sha)],
        ),
        blob(&cards_sha, cards),
        // The freshly annotated note is pushed in the same sync.
        commit_info("c2", "t2"),
        blob_created("b-new"),
        tree_created("t3"),
        commit_created("c3"),
        ref_updated("c3"),
    ]
    .into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).unwrap();

    assert_eq!(report.downloaded, 1);
    assert_eq!(report.uploaded, 1);
    let saved = store
        .read_note("Notes/New.md")
        .expect("the new note is cached");
    assert!(
        saved.contains("Remote answer ^c-"),
        "the pulled card got an id: {saved}"
    );
    assert!(
        !store.dirty_paths().contains("Welcome.md"),
        "the other note is not queued"
    );
    assert_eq!(
        store.meta.sync_state.blob(&path("Notes/New.md")),
        Some("b-new"),
        "the annotated note reached the remote"
    );
    assert_eq!(store.vault_cards.in_note(&path("Notes/New.md")).len(), 1);
    assert_same_derived_views(&store, &reloaded_store(&store.files));
}

#[test]
fn a_save_and_a_304_poll_rewrite_only_the_pending_record() {
    fn read(cache: &MemoryCache, key: &str) -> Vec<u8> {
        pollster::block_on(cache.get_meta(key))
            .unwrap()
            .expect("the split record exists")
    }

    let (mut store, mock) = connected_store();
    let state = read(&store.cache, "sync:state");
    let bases = read(&store.cache, "sync:bases");
    let pending = read(&store.cache, "sync:pending");

    *mock.script.borrow_mut() = vec![ref_not_modified("\"et-1\"")].into();
    pollster::block_on(store.sync(&mock, NOW + 60)).unwrap();
    assert_eq!(
        read(&store.cache, "sync:state"),
        state,
        "a poll does not rewrite the state"
    );
    assert_eq!(
        read(&store.cache, "sync:bases"),
        bases,
        "a poll does not rewrite the bases"
    );
    assert_ne!(
        read(&store.cache, "sync:pending"),
        pending,
        "the poll persists the new sync time in the pending record"
    );

    pollster::block_on(store.save_note(&path("Welcome.md"), "# Welcome\n\nEdited.\n")).unwrap();
    assert_eq!(
        read(&store.cache, "sync:state"),
        state,
        "a save does not rewrite the state"
    );
    assert_eq!(
        read(&store.cache, "sync:bases"),
        bases,
        "a save does not rewrite the bases"
    );
    assert!(
        String::from_utf8(read(&store.cache, "sync:pending"))
            .unwrap()
            .contains("Welcome.md"),
        "the queued path is in the pending record"
    );
}

#[test]
fn a_legacy_meta_record_is_split_on_load() {
    let mut store = WebVaultStore::new(seeded_cache());
    pollster::block_on(store.load_from_cache()).unwrap();
    for key in ["sync:state", "sync:bases", "sync:pending"] {
        assert!(
            pollster::block_on(store.cache.get_meta(key))
                .unwrap()
                .is_some(),
            "{key} was written"
        );
    }

    // The split records alone restore the same session, queue and bases.
    pollster::block_on(store.cache.delete_meta("sync")).unwrap();
    let dirty = store.dirty_paths().clone();
    let mut reopened = WebVaultStore::new(store.cache.clone());
    pollster::block_on(reopened.load_from_cache()).unwrap();
    assert_eq!(reopened.dirty_paths(), &dirty);
    assert_eq!(reopened.meta.last_commit.as_deref(), Some("c1"));
    assert_eq!(
        reopened.meta.sync_state.blob(&path("Welcome.md")),
        Some(blob_sha(b"# Welcome\n").as_str())
    );
    // A base stays in the cache, verified by the SHA the sync state records, and is read
    // only when a three-way merge needs it.
    assert!(
        pollster::block_on(reopened.cache.get_meta(&base_meta_key("Welcome.md")))
            .unwrap()
            .is_some_and(|bytes| bytes == b"# Welcome\n"),
        "the merge base stays cached"
    );
}

#[test]
fn a_remote_deletion_removes_only_its_views() {
    let welcome = b"# Welcome\n";
    let note = b"#flashcards\n\nGone question :: Gone answer ^c-aaaa\n";
    let welcome_sha = blob_sha(welcome);
    let note_sha = blob_sha(note);

    let mock = Mock::new(vec![
        repo_info(),
        user(),
        ref_response("c1", Some("\"et-1\"")),
        commit_info("c1", "t1"),
        tree_recursive(
            "t1",
            &[("Welcome.md", &welcome_sha), ("Notes/One.md", &note_sha)],
        ),
        blob(&note_sha, note),
        blob(&welcome_sha, welcome),
    ]);
    let mut store = WebVaultStore::new(MemoryCache::new());
    pollster::block_on(initial_pull(&mut store, &mock));
    assert_eq!(store.vault_cards.len(), 1);
    let welcome_source = store
        .index
        .note(&path("Welcome.md"))
        .unwrap()
        .source()
        .as_ptr() as usize;
    let revision = store.content_revision();

    *mock.script.borrow_mut() = vec![
        ref_response("c2", Some("\"et-2\"")),
        commit_info("c2", "t2"),
        tree_recursive("t2", &[("Welcome.md", &welcome_sha)]),
    ]
    .into();
    let report = pollster::block_on(store.sync(&mock, NOW + 60)).unwrap();

    assert_eq!(report.downloaded, 0);
    assert!(!store.files.contains_key("Notes/One.md"));
    assert!(!store.index.contains(&path("Notes/One.md")));
    assert!(store.vault_cards.in_note(&path("Notes/One.md")).is_empty());
    assert_eq!(store.vault_cards.len(), 0, "its cards left with it");
    assert_eq!(
        store
            .index
            .note(&path("Welcome.md"))
            .unwrap()
            .source()
            .as_ptr() as usize,
        welcome_source,
        "the other note is untouched"
    );
    assert_eq!(store.content_revision(), revision + 1);
    assert!(store.meta.sync_state.blob(&path("Notes/One.md")).is_none());
    assert!(
        pollster::block_on(store.cache.get_meta("base:Notes/One.md"))
            .unwrap()
            .is_none(),
        "the dropped note's base leaves the cache"
    );
    assert_same_derived_views(&store, &reloaded_store(&store.files));
}
