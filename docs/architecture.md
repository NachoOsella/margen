# Architecture and development

The Rust core does not depend on Rune. `apps/margen` holds the desktop shell (`tokio`, `reqwest`, `notify`, native filesystem), and `apps/margen-web` holds the browser/mobile WebAssembly shell built on `core-web` and `core-github`'s `fetch` transport; both share the same Rune-free `core-*` crates. The [README Development](../README.md#development) section lists the build, test, wasm check, web bundle, and headless snapshot commands.

## Workspace

| Path | Responsibility | State |
| --- | --- | --- |
| `crates/core-vault` | Open vaults, manage files and paths, save atomically, and receive external changes. | Exists |
| `crates/core-markdown` | Parse Markdown, syntax highlight code, format math, and handle extensions such as wikilinks, tags, callouts, and cloze independently of rendering. | Exists |
| `crates/core-editor` | Edit Markdown: rope buffer, selections, undoable commands, live-preview decorations, folding, and find/replace. | Exists |
| `crates/core-index` | Maintain the search and backlinks indexes and support the quick switcher. Indexes are rebuildable. | Exists |
| `crates/core-github` | Call GitHub's REST API, pairing payload codec, QR encoder, and `reqwest`/`fetch` transports. | Exists |
| `crates/core-sync` | Track synced blobs, classify changes, merge text/`reviews.jsonl`/`exams.jsonl`, and build sync plans with conflict safety. | Exists |
| `crates/core-study` | Extract flashcards from Markdown notes cleanly on native and wasm. | Exists |
| `crates/core-review` | Schedule reviews with FSRS-5, manage append-only logs, exam plans, and study calendar data. | Exists |
| `crates/core-config` | Load and validate vault and device TOML configuration. | Exists |
| `crates/core-ai` | Build bounded note context and AI requests, handle ChatGPT OAuth, and decode streaming responses. | Exists (native transport; core builds for wasm) |
| `crates/core-workspace` | Desktop filesystem vault operations, mention linking, templates, bookmarks, and trash recovery. | Exists |
| `crates/core-web` | Browser-compatible IndexedDB/memory cache, wasm clock, ETag sync reconciliation, and study queue for Margen Web. | Exists |
| `apps/margen` | Desktop editor, views, graph, PDF, Mermaid, navigation, sync pairing QR UI, and native adapters. | Exists |
| `apps/margen-web` | Mobile-first Margen Web Rune reader, Markdown source editor, search, and FSRS review companion. | Exists |
| `scripts/web-build.sh` | Release/debug `wasm-bindgen` static bundler for Margen Web (matching `Cargo.lock` pin, fonts, `snippets/`). | Exists |
| `.github/workflows/pages.yml` | Build and deploy Margen Web static bundle to GitHub Pages. | Exists |

## Persistence and platforms

- The asynchronous `Storage` trait is the entry point for note storage. Desktop uses `LocalFs`; web uses `GitHubStore` with a browser cache. Both share the sync engine. Do not assume the web target has native filesystem access, a keyring, a file watcher, or native threads.
- Markdown is the source of truth. Desktop saves to a temporary file and renames it. Saving, indexing, and network requests stay off the rendering path. The desktop watcher detects changes made in other editors.
- `.app/` holds vault state. TOML settings, exams, and study progress sync with the notes. Window size, recent vaults, and credentials are device-specific. Search indexes do not sync.

### Vault appearance

`[appearance].theme` in `.app/settings.toml` names a built-in palette or a file at `.app/themes/<name>.toml`. Empty names and the Obsidian names follow `[appearance].mode`. Other built-in palettes use their own colors. A custom theme can declare a built-in `base` and override tokens under `[colors]`. Without a base, missing colors follow the Obsidian mode. The palette editor fixes the base to the one shown when the first edit is made, so saved edits look the same when reopened.

The colors of the note itself live in an optional `[markdown]` table: `title`, `h1` to `h6`, `bold`, `italic`, `underline`, `strike`, `code_text`, `highlight_bg`, `tag_text`, `link_underline`, `quote_border` and `list_marker`. A role a theme does not name follows the interface token it belongs to: the Obsidian presets keep their neutral ink, a custom theme inherits its base's roles, and a file written before the table existed loads without warnings. `to_toml` writes only the roles that differ from the base. The note text roles a reader draws pass through a contrast floor of 4.5:1 against the surface they sit on, so a dim custom pick still reads; surfaces, rails and link strokes are drawn as chosen.

