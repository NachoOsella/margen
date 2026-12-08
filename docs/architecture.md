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
| `crates/core-config` | Load and validate vault and device TOML configuration, including optional `[ai]` and `[vim]` settings and default hotkeys. | Exists |
| `crates/core-vim` | Interpret Vim keys for editing, reading, and navigation without depending on Rune. | Exists |
| `crates/core-ai` | Multi-provider AI protocol (ChatGPT sign-in, OpenAI API key, Ollama), the async agent loop, 12 typed agent tools, pedagogy prompts, bounded note context and resilient flashcard parsing. | Exists (native transport; core builds for wasm) |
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

### Desktop graph

The [Obsidian graph](https://help.obsidian.md/plugins/graph) is the interaction reference. Drag the background to pan and use the wheel or pinch to zoom at the pointer. Hover to highlight links, click a node to open its note without replacing the graph tab, and right-click for note actions. The gear opens the filters and local depth controls. The fit button or `0` frames the visible notes.

Margen builds topology from the vault index and runs the force layout on a Rune task thread. A local graph lays out only the selected note and its neighbours. The renderer consumes the most recent position snapshot and draws each dot as a rounded GPU primitive. At overview zoom it fades long links and hides labels that would crowd the view. Hovering a note always shows its label and links.

### Vault appearance

`[appearance].theme` in `.app/settings.toml` names a built-in palette or a file at `.app/themes/<name>.toml`. Empty names and the Obsidian names follow `[appearance].mode`. Other built-in palettes use their own colors. A custom theme can declare a built-in `base` and override tokens under `[colors]`. Without a base, missing colors follow the Obsidian mode. The palette editor fixes the base to the one shown when the first edit is made, so saved edits look the same when reopened.

The colors of the note itself live in an optional `[markdown]` table: `title`, `h1` to `h6`, `bold`, `italic`, `underline`, `strike`, `code_text`, `highlight_bg`, `tag_text`, `link_underline`, `quote_border` and `list_marker`. A role a theme does not name follows the interface token it belongs to: the Obsidian presets keep their neutral ink, a custom theme inherits its base's roles, and a file written before the table existed loads without warnings. `to_toml` writes only the roles that differ from the base. The note text roles a reader draws pass through a contrast floor of 4.5:1 against the surface they sit on, so a dim custom pick still reads; surfaces, rails and link strokes are drawn as chosen.

Theme names use lowercase ASCII letters, numbers, hyphens, and underscores. Palette edits preview in memory until **Save theme** writes the file. A save refuses to overwrite a file changed since it was loaded. Deleting a theme moves its file to the vault trash. Font preferences store family names or comma-separated fallback lists, not font files. The fonts need to be installed on each device.

### Vim input

Vim is off by default. `[vim]` in `.app/settings.toml` controls activation, starting mode, clipboard use, and scrolling. `escape_sequence` accepts two printable, non-whitespace ASCII characters, such as `"jk"`. The `[vim.normal]`, `[vim.visual]`, and `[vim.insert]` tables map Vim notation to a key sequence or action ID. `[vim.reading]` and `[vim.navigation]` map Vim notation to action IDs, such as `"<C-d>" = "half_page_down"`. An empty target unbinds a key.

The shell decides when to route input to the engines. The editor engine returns UTF-8 byte patches, selection endpoints, and requests for effects such as clipboard access or scrolling. Apply patches in order within one undo group and then set the selection. When the engine supplies a sequence deadline, call `tick` with the current editor text and selection if the deadline expires.

In Insert mode the editor engine leaves typing to the host field: a key that needs no buffered escape sequence (`jk`) or `[vim.insert]` mapping comes back unconsumed with no patches, and the engine only records it so `.` and a count can repeat the insertion. Replace mode and keys replayed from a buffer still produce patches. `gj`, `gk`, `zt`, `zb` and `zz` are host actions because only the layout knows wrapped lines and the viewport; `G` without a count lands on the last line, not after a final line break.

In the app, `apps/margen/src/vim.rs` is the adapter. The editor field offers each key to its tab's engine before Markdown commands and hotkeys; because Insert mode hands typing back, the field's own Enter and Tab (list continuation), `[[` link completion, IME, dead keys and undo coalescing work as they do without Vim. When a key reaches the window while the note's viewport, its tab, its history buttons or its view toggles have focus (or nothing does), the adapter routes it to the reader in Reading view or to the editor in Live Preview and Source, moving focus into the field on the first key, so `<C-w>h` never falls through to `Mod+W`. With Vim on, tab switches, history steps, splits, closed tabs, the explorer, the quick switcher, bookmarks and `Mod+E` put focus in the editor of an editable note. `<C-d>` and `gj` move the caret by the wrapped lines layout reports over the pane's measured height. Normal and Replace mode draw a solid block cursor and hide the caret bar, a mouse drag in Normal mode starts Visual mode, and the reader's `]]` and `[[` read heading positions from the layout. The reading view and the explorer tree route keys to their engines before the shell's hotkeys, so `<C-d>` or `<C-o>` scroll and navigate while unbound shortcuts such as `Mod+P` still reach the shell. In the explorer, `<Space>` previews a note without leaving the tree and `<C-w>w`, `<C-w>l`, `q` and `Esc` return to the note; the right sidebar and the bookmarks list take `j`, `k`, `gg`, `G`, `Esc` and `<C-w>`. With `navigation_motions` on, `<C-h>` and `<C-l>` move focus one panel left or right across the left sidebar (explorer, search, bookmarks), each split pane (editor, reader or graph canvas) and the right sidebar, opening the right sidebar from the last pane; past either end they are no-ops. Off macOS, Rune reports Ctrl+H with both `ctrl` and `cmd`, the same chord as `Mod+H`, so the adapter takes these chords before the hotkeys: Find and replace keeps Ctrl+H only with Vim off, in Insert mode and in text fields. Moving into a graph pane focuses its canvas, which also takes `<C-w>h`, `l` and `w`. The quick switcher and command palette move their selection with Ctrl+J/Ctrl+N and Ctrl+K/Ctrl+P. `editor:toggle-vim` toggles `vim.enabled` and can be bound in Settings → Hotkeys. Settings → Vim edits every `[vim]` key and validates mappings with `parse_sequence` before saving them; removing a mapping deletes its key so the default applies again. The status bar shows the mode while `show_mode_indicator` is on.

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

The optional AI assistant is split like the rest of the app: `crates/core-ai` holds the Rune-free protocol, agent loop, tools and pedagogy, and `apps/margen/src/ai/` holds the native worker, tool executor, persistence and panel. The `reqwest` transport (`reqwest_http.rs`) is native-only; the rest of `core-ai` builds for `wasm32-unknown-unknown`. Web authentication and a web AI panel are not implemented.

### `crates/core-ai`

- **Providers.** `ProviderAuth` selects how a request authenticates: `ChatGptOAuth` (ChatGPT sign-in, which requires the `chatgpt.tokens.use.direct` plan scope), `OpenAiApiKey` (an OpenAI-compatible Responses API with an optional `base_url`) or `Ollama` (a local or remote server). `AuthedClient` pairs a `ProviderAuth` with any `HttpClient` and implements `AiClient`, so the same code runs over `reqwest` on desktop and could run over `fetch`. `ProviderAuth::secrets()` lists what implementations must redact, and its `Debug` output never prints a secret. Errors distinguish context overflow, unknown models, unavailable servers, rate limits (with `retry_after_secs`) and the agent step limit.
- **Agent loop.** `agent::run_agent_turn` is a pure async loop over `AiClient` and a `ToolExecutor`: it streams a step, runs the tool calls the model asked for in order, appends each `FunctionCall` and `FunctionCallOutput` to the request, and stops at the first response without tool calls. Steps default to `DEFAULT_MAX_AGENT_STEPS = 8` and are clamped to `1..=MAX_AGENT_STEPS` (16); a last step that still asks for tools ends in `ToolLoopLimit`. Breaking out of `on_event` or a cancelled executor ends the turn with `Cancelled`.
- **Tools.** `tools.rs` defines 12 typed tools with strict JSON Schemas. Seven read tools inspect the vault and study state: `search_vault`, `read_note`, `list_folder`, `get_links`, `list_tags`, `get_study_overview` and `get_existing_cards`. Five proposal tools only describe a change for the user to review: `propose_edit_note`, `propose_create_note`, `propose_flashcards`, `propose_quiz_question` and `grade_student_answer`. `all_tool_definitions(allow_vault_reads)` drops the read tools when reads are off. A proposal tool's output tells the model the proposal is pending, never that it was applied; no tool writes to disk.
- **Pedagogy.** `PedagogyMode` (`Standard`, `SocraticTutor`, `Feynman`, `ExamCoach`) chooses the system instructions through `pedagogy::system_instructions`. Exam practice uses `propose_quiz_question` (question, hints, rubric points) and `grade_student_answer` (score level, strengths, gaps, citations and suggested cards). Flashcard requests follow `FLASHCARD_RULES` (one idea per card, minimum information, source facts only), and `flashcards_request_dedup` passes the cards that already exist so the model does not repeat them. `parse_flashcards_resilient` validates each card with `core-study` on its own, so one malformed card is dropped and counted instead of discarding the batch.
- **Context.** `user_turn_content` attaches the note, selection, backlink snippets and `@` mentions to the current user turn inside a `<context>` block. Earlier turns are stored exactly as sent, so the history stays an unchanged prefix for prompt caching when the user switches or edits notes. `build_note_context` bounds the context and cuts at line boundaries.

### `apps/margen/src/ai/`

- **Worker.** `AiWorker` (`worker.rs`) owns one long-lived thread with one current-thread Tokio runtime and one pooled `ReqwestHttp`, so TLS sessions and HTTP/2 connections are reused. Commands run in order, and each one except `Cancel` ends with exactly one `Finished` event carrying its `request_id`; `Cancel { request_id }` stops one request. `SignOut` cancels everything in flight and is then queued, so it is never dropped behind a busy request. An unexpected `401` triggers one credential refresh and retry. A `429` is retried at most twice, waiting for `Retry-After` clamped to 15 seconds. Folder flashcards stream `FolderProgress` and each note's cards as they arrive; a failed note is reported and skipped without losing the cards already generated.
- **Snapshot and tools.** `VaultSnapshot` (`tools.rs`) combines an `Arc<Index>`, the unsaved editor buffers and a `StudySnapshot` (due, new and mature counts, retention, weakest notes and upcoming exams with their pace). `VaultToolExecutor` answers the read tools from it, reading other Markdown files on demand through a validated `VaultPath`; hidden folders such as `.app/` and `.git/` are never readable. Proposal tools are validated and queued for the panel. `diff.rs` is deterministic and never touches disk: `compute_edit_diff` checks that `old_text` matches exactly once and produces the unified hunks of a Diff Card, `apply_edit_text` produces the confirmed text, and `validate_new_note_path` decides whether a proposed note may be created.
- **Sessions and audit.** Chat sessions persist per device in `.app/local/ai-sessions/` (`sessions.rs`), one JSON file per session, written atomically with `0o600` permissions; directory creation uses `O_NOFOLLOW`, so a symlink cannot redirect chats into a synced folder. Sync never uploads `.app/local/`. The worker appends one metadata record per request and per tool call to `.app/local/ai-log.jsonl`: time, provider, model, action, optional note path, context character count and `tool_name`. It never records note bodies, prompts, tool arguments, generated output or credentials.
- **Permissions.** Read tools run only in Agent mode and only while `[ai].allow_vault_reads` is on; each call appears in a collapsible trace in the panel. Writes always go through a reviewable proposal card. Accepting an edit to an open note applies it as one `TextEdit::undo_group`, so `Ctrl+Z` reverts it. Edits to closed notes and new notes run as `LibraryJob::ApplyAiEdit` and `LibraryJob::CreateAiNote` off the UI thread, through `Workspace::write_note_if`, which refuses to write when the note changed after the proposal was made.
- **UI.** `view.rs` draws the panel (model dropdown, Ask/Agent switch, pedagogy selector, session history, context chips and a multiline composer). `markdown.rs` renders replies with an AST cache keyed by source, so streaming does not reparse every frame. `proposals.rs` draws the agent trace and the diff, new-note, flashcard, quiz and rubric cards. `mentions.rs` drives the `@` popup (notes, folders, `#tags`) and the `/` slash commands. `inline.rs` is the `Mod+K` inline bar over the editor, which rewrites the selection or writes at the caret with a diff preview and one-step undo. Headless scenes: `ai-panel`, `ai-agent`, `ai-quiz`, `ai-cards`, `ai-inline` and `ai-folder`.

### Configuration and credentials

`[ai]` in `.app/settings.toml` defaults to disabled. Its fields are `enabled`, `model`, `provider` (`chatgpt`, `openai` or `ollama`), `mode` (`ask` or `agent`, default `agent`), `pedagogy` (`standard`, `socratic_tutor`, `feynman` or `exam_coach`), `allow_vault_reads` (default `true`), `max_agent_steps` (default 8, warned and clamped outside `1..=16`), `base_url` (empty for the provider default) and `flashcard_target` (`central_file` for `AI Flashcards.md`, or `current_note`). Default hotkeys bind `ai:open` to `Mod+Shift+A` and `ai:inline` to `Mod+K`; `ai:new-chat` and `ai:toggle-mode` are unbound commands. Other commands include `ai:suggest-flashcards`, `ai:folder-flashcards`, `ai:weak-topics`, `ai:sign-in` and `ai:sign-out`.

The shell requires explicit action before sending note context, discloses the attached note, selection or mentions and their character count, and applies worker events in FIFO order. The provider is told to answer in the language of the note or source passage unless the user asks for another.

Credentials never live in vault settings. ChatGPT sign-in uses the system browser and a listener bound to `127.0.0.1`. The worker stores OAuth tokens and API keys in `ai-auth.toml` beside `device.toml`, with owner-only permissions on Unix. The separate `ai-host-id` survives sign-out. Account labels from the ID token are display hints, not verified identity claims.

Accepted flashcards go to `AI Flashcards.md` at the vault root (tagged `#flashcards`, grouped by links to the source notes) or, with `current_note`, to the note they came from. The worker refuses to replace an unrelated file with the same name and checks for concurrent edits before writing. Folder generation covers a folder and its subfolders, the vault root or every note with a `#tag`, sending one note at a time and splitting long notes into bounded chunks.
