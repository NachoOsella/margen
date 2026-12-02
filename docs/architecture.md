# Architecture and development

The Rust core does not depend on Rune. `apps/margen` contains the views and connects the core to desktop or browser capabilities. It is a single Rune app with two build targets. The crates marked *Exists* below are empty skeletons today; the rest are planned. The [README Development](../README.md#development) section lists the build, test, wasm check and headless snapshot commands.

## Workspace

| Path | Responsibility | State |
| --- | --- | --- |
| `crates/core-vault` | Open vaults, manage files and paths, save atomically, and receive external changes. | Exists |
| `crates/core-markdown` | Parse Markdown and extensions such as wikilinks, tags, callouts, and cloze independently of rendering. | Exists |
| `crates/core-editor` | Edit Markdown: rope buffer, selections, undoable commands, live-preview decorations, and find/replace. | Exists |
| `crates/core-index` | Maintain the search and backlinks indexes and support the quick switcher. Indexes are rebuildable. | Exists |
| `crates/core-github` | Call GitHub's REST API: Git Data blobs, trees, commits and refs, ETag polling, repository metadata, and the OAuth device flow, over a transport trait. | Exists |
| `crates/core-sync` | Track synced blobs, classify changes, merge text and build sync plans with conflict safety. | Exists |
| `crates/core-study` | Extract cards, schedule reviews with FSRS, and plan exams. | Planned |
| `crates/core-config` | Load and validate vault and device TOML configuration. | Exists |
| `apps/margen` | Editor, views, navigation, commands, and platform adapters. | Exists |
| `.github/workflows/pages.yml` | Build and deploy Margen Web in Phase 3. | Planned |

## Persistence and platforms

- The asynchronous `Storage` trait is the entry point for note storage. Desktop uses `LocalFs`; web uses `GitHubStore` with a browser cache. Both share the sync engine. Do not assume the web target has native filesystem access, a keyring, a file watcher, or native threads.
- Markdown is the source of truth. Desktop saves to a temporary file and renames it. Saving, indexing, and network requests stay off the rendering path. The desktop watcher detects changes made in other editors.
- `.app/` holds vault state. TOML settings, exams, and study progress sync with the notes. Window size, recent vaults, and credentials are device-specific. Search indexes do not sync.

### Vault appearance

`[appearance].theme` in `.app/settings.toml` names a built-in palette or a file at `.app/themes/<name>.toml`. Empty names and the Obsidian names follow `[appearance].mode`. Other built-in palettes use their own colors. A custom theme can declare a built-in `base` and override tokens under `[colors]`. Without a base, missing colors follow the Obsidian mode. The palette editor fixes the base to the one shown when the first edit is made, so saved edits look the same when reopened.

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

## AI is outside the MVP

The P2 proposal is an optional, feature-gated `core-ai` crate with an `AiProvider` trait for streaming and structured responses. Typed study tasks should not depend on a particular provider. The PRD proposes ChatGPT sign-in as the primary option, with an API key or Ollama as alternatives. Do not add AI SDKs or sign-in flows in the MVP. AI will be off by default and will not send notes without explicit user action. The first tasks and web authentication remain open.
