# Margen Web

GitHub Pages hosts the [sample reader](https://nachoosella.github.io/margen/) and the [private vault client](https://nachoosella.github.io/margen/vault/). Both are static builds. Only the sample notes ship with Pages; the vault client uses GitHub's REST API directly.

## Install in Chrome

Open the [sample reader](https://nachoosella.github.io/margen/) to install **Margen**, or open the [private vault client](https://nachoosella.github.io/margen/vault/) to install **Margen Vault**. To create a shortcut for the private client, use that base URL, not a pairing link.

- On desktop, open Chrome's menu and choose **Cast, save, and share > Install page as app**. Choose **Create shortcut** instead to open the page in a browser tab.
- On Android, open Chrome's menu and choose **Add to Home screen** or **Install and create shortcut**, depending on the Chrome version. Choose **Install** for an app window or **Create shortcut** for a link.

Each app starts at its own route in a standalone window. The vault client uses its start URL as its app ID, so it installs separately from the reader and works under other hosting subpaths. Its manifest and icons are included in the standalone build. Installation adds no offline support or service worker and does not change how the private client stores credentials or vault data.

## Mobile reader experiment

`apps/margen-web-next` is a React and Vite prototype for comparing mobile reading with the Rune web app. Its file tree, note path, and heading outline follow the desktop workspace. On narrow screens, Files and Outline open one at a time over the reader. The reader keeps the full note in the document for native scrolling and selection. [Reader settings](../apps/margen-web-next/README.md#settings) default to Material Gruvbox Dark Hard (matching Obsidian's Material Gruvbox theme), with Light, Dark, and System presets, plus per-style colors, reading font, size, and spacing.

The reader only opens the synthetic vault in `fixtures/sample-vault`. **Connect a vault** opens the separate Rune client.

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

Find opens the quick switcher or full-text search using desktop `core-index` through a Rune-free Wasm adapter in a worker. Opening Find shows file names without starting the worker; the worker and its note requests start when you enter a query.

Open **Settings** from the top bar on phones or the left rail on wider screens. You can choose Gruvbox (default), System, Light, or Dark, adjust the reading font, text size, and line spacing, and hide note statistics. Changes apply immediately and stay in that browser. **Reset settings** restores the defaults without changing the open note.

JetBrains Mono is the default reading font. The reader bundles version 2.304 of the [JetBrains Mono variable fonts](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304) as WOFF2 under the [SIL Open Font License](../apps/margen-web-next/public/licenses/JetBrainsMono-OFL.txt). The System Sans and System Serif options use fonts from the device.

Proposed follow-up: move reader Markdown parsing into a Rune-free worker and evaluate the same approach for FSRS. Private notes, editing, sync, and study stay in the Rune app.

## Rune web app development

The Rune client at `/vault/` connects to a private GitHub repository through the REST API and caches the vault in IndexedDB.

- `crates/core-web` provides the Rune-free browser engine: platform clock helpers (`js_sys::Date` on `wasm32` rather than panicking `SystemTime`), the `!Send` `CacheBackend` trait with an IndexedDB backend and in-memory test backend, ETag `304`-aware sync with `core_sync` three-way note merges (`merge3`) and lossless `.app/study/*.jsonl` merges (`merge_jsonl`), conflict copies, and FSRS review scheduling (`core-study` + `core-review`).
- `apps/margen-web` is a dedicated sibling Rune shell alongside desktop `apps/margen` rather than gating desktop-only `tokio`, `reqwest`, `notify`, `rustix`, and `LocalFs` modules across `apps/margen`. Both shells share 100% of the Rune-free `core-*` workspace crates while isolating platform I/O and desktop vs. mobile navigation cleanly.
- Reading, full-text/title search, basic Markdown source editing, and FSRS flashcard review work in one responsive layout: screens narrower than `720px` show one pane at a time (`Files`, `Note`, `Search`, `Study`) with safe-area padding and touch-sized (`>= 48px`) rating controls; wider screens show a sidebar beside the main pane.
- Do not open local folders or depend on a keyring or global shortcuts. Test network interruptions. The browser cache does not provide the same guarantees as a persistent desktop vault.
- `apps/margen-web` enables Rune's `webgl` feature alongside WebGPU (`CpuFirst::Auto`) and renders an inline notice via `on_gpu_fallback` plus a static WebAssembly/graphics fallback message in `index.html` if no supported graphics backend is available.

An unchanged ref poll and an upload-only sync update the sync status without rebuilding the vault view. Local Markdown edits reindex only the edited note and update its cards; warm starts read cached files and merge bases in bounded IndexedDB batches. Pulls still reconcile remote changes before publishing an updated view.

## Pairing

Pairing opens the Rune client at `/vault/`. The sample reader discards credentials from old pairing links that target its route. The web client uses a token to call GitHub directly; it does not perform the desktop OAuth exchange.

- **From desktop:** `core_github::PairingPayload` encodes `#token=<encoded>&repo=<owner/name>&branch=<branch>` purely in the URL fragment (never in query parameters, `Debug`, or error strings), and `core_github::QrMatrix` renders a quiet-zone QR code on desktop in `apps/margen` (`sync:pair-browser`). Pairing is enabled strictly when `GithubClient::check_pairing_scope` confirms `PairingScopeReport::SafeSingleRepo` (fine-grained token with push access to a private repository); broad classic OAuth tokens, read-only tokens, and public repositories cannot open pairing. On boot, `apps/margen-web` reads and removes `#...` via `core_web::read_and_clear_location_fragment` (`history.replaceState`) before external requests or sync run.
- **Manual token:** the sign-in screen lets users enter `owner/name`, branch, and a masked fine-grained personal access token scoped to the vault repository with Contents read/write access (with a direct link to GitHub token creation). Credentials are never sent to Pages, logged, or formatted into errors.
- `WebVaultStore::sign_out` clears both the stored `WebSession` credential and all cached vault files from IndexedDB so shared devices cannot reopen notes without reauthenticating. Theme and language preferences live separately in `localStorage` without credentials.

## Enable GitHub Pages

In the repository's **Settings > Pages**, set **Build and deployment > Source** to **GitHub Actions**. The `Pages` workflow already exists; do not add a starter workflow. Then open **Actions > Pages**, select **Run workflow**, and choose `main`. The build can succeed before Pages is enabled, but the deploy step will fail with HTTP 404 until GitHub has a Pages site for the repository.

## Build and verification

The [Pages workflow](../.github/workflows/pages.yml) checks that both lockfiles pin the same `wasm-bindgen` version. It builds the reader into `dist/web` and the Rune client into `dist/web/vault`. On a phone, test both routes under `/margen/`. Use a disposable private vault to test manual connection, QR pairing, and sign-out.

To build Rune separately, run `./scripts/web-build.sh --out dist/web-rune`. See the [workspace's pinned Rune guide](../.agents/skills/margen-rune/SKILL.md#verify-changes).

## GitHub sign-in on desktop

The desktop build ships with the **public** client ID of the Margen GitHub App
(`margen-notes`), whose **Device Flow** is enabled, so sign-in needs no configuration.
`MARGEN_GITHUB_APP_CLIENT_ID` overrides that client ID at build time or in the environment when
launching manually, for a different App. Follow the [desktop sync setup](sync.md#connecting) to
install the app for the vault repository and authorize it with the code shown in Margen. No
client secret is used. The legacy `MARGEN_GITHUB_CLIENT_ID` OAuth App and a fine-grained token
remain alternatives.
With expiring GitHub App tokens, sign in again when the token expires.
