# Margen Web

GitHub Pages hosts the [sample reader](https://nachoosella.github.io/margen/) and the legacy [private vault client](https://nachoosella.github.io/margen/vault/). Both are static builds. Only the sample notes ship with Pages; the Pages vault client calls GitHub's REST API directly with a fine-grained token.

The private web client can also be served from the same origin as the Margen authentication service in [`services/github-auth/`](../services/github-auth/README.md), a Cloudflare Worker with D1. There it offers [direct GitHub sign-in](#direct-github-sign-in), without a token or a paired desktop. The Pages route stays available during [migration](#migrating-from-the-pages-vault-route).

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

The Rune client in `apps/margen-web` connects to a private GitHub repository and caches the vault in IndexedDB. On the authentication service's origin it syncs through the service's [vault proxy](#direct-github-sign-in); on the Pages `/vault/` route it calls the REST API directly with a token.

- `crates/core-web` provides the Rune-free browser engine: platform clock helpers (`js_sys::Date` on `wasm32` rather than panicking `SystemTime`), the `!Send` `CacheBackend` trait with an IndexedDB backend and in-memory test backend, ETag `304`-aware sync with `core_sync` three-way note merges (`merge3`) and lossless `.app/study/*.jsonl` merges (`merge_jsonl`), conflict copies, and FSRS review scheduling (`core-study` + `core-review`).
- `apps/margen-web` is a dedicated sibling Rune shell alongside desktop `apps/margen` rather than gating desktop-only `tokio`, `reqwest`, `notify`, `rustix`, and `LocalFs` modules across `apps/margen`. Both shells share 100% of the Rune-free `core-*` workspace crates while isolating platform I/O and desktop vs. mobile navigation cleanly.
- Reading, full-text/title search, basic Markdown source editing, and FSRS flashcard review work in one responsive layout: screens narrower than `720px` show one pane at a time (`Files`, `Note`, `Search`, `Study`) with safe-area padding and touch-sized (`>= 48px`) rating controls; wider screens show a sidebar beside the main pane.
- Do not open local folders or depend on a keyring or global shortcuts. Test network interruptions. The browser cache does not provide the same guarantees as a persistent desktop vault.
- `apps/margen-web` enables Rune's `webgl` feature alongside WebGPU (`CpuFirst::Auto`) and renders an inline notice via `on_gpu_fallback` plus a static WebAssembly/graphics fallback message in `index.html` if no supported graphics backend is available.

An unchanged ref poll and an upload-only sync update the sync status without rebuilding the vault view. Local Markdown edits reindex only the edited note and update its cards; warm starts read cached files and merge bases in bounded IndexedDB batches. Pulls still reconcile remote changes before publishing an updated view.

## Direct GitHub sign-in

When the client is served by the authentication service, **Sign in with GitHub** is the default. The client asks the service for a session on load; if no service answers, as on the Pages route, it falls back to the [token form and pairing](#pairing).

1. Before redirecting, the sign-in screen explains that GitHub grants the [`repo`](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps) scope, which covers every repository the account can reach. Margen only uses the linked repository, but GitHub does not enforce that. Users who want a one-repository grant can still use a fine-grained token on the Pages route.
2. GitHub signs the user in if needed and asks them to authorize Margen. The service checks `state`, completes the exchange with S256 PKCE and the client secret, and returns the browser to the app. No credential appears in the URL.
3. The app shows the signed-in account with **Switch account**, and a searchable list of private repositories. Public and archived repositories are left out. Repositories the account cannot push to are shown as read-only and cannot be selected. Select **Create private repository** to make a new one. The repository's default branch is used unless you change it under **Advanced**.
4. Review the repository and branch, then link the vault. The service checks that the repository is active and private before binding it to the session.

### What the browser stores

- The service stores the OAuth access and refresh tokens encrypted in D1 and gives the browser an `HttpOnly; Secure; SameSite=Lax` session cookie. JavaScript and IndexedDB never receive the GitHub token.
- In IndexedDB, the `WebSession` for this mode is an `OAuthCookie` session: the account login and ID and the bound repository and branch, with no token. Notes, merge bases, and pending FSRS reviews use the same IndexedDB cache as the token mode.
- A session lasts up to 30 days. The service serializes token refreshes, so two tabs cannot rotate the same refresh token.

### Vault proxy

Sync uses `ServiceHttp` from `crates/core-web`, which rewrites GitHub repository requests to the same-origin `/api/github/vault/repos/<owner>/<repo>/…` and strips any `Authorization` header. The service attaches the credential and forwards only the Git Data, contents, and history operations that sync needs, and only for the repository bound to the session. It is not a general GitHub proxy. ETags, `304 Not Modified` responses, and rate-limit headers pass through unchanged. The service does not persist vault contents. Write requests must carry the expected `Origin` and `X-Margen-Request: 1`.

Workers limits apply: Git Data mutation bodies are capped at 8 MiB, so a base64-encoded attachment that fits the desktop limit may be too large for the web. See the [service README](../services/github-auth/README.md#staging-checklist).

### Session expiry, switching, and sign-out

- When the session expires or GitHub revokes the grant, the app shows **Reconnect**. Reconnecting to the same account, repository, and branch keeps the cached notes, the sync baseline, queued edits, and pending FSRS reviews in IndexedDB.
- **Switch account** and changing the repository are blocked while edits or reviews are queued. The app asks you to sync first, so queued work never goes to a different account or repository.
- **Sign out** deletes the service session and this browser's cache. **Sign out and revoke GitHub access** also asks GitHub to revoke Margen's grant, which revokes the whole grant: desktop connections made with **Sign in with GitHub** on that account then need **Reconnect** too. Both keep the pending-changes check: sync first, or explicitly choose to discard.

### Migrating from the Pages vault route

The service's origin and GitHub Pages are different origins, and IndexedDB is isolated per origin. The new client cannot see the old cache.

- Before switching, open the old `/vault/` route and sync any pending edits and reviews, or export them. Unsynced work stays only in the old origin's IndexedDB.
- Sign in on the new origin with GitHub. Do not copy the old fine-grained token to the new origin; it is not needed there. Revoke it on GitHub once the old route is no longer used.
- Then sign out of the old route to clear its cached vault and token.

## Pairing

Pairing opens the Rune client at the Pages `/vault/` route. The sample reader discards credentials from old pairing links that target its route. Pairing and the token form call GitHub directly with a fine-grained token; they do not use the authentication service. A desktop connection made with **Sign in with GitHub** cannot be paired, because its `repo` token is refused by the scope check below. Use [direct sign-in](#direct-github-sign-in) on the web instead.

- **From desktop:** the pairing QR carries the token, repository, and branch in the URL fragment, not in the query string. Margen checks that the selected repository is private, the token can push to it, and GitHub reports no classic OAuth scopes. This check cannot tell which other repositories the token can access. Confirm that you created the token for this repository only before pairing. On boot, the web client removes the fragment before making requests.
- **Manual token:** the sign-in screen lets users enter `owner/name`, branch, and a masked fine-grained personal access token scoped to the vault repository with Contents read/write access (with a direct link to GitHub token creation). Credentials are never sent to Pages, logged, or formatted into errors.
- Signing out of a token session clears the stored credential and cached vault files from IndexedDB. If changes are still pending, the web app asks you to sync them or explicitly discard them before signing out. Theme and language preferences live separately in `localStorage` without credentials.

## Enable GitHub Pages

In the repository's **Settings > Pages**, set **Build and deployment > Source** to **GitHub Actions**. The `Pages` workflow already exists; do not add a starter workflow. Then open **Actions > Pages**, select **Run workflow**, and choose `main`. The build can succeed before Pages is enabled, but the deploy step will fail with HTTP 404 until GitHub has a Pages site for the repository.

## Build and verification

The [Pages workflow](../.github/workflows/pages.yml) checks that both lockfiles pin the same `wasm-bindgen` version. It builds the reader into `dist/web` and the Rune client into `dist/web/vault`. On a phone, test both routes under `/margen/`. Use a disposable private vault to test manual connection, QR pairing, and sign-out. The Pages workflow does not deploy the authentication service or ship the client into its `assets/`; follow the [service README](../services/github-auth/README.md) for staging. Test direct sign-in on an actual phone browser, including the redirect, the cookie, **Reconnect**, and both sign-out options. Headless Rune scenes do not cover redirects or cookies.

To build Rune separately, run `./scripts/web-build.sh --out dist/web-rune`. Run `./scripts/web-build.sh --check-only` to verify the Wasm target and pinned `wasm-bindgen` CLI without building. See the [workspace's pinned Rune guide](../.agents/skills/margen-rune/SKILL.md#verify-changes).

## GitHub sign-in on desktop

Desktop defaults to **Sign in with GitHub**, which uses the same authentication service for the code exchange and then syncs directly with GitHub. Its tokens live in the OS credential store. The Margen GitHub App's Device Flow (`MARGEN_GITHUB_APP_CLIENT_ID`), the legacy `MARGEN_GITHUB_CLIENT_ID` OAuth App, and a fine-grained token remain alternatives. See [desktop sync setup](sync.md#connecting).
