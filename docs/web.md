# Margen Web

GitHub Pages serves only the [React sample reader](https://nachoosella.github.io/margen/). The former `/vault/` route is no longer published. Pages contains only static assets and the synthetic sample vault. It does not support private vaults, editing, sync, study, or pairing.

## Mobile reader experiment

`apps/margen-web-next` is a React and Vite prototype for comparing mobile reading with the Rune web app. Its file tree, note path, and heading outline follow the desktop workspace. On narrow screens, Files and Outline open one at a time over the reader. The reader keeps the full note in the document for native scrolling and selection. [Reader settings](../apps/margen-web-next/README.md#settings) include light, dark, and Gruvbox Material Dark Hard with a green accent, plus per-style colors, reading font, size, and spacing.

The prototype reads the synthetic vault in `fixtures/sample-vault`. It does not connect to GitHub or open private notes. The desktop app and Rust workspace are unchanged.

Use Node.js 22.12 or newer, the repository's Rust toolchain with the wasm target, and the `wasm-bindgen` CLI pinned in [`index-wasm/Cargo.toml`](../apps/margen-web-next/index-wasm/Cargo.toml). The generated Wasm and bindings are not tracked.

```sh
npm --prefix apps/margen-web-next ci
npm --prefix apps/margen-web-next run build:index
npm --prefix apps/margen-web-next run dev
npm --prefix apps/margen-web-next run build
npm --prefix apps/margen-web-next run preview
```

The production build is static and uses relative asset URLs, so it can be served at a project subpath. Chrome on Android can install the reader from its menu using the web app manifest. The manifest starts the app at the reader's subpath in a standalone window. Installation does not provide offline access. Test the production builds on the same phone with the same Markdown. Measure time until the first readable note and check for dropped frames during touch scroll. Keep the HTTP cache state, graphics backend, and network conditions in the report. Use `fixtures/sample-vault/index/active-projects.md` to check horizontal table scroll without moving the page sideways, and `fixtures/sample-vault/System & Maintenance/Markdown kitchen sink.md` to check anchor links and content selection.

In a local Chromium baseline run at 412 × 839 CSS pixels with 4× CPU throttling and the HTTP cache disabled, the median time to read `active-projects.md` was 0.34 s for the prototype and 3.10 s for Rune (three runs each). React opened the note directly; Rune loaded the cached vault and opened the note from Files. A 50 kB synthetic expansion took 0.47 s and 3.15 s respectively. The 95th-percentile animation-frame gap during the tested swipe was about 17 ms for both builds. These are workflow timings on an emulated viewport, not measurements on a phone or a comparison between equivalent feature sets.

Find opens the quick switcher or full-text search. Backlinks appear below the note. These features use desktop `core-index` through a Rune-free Wasm adapter in a worker. Opening Find shows file names without starting the worker. The worker and its note requests start when you enter a query or the backlinks section needs them.

Open **Settings** from the bottom bar on phones or the left rail on wider screens. You can follow the system theme or choose Light, Dark, or Gruvbox. Gruvbox uses the desktop's Gruvbox Material Dark Hard palette. You can also adjust the reading font, text size, and line spacing, and hide backlinks or note statistics. Changes apply immediately and stay in that browser. **Reset settings** restores the defaults without changing the open note.

JetBrains Mono is the default reading font. The reader bundles version 2.304 of the [JetBrains Mono variable fonts](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304) as WOFF2 under the [SIL Open Font License](../apps/margen-web-next/public/licenses/JetBrainsMono-OFL.txt). The System Sans and System Serif options use fonts from the device.

Proposed follow-up: move reader Markdown parsing into a Rune-free worker and evaluate the same approach for FSRS. Private notes, editing, sync, and study stay in the Rune app.

## Rune web app development

The previous Rune web app remains available for local development. It connects to a private GitHub repository through the REST API and caches the vault in IndexedDB. It is not part of the Pages artifact.

- `crates/core-web` provides the Rune-free browser engine: platform clock helpers (`js_sys::Date` on `wasm32` rather than panicking `SystemTime`), the `!Send` `CacheBackend` trait with an IndexedDB backend and in-memory test backend, ETag `304`-aware sync with `core_sync` three-way note merges (`merge3`) and lossless `.app/study/*.jsonl` merges (`merge_jsonl`), conflict copies, and FSRS review scheduling (`core-study` + `core-review`).
- `apps/margen-web` is a dedicated sibling Rune shell alongside desktop `apps/margen` rather than gating desktop-only `tokio`, `reqwest`, `notify`, `rustix`, and `LocalFs` modules across `apps/margen`. Both shells share 100% of the Rune-free `core-*` workspace crates while isolating platform I/O and desktop vs. mobile navigation cleanly.
- Reading, full-text/title search, basic Markdown source editing, and FSRS flashcard review work in one responsive layout: screens narrower than `720px` show one pane at a time (`Files`, `Note`, `Search`, `Study`) with safe-area padding and touch-sized (`>= 48px`) rating controls; wider screens show a sidebar beside the main pane.
- Do not open local folders or depend on a keyring or global shortcuts. Test network interruptions. The browser cache does not provide the same guarantees as a persistent desktop vault.
- `apps/margen-web` enables Rune's `webgl` feature alongside WebGPU (`CpuFirst::Auto`) and renders an inline notice via `on_gpu_fallback` plus a static WebAssembly/graphics fallback message in `index.html` if no supported graphics backend is available.

An unchanged ref poll and an upload-only sync update the sync status without rebuilding the vault view. Local Markdown edits reindex only the edited note and update its cards; warm starts read cached files and merge bases in bounded IndexedDB batches. Pulls still reconcile remote changes before publishing an updated view.

## Pairing

Pairing applies only to the Rune web app when served separately. The React reader discards pairing fragments from old links to the Pages root. The [GitHub REST API supports CORS](https://docs.github.com/en/rest/using-the-rest-api/using-cors-and-jsonp-to-make-cross-origin-requests), but that does not mean the browser can finish the desktop OAuth exchange at the authentication endpoint.

- **From desktop:** `core_github::PairingPayload` encodes `#token=<encoded>&repo=<owner/name>&branch=<branch>` purely in the URL fragment (never in query parameters, `Debug`, or error strings), and `core_github::QrMatrix` renders a quiet-zone QR code on desktop in `apps/margen` (`sync:pair-browser`). Pairing is enabled strictly when `GithubClient::check_pairing_scope` confirms `PairingScopeReport::SafeSingleRepo` (fine-grained token with push access to a private repository); broad classic OAuth tokens, read-only tokens, and public repositories cannot open pairing. On boot, `apps/margen-web` reads and removes `#...` via `core_web::read_and_clear_location_fragment` (`history.replaceState`) before external requests or sync run.
- **Manual token:** the sign-in screen lets users enter `owner/name`, branch, and a masked fine-grained personal access token scoped to the vault repository with Contents read/write access (with a direct link to GitHub token creation). Credentials are never sent to Pages, logged, or formatted into errors.
- `WebVaultStore::sign_out` clears both the stored `WebSession` credential and all cached vault files from IndexedDB so shared devices cannot reopen notes without reauthenticating. Theme and language preferences live separately in `localStorage` without credentials.

## Enable GitHub Pages

In the repository's **Settings > Pages**, set **Build and deployment > Source** to **GitHub Actions**. The `Pages` workflow already exists; do not add a starter workflow. Then open **Actions > Pages**, select **Run workflow**, and choose `main`. The build can succeed before Pages is enabled, but the deploy step will fail with HTTP 404 until GitHub has a Pages site for the repository.

## Build and verification

The [Pages workflow](../.github/workflows/pages.yml) builds the React index with the `wasm-bindgen` version in `apps/margen-web-next/index-wasm/Cargo.lock` and publishes the Vite bundle from `dist/web`. On a phone, test note links, heading anchors, search, and scrolling under the Pages project subpath `/margen/`.

To build Rune separately, run `./scripts/web-build.sh --out dist/web-rune`. See the [workspace's pinned Rune guide](../.agents/skills/margen-rune/SKILL.md#verify-changes).

## Optional: connect a private vault with GitHub

The GitHub Pages demo is unchanged and does not show the sign-in button. To enable login on the
React web app, deploy it with the same-origin Cloudflare Pages Functions in
`apps/margen-web-next/functions`. The optional private-vault screen reads Markdown and can
explicitly save edits to an existing note on the selected repository's default branch. Saves
check the original blob SHA; an upstream edit leaves the draft intact instead of overwriting it.
It does not yet include the legacy Rune client's offline private-vault cache, background sync,
attachments, or study. The separate Rune web client still supports PAT and QR pairing.

1. In GitHub developer settings, register a GitHub App. Set its **Callback URL** to
   `https://YOUR-PAGES-HOST/auth/github/callback`. Keep **Expire user authorization tokens**
   enabled. Set **Repository permissions → Contents → Read and write** and disable webhooks
   unless used elsewhere. If other accounts should install it, allow installations outside
   your account. On installation choose **Only select repositories** and select the private vault.
2. From `apps/margen-web-next`, copy `wrangler.example.toml` to `wrangler.toml`, set your
   Pages project name and exact HTTPS origin (no trailing slash), app slug and public client ID.
   Create the D1 database with `npx wrangler d1 create margen-auth`, copy in its ID,
   and run `npx wrangler d1 migrations apply margen-auth --remote`.
3. Set `GITHUB_CLIENT_SECRET` and `SESSION_ENCRYPTION_KEY` as **runtime secrets** in the
   Cloudflare Pages project. Generate a 32-byte base64 key locally with `openssl rand -base64 32`.
   Do not put either value in the repository, Vite variables, or a client binary.
4. With the same Rust and wasm-bindgen tooling used in CI, run `npm ci`, `npm run build:index`,
   `VITE_GITHUB_VAULT=1 npm run build`, and `npx wrangler pages deploy dist` from the app
   directory. The build flag only shows the entry point; it does not configure auth.
5. Smoke test using a disposable **private** vault: authorize, pick a repo, open a note, save an
   edit, and sign out. Also open a draft and change the same note on GitHub before saving; the
   browser should show a conflict and keep the draft. Verify that a repo you didn't select
   at installation cannot be opened.

The Functions relay private file contents between GitHub and the browser when using this optional
deployment; they don't persist notes. The browser gets an opaque secure HttpOnly cookie, not
the GitHub tokens. D1 stores encrypted GitHub credentials and expires/reaps sessions on sign-in.
Authentication and note responses are not cacheable. A different deployment origin needs its own
configured callback and session; no preview URL is implicitly trusted.

### Rune desktop

The desktop build ships with the **public** client ID of the Margen GitHub App
(`margen-notes`), whose **Device Flow** is enabled, so sign-in needs no configuration.
`MARGEN_GITHUB_APP_CLIENT_ID` overrides that client ID at build time or in the environment when
launching manually, for a different App. Install the app on the vault repository first. In the
sync panel, **Sign in with GitHub** opens the system browser when a code is ready. Enter that
code on GitHub, then Margen finishes automatically. No client secret is used. The legacy
`MARGEN_GITHUB_CLIENT_ID` OAuth App and manual PAT remain alternatives.
With expiring GitHub App tokens, desktop currently needs another sign-in when the token expires;
automatic token renewal in this PR is web-only.
