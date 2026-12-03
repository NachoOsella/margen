# Margen Web

In Phase 3, GitHub Actions (`.github/workflows/pages.yml` running `./scripts/web-build.sh`) compiles the Rune web app (`apps/margen-web`) to WebAssembly and publishes the static bundle to GitHub Pages. The app reads and writes notes and progress directly in the user's private repository through GitHub's REST API via browser `fetch` (`core-github` `FetchHttp`). Pages hosts only the static assets, not user notes. IndexedDB (`margen-web-v1`, implemented in `core-web::IndexedDbCache`) caches vault state and files locally to start warm and queue offline edits and card reviews.

## Mobile reader experiment

`apps/margen-web-next` is a React and Vite prototype for comparing mobile reading with the current Rune web app. Its light and dark palettes, file tree, note path, and heading outline follow the desktop workspace. On narrow screens, Files and Outline open one at a time over the reader. The reader keeps the full note in the document for native scrolling and selection.

The prototype reads the synthetic vault in `fixtures/sample-vault`. It does not connect to GitHub or open private notes. The desktop app, Rust workspace, and production Pages deployment still use their existing builds.

Use Node.js 22.12 or newer, the repository's Rust toolchain with the wasm target, and the `wasm-bindgen` CLI pinned in [`index-wasm/Cargo.toml`](../apps/margen-web-next/index-wasm/Cargo.toml). The generated Wasm and bindings are not tracked.

```sh
npm --prefix apps/margen-web-next ci
npm --prefix apps/margen-web-next run build:index
npm --prefix apps/margen-web-next run dev
npm --prefix apps/margen-web-next run build
npm --prefix apps/margen-web-next run preview
```

The production build is static and uses relative asset URLs, so it can be served at a project subpath. Test the production builds on the same phone with the same Markdown. Measure time until the first readable note and check for dropped frames during touch scroll. Keep the HTTP cache state, graphics backend, and network conditions in the report. Use `fixtures/sample-vault/index/active-projects.md` to check horizontal table scroll without moving the page sideways, and `fixtures/sample-vault/System & Maintenance/Markdown kitchen sink.md` to check anchor links and content selection.

In a local Chromium baseline run at 412 × 839 CSS pixels with 4× CPU throttling and the HTTP cache disabled, the median time to read `active-projects.md` was 0.34 s for the prototype and 3.10 s for Rune (three runs each). React opened the note directly; Rune loaded the cached vault and opened the note from Files. A 50 kB synthetic expansion took 0.47 s and 3.15 s respectively. The 95th-percentile animation-frame gap during the tested swipe was about 17 ms for both builds. These are workflow timings on an emulated viewport, not measurements on a phone or a comparison between equivalent feature sets.

Find opens the quick switcher or full-text search. Backlinks appear below the note. These features use desktop `core-index` through a Rune-free Wasm adapter in a worker. The worker and its note requests start on demand, not on the reader's startup path.

Proposed follow-up: move reader Markdown parsing into a Rune-free worker and evaluate the same approach for FSRS. Reopening a private note from IndexedDB, editing, and sync are outside this experiment. Do not replace the deployed app with this build before those workflows have a migration path.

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
