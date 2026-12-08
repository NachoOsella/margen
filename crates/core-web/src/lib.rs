//! Browser-compatible vault cache, GitHub sync coordinator, and study engine for Margen Web.
//!
//! The crate is the Rune-free core of the web app:
//!
//! - [`CacheBackend`] isolates storage. The browser build uses [`IndexedDbCache`] (IndexedDB),
//!   and tests use [`MemoryCache`].
//! - [`WebVaultStore`] owns the cached vault and reconciles it with the user's private GitHub
//!   repository: ETag polling, three-way merges, conflict copies, and one guarded push per
//!   batch.
//! - [`study`] builds the Study Hub overview, deck and exam summaries, and review sessions from
//!   the cached cards and the append-only review log.
//!
//! Nothing here depends on Rune, and nothing calls a wall-clock source that panics on wasm:
//! the only clock access is [`clock`], which reads `js_sys::Date` on `wasm32` and `SystemTime`
//! natively. Credentials are redacted in every `Debug` implementation and never formatted into
//! error text.

pub mod cache;
pub mod clock;
pub mod oauth_http;
pub mod store;
pub mod study;

#[cfg(target_arch = "wasm32")]
pub mod idb;

pub use cache::{
    BASE_META_PREFIX, CacheBackend, CacheError, MemoryCache, SESSION_META_KEY, SYNC_META_KEY,
    WebAuthMode, WebSession, WebSyncMeta, base_meta_key,
};
pub use clock::{now_unix_secs, now_utc, today_utc};
#[cfg(target_arch = "wasm32")]
pub use oauth_http::SameOriginFetchHttp;
pub use oauth_http::{
    ServiceHttp, StartLoginResponse, WebAuthClient, WebAuthError, WebAuthStatus, WebAuthUser,
    WebRepoItem, WebRepoList,
};
pub use store::{SyncReport, VaultCards, WEB_DEVICE, WebStoreError, WebVaultStore};
pub use study::{
    SessionQueue, StudyHistory, StudySnapshot, WebCardPrompt, WebDeckSummary, WebExamSummary,
    WebStudyOverview, card_prompts, day_end, deck_of, deck_summaries, exam_summaries,
    format_interval, kind_label, overview, review_log, session_queue, states, study_snapshot,
};

#[cfg(target_arch = "wasm32")]
pub use idb::{
    IndexedDbCache, database_name, load_ui_pref, read_and_clear_location_fragment, save_ui_pref,
};