Theme names use lowercase ASCII letters, numbers, hyphens, and underscores. Palette edits preview in memory until **Save theme** writes the file. A save refuses to overwrite a file changed since it was loaded. Deleting a theme moves its file to the vault trash. Font preferences store family names or comma-separated fallback lists, not font files. The fonts need to be installed on each device.

## Dependency evaluation

The [PRD](prd.md#technical-decisions) proposes `ropey` and Parley for the editor; `comrak` or `pulldown-cmark` for parsing; tree-sitter for highlighting; `tantivy` and `nucleo` for search; `notify` for desktop file watching; `reqwest` for GitHub; `keyring` for desktop credentials; `fsrs` for reviews; and `serde` with `toml` for configuration. Before pinning a core dependency, check that it builds for wasm. If the search engine does not fit that target, evaluate an in-memory web index.

Rune is pre-release. The [Rune skill](../.agents/skills/margen-rune/SKILL.md) explains how to pin a revision, check Cargo patches, and test the UI. During the prototype, evaluate Rune's existing text editing support before building a full editor. The prototype must preserve Markdown source and demonstrate responsive editing of a long note with basic live preview.

## Validation

Once the workspace exists, CI should check the core on native and `wasm32-unknown-unknown`. The numbers below are targets, not measured results. Use a synthetic vault with 10,000 notes and about 50 MB of Markdown on a midrange laptop. Record the hardware, OS, and whether the startup cache was cold.

| Measurement | Target |
| --- | ---: |
| Cold start to ready to type | < 300 ms |
| Open a note | < 16 ms |
| Keystroke to screen | < 8 ms |
| Quick switcher and full-text results | < 50 ms |
| Initial background indexing | < 5 s |
| Idle memory | < 150 MB |
| Installer size | < 30 MB |
| Text lost after a crash | At most 1 s |

Target Linux with X11 and Wayland, Windows 10+, macOS 13+, and supported web browsers. V1 should support full keyboard navigation, AA contrast in the default theme, UI scaling, English, and Spanish. Verify headless interaction, native performance, and real browser behavior separately.

## AI assistant (optional, desktop)

The optional desktop AI assistant uses `core-ai` for provider-independent requests and study tasks, paired with a Settings → AI page and a right-sidebar AI tab in `apps/margen` (`ai:open`, `ai:suggest-flashcards`, `ai:folder-flashcards`, `ai:sign-in`, `ai:sign-out`; headless scenes `ai-panel`, `ai-cards` and `ai-folder`). The `reqwest` transport is native-only; the rest of `core-ai` builds for `wasm32-unknown-unknown`. API-key providers, Ollama and web authentication are not implemented.

The vault's `[ai]` preferences default to disabled. The desktop shell requires explicit action before submitting any request containing note context, discloses the note/selection and character count in the panel, passes only confirmed requests to a worker thread, and applies worker events in FIFO order. Flashcard suggestions are validated with `core-study`. Folder generation sends the Markdown notes from the selected folder and its subfolders one note at a time, splitting long notes into bounded chunks. Each request uses the same optional study instructions. The app assigns each suggestion to the note used for that request. The provider is instructed to use the language of the note or source passage unless the user requests another language.

After confirmation, suggestions from notes or folders are appended to `AI Flashcards.md` at the vault root. The file is tagged `#flashcards` and groups each save by links to the source notes. The worker refuses to replace an unrelated file with the same name and checks for concurrent edits before writing. The original notes and manually written cards stay where they are.

The desktop sign-in uses the system browser and a listener bound to `127.0.0.1`. The worker stores credentials in `ai-auth.toml` beside `device.toml`, using owner-only file permissions on Unix. The separate `ai-host-id` survives sign-out. Account labels from the ID token are display hints, not verified identity claims. Plan requests require the granted `chatgpt.tokens.use.direct` scope.

The worker records request attempts in `.app/local/ai-log.jsonl`, which sync excludes. Each record contains the time, provider, model, action, optional note path and context character count. It contains no note body, prompt, generated output or credentials.
