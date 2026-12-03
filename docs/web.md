# Margen Web

In Phase 3, GitHub Actions (`.github/workflows/pages.yml` running `./scripts/web-build.sh`) compiles the Rune web app (`apps/margen-web`) to WebAssembly and publishes the static bundle to GitHub Pages. The app reads and writes notes and progress directly in the user's private repository through GitHub's REST API via browser `fetch` (`core-github` `FetchHttp`). Pages hosts only the static assets, not user notes. IndexedDB (`margen-web-v1`, implemented in `core-web::IndexedDbCache`) caches vault state and files locally to start warm and queue offline edits and card reviews.

## Architecture and initial scope

- `crates/core-web` provides the Rune-free browser engine: platform clock helpers (`js_sys::Date` on `wasm32` rather than panicking `SystemTime`), the `!Send` `CacheBackend` trait with an IndexedDB backend and in-memory test backend, ETag `304`-aware sync with `core_sync` three-way note merges (`merge3`) and lossless `.app/study/*.jsonl` merges (`merge_jsonl`), conflict copies, and FSRS review scheduling (`core-study` + `core-review`).
- `apps/margen-web` is a dedicated sibling Rune shell alongside desktop `apps/margen` rather than gating desktop-only `tokio`, `reqwest`, `notify`, `rustix`, and `LocalFs` modules across `apps/margen`. Both shells share 100% of the Rune-free `core-*` workspace crates while isolating platform I/O and desktop vs. mobile navigation cleanly.
- Reading, full-text/title search, basic Markdown source editing, and FSRS flashcard review work in one responsive layout: screens narrower than `720px` show one pane at a time (`Files`, `Note`, `Search`, `Study`) with safe-area padding and touch-sized (`>= 48px`) rating controls; wider screens show a sidebar beside the main pane.
- Do not open local folders or depend on a keyring or global shortcuts. Test network interruptions. The browser cache does not provide the same guarantees as a persistent desktop vault.
- `apps/margen-web` enables Rune's `webgl` feature alongside WebGPU (`CpuFirst::Auto`) and renders an inline notice via `on_gpu_fallback` plus a static WebAssembly/graphics fallback message in `index.html` if no supported graphics backend is available.

An unchanged ref poll and an upload-only sync update the sync status without rebuilding the vault view. Local Markdown edits reindex only the edited note and update its cards; warm starts read cached files and merge bases in bounded IndexedDB batches. Pulls still reconcile remote changes before publishing an updated view.

## Pairing

Pages is not an OAuth backend. The [GitHub REST API supports CORS](https://docs.github.com/en/rest/using-the-rest-api/using-cors-and-jsonp-to-make-cross-origin-requests), but that does not mean the browser can finish the desktop OAuth exchange at the authentication endpoint.

- **From desktop:** `core_github::PairingPayload` encodes `#token=<encoded>&repo=<owner/name>&branch=<branch>` purely in the URL fragment (never in query parameters, `Debug`, or error strings), and `core_github::QrMatrix` renders a quiet-zone QR code on desktop in `apps/margen` (`sync:pair-browser`). Pairing is enabled strictly when `GithubClient::check_pairing_scope` confirms `PairingScopeReport::SafeSingleRepo` (fine-grained token with push access to a private repository); broad classic OAuth tokens, read-only tokens, and public repositories cannot open pairing. On boot, `apps/margen-web` reads and removes `#...` via `core_web::read_and_clear_location_fragment` (`history.replaceState`) before external requests or sync run.
- **Manual token:** the sign-in screen lets users enter `owner/name`, branch, and a masked fine-grained personal access token scoped to the vault repository with Contents read/write access (with a direct link to GitHub token creation). Credentials are never sent to Pages, logged, or formatted into errors.
- `WebVaultStore::sign_out` clears both the stored `WebSession` credential and all cached vault files from IndexedDB so shared devices cannot reopen notes without reauthenticating. Theme and language preferences live separately in `localStorage` without credentials.

## Enable GitHub Pages

In the repository's **Settings > Pages**, set **Build and deployment > Source** to **GitHub Actions**. The `Pages` workflow already exists; do not add a starter workflow. Then open **Actions > Pages**, select **Run workflow**, and choose `main`. The build can succeed before Pages is enabled, but the deploy step will fail with HTTP 404 until GitHub has a Pages site for the repository.

## Build and verification

Follow the [web guide for the workspace's pinned Rune revision](../.agents/skills/margen-rune/SKILL.md#verify-changes). `./scripts/web-build.sh` reads the pinned `wasm-bindgen` version from `Cargo.lock` (`0.2.130`), compiles `margen-web` for `wasm32-unknown-unknown`, generates JS bindings (including `snippets/`), copies Rune's full Inter font faces, writes `.nojekyll` and a subpath-safe `index.html` using relative `./app.js` and `./app_bg.wasm`, and is invoked by `.github/workflows/pages.yml` on pushes to `main`.

Real browser verification still required before release: pair a synthetic test vault on a real phone browser (and GitHub Pages project subpath `/Margen/`), open a note, search, review offline and online, confirm the review reaches desktop, verify `#token=...` disappears immediately from the address bar, and confirm cached notes and remote access are gone after sign-out.
