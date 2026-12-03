# PRD: Margen, a Rune notes app with GitHub sync and study mode

November 29, 2026 · @Nacho

> English translation of the original PRD. See the [architecture](architecture.md), [sync](sync.md), [study](study.md), and [web](web.md) guides for findings and open implementation questions.

## Summary and vision

Margen is a native desktop notes app built with Rust and Rune. It aims to replace Obsidian for daily use: start in under 300 ms, look better, and automatically sync notes to a private GitHub repository without an Obsidian Sync subscription. Study mode turns class notes into spaced-repetition flashcards and plans reviews leading up to each exam.

Notes are plain `.md` files in a folder called a vault. They are compatible with Obsidian, so users can switch apps without migrating anything.

On a phone or someone else's computer, use Margen Web. It is the same app compiled to WebAssembly and published on GitHub Pages without a dedicated server.

The name Margen means the margin on a page, where you jot down what to review. The project uses the MIT license.

## Problem, goals, and non-goals

**Problem.** Obsidian uses Electron. It starts slowly, uses hundreds of megabytes of memory, and can get sluggish with plugins. Syncing across devices requires a paid subscription or community plugins such as obsidian-git, which can fail. Studying requires a separate app such as Anki and copying content already in the notes.

**Goals**

1. Match the Obsidian features people use daily: editor, links, backlinks, search, graph, templates, and daily notes.
2. Start, search, and type responsively with vaults of 10,000 notes.
3. Sync automatically to GitHub for free, without installing Git or using a terminal.
4. Customize themes, shortcuts, layouts, and fonts without plugins.
5. Study from the same notes using flashcards, spaced repetition, and exam plans.

**Non-goals for v1**

- Native mobile apps. On a phone, use Margen Web in the browser.
- Real-time collaborative editing.
- Compatibility with Obsidian's JavaScript and Electron plugins.
- Publishing notes on the web as with Obsidian Publish.

## Users and use cases

The primary user is a student who also works, switches between computers, takes class notes, documents work, and reviews for midterms and finals. Friends and classmates with similar needs are the second audience.

| Use case | Expected behavior |
| --- | --- |
| Take class notes | Open the app and start writing in under one second. Use shortcuts for headings, lists, code, and formulas. |
| Switch computers | Open the app on a second computer and find notes synced without manual steps. |
| Connect ideas | Type `[[` to link another note, inspect backlinks, and view a subject's graph. |
| Prepare for an exam | Choose the subject and date. The app plans daily reviews using flashcards from those notes. |
| Review for 15 minutes | Open today's session, answer cards, and rate recall. |
| Document work | Use daily notes, templates, and fast vault-wide search. |
| Read on a phone | Open the GitHub repository and read the rendered Markdown. |

## Design principles

1. **Files first.** A vault is a folder of `.md` files that any editor can read. Extra state, such as indexes and study progress, lives in a hidden `.app/` folder. The vault is self-contained: its repository stores notes, settings, exams, and study progress. Search indexes are rebuildable and do not sync.
2. **Keep the UI responsive.** No UI action waits for the network or disk. Sync, indexing, and saving run in the background.
3. **Good defaults, configurable UI.** The default theme should look good without setup. Users can change visual settings in configuration files.
4. **Keyboard first.** Every action has a command palette entry and an assignable shortcut. The mouse is optional.
5. **Never lose a note.** Keep both versions when sync conflicts. Send deletions to recoverable trash.
6. **No Margen account.** There is no Margen server. The app uses the user's devices and GitHub.

## Core features and Obsidian parity

V1 covers the everyday features that Obsidian ships by default. Priorities: **P0** = MVP, **P1** = v1.0, **P2** = after v1.0. See [the roadmap](#phased-roadmap) for when study and web ship.

### Vaults and files

| Feature | Details | Priority |
| --- | --- | --- |
| Open a vault | Open any folder and switch between vaults. | P0 |
| File explorer | Folder tree, create, rename, move with drag and drop, and configurable sorting. | P0 |
| Update links on rename | Update all inbound `[[links]]` when a note moves or is renamed. | P0 |
| File watcher | Reflect changes from another editor or Git immediately. | P0 |
| Attachments | Paste or drop images and PDFs into a configurable attachment folder. | P1 |
| Trash | Move deleted items to the vault's recoverable `.trash/` folder. | P1 |

### Editor

| Feature | Details | Priority |
| --- | --- | --- |
| Markdown live preview | Render Markdown and show its syntax only on the active line, as in Obsidian. | P0 |
| Source and reading modes | Switch with a shortcut. | P0 |
| Syntax | CommonMark and GFM, including tables, tasks, strikethrough, and footnotes. | P0 |
| Code blocks | Tree-sitter highlighting for common languages. | P0 |
| Formulas | Inline LaTeX `$...$` and block LaTeX `$$...$$`. | P1 |
| Callouts | Collapsible blocks such as `> [!note]` and `> [!warning]`. | P1 |
| Mermaid | Render diagrams in the editor. | P2 |
| Vim mode | Optional and off by default. | P2 |
| Editing commands | Undo and redo, multiple cursors, find and replace. | P0 |
| Outline | Show headings in a panel and jump to one on click. | P1 |
| Folding | Fold sections by heading and fold lists. | P1 |

### Links and organization

| Feature | Details | Priority |
| --- | --- | --- |
| Wikilinks | Autocomplete `[[note]]`, `[[note#heading]]`, and `[[note\|alias]]`. | P0 |
| Backlinks | List notes linking to the current note and show surrounding text. | P0 |
| Unlinked mentions | Find notes that mention the current note and offer to add a link. | P1 |
| Embeds | `![[note]]`, `![[note#section]]`, and `![[image.png]]`. | P1 |
| Tags | `#tag` and `#tag/subtag`, with counts in a tags panel. | P0 |
| Properties | Edit YAML frontmatter using fields for text, dates, lists, numbers, and checkboxes. | P1 |
| Graph view | Show the global graph or the current note's neighbors, with folder and tag filters and group colors. | P1 |

### Navigation and search

| Feature | Details | Priority |
| --- | --- | --- |
| Quick switcher | Ctrl+O, fuzzy search by name and alias. | P0 |
| Command palette | Ctrl+P, all app actions. | P0 |
| Full-text search | Search the vault with `tag:`, `path:`, `file:`, exact phrases, and regex. | P0 |
| Tabs and panels | Tabs, horizontal and vertical splits, and dockable side panels. | P0 |
| Favorites | Pin notes, searches, and folders. | P1 |
| Navigation history | Go back and forward through visited notes. | P0 |

### Productivity

| Feature | Details | Priority |
| --- | --- | --- |
| Daily notes | Open today's note with a shortcut, using a configurable template and folder. | P0 |
| Templates | Insert from the command palette, with `{{date}}`, `{{time}}`, and `{{title}}` variables. | P1 |
| Queries | Simple Dataview-style blocks that list notes by tag, folder, or property in a table or list. | P2 |
| Canvas | Infinite canvas for notes, images, and arrows in the compatible `.canvas` format. | P2 |
| Export | Export a note to PDF or HTML. | P2 |

## Customization

Settings live in TOML files. The settings screen edits those files, and saves reload them without restarting the app. Vault settings live in `.app/` and travel with the repository. Window size, recent vaults, and other device-specific settings stay local.

| Area | Options | Priority |
| --- | --- | --- |
| Themes | Tokens for background, text, accent, borders, and code syntax; light, dark, or system mode; shareable `.toml` themes. | P0 |
| Typography | Separate UI, editor, and code fonts; size, line height, and maximum line width. | P0 |
| Markdown styles | Size and color for each heading level and styles for links, tags, callouts, and quotes. | P1 |
| Shortcuts | Rebind any command, including sequences like `Ctrl+K Ctrl+T`. Provide Obsidian and VS Code presets. | P0 |
| Layout | Choose visible panels and their placement. Save named layouts such as Study and Writing. | P1 |
| Zen mode | Hide panels, center the text, and optionally enable typewriter scrolling. | P1 |
| Animation | Enable, reduce, or disable animation. Rune provides spring animations. | P1 |
| Behavior | Daily notes, attachment folder, wikilink or Markdown link format, and spellcheck language. | P0 |
| Snippets | Expand text shortcuts, such as `;date` into today's date. | P2 |
| Plugins | WebAssembly extensions using WASI, with an API for commands, panels, and Markdown processors. | P2 |

**Theme gallery.** Host community themes in a public GitHub repository and let users install them from the app (P2).

## GitHub sync

Each vault connects to a private GitHub repository and syncs automatically through the REST API without a Git installation. The sync engine lives in the shared core so Margen Web uses the same logic.

### Connecting

- Sign in with **OAuth device flow**: show a code in the app and authorize in a browser. Alternatively, use a fine-grained token scoped to one repository.
- Store the token in the system keyring: Keychain, Credential Manager, or Secret Service.
- Provide a setup wizard to create a private repository or choose an existing one and select a branch. The default is `main`.

Margen Web instead receives a token from desktop via QR code or from manual entry. See [Margen Web](#margen-web).

### Uploading changes

1. The watcher records modified files in `.app/sync-state` with the blob hash of the last synced version.
2. After 30 seconds without edits, on close, or on manual command, create one batch commit through the Git Data API. The delay is configurable. Create the blobs, tree, and commit, then update the ref.
3. Generate a configurable commit message with the date and device, such as `sync: 12 notes · notebook · 2026-11-29 19:50`.

### Downloading changes

- Poll the ref every 60 seconds while the app has focus. Use ETag to detect changes. An authenticated `304 Not Modified` response does not count toward the primary rate limit.
- If the ref changed, compare the trees and fetch only the new blobs.

### Conflicts

- If a note changed locally and remotely since the last sync, try a line-based three-way merge using the last synced version as the base.
- If the merge fails, save the remote version as `note (conflict 2026-11-29).md`. Notify the user and show a side-by-side view for resolution.
- Never overwrite conflicting content without keeping a copy.

### Offline use and limits

- Keep working offline. Queue changes and upload them when the network returns.
- Do not upload files over 50 MB. The PRD cites a 100 MB blob API limit. Warn the user and suggest Git LFS or excluding those files.
- Use `.syncignore` with `.gitignore` syntax to exclude paths.
- Show sync status: synced, uploading, offline, or conflict.

### History

- Show earlier versions of a note by reading the commits that changed it. Include a diff and a restore action (P1).

## Margen Web

Margen Web is the desktop app compiled to WebAssembly and published on GitHub Pages. It works on a phone or someone else's computer without installing anything and requires no dedicated server.

### How it works

- On each release, a GitHub Action builds the app for wasm and publishes it to GitHub Pages, for example `user.github.io/margen`.
- Pages does not store notes. The app reads and writes directly to the private vault repository using GitHub's API and the shared sync engine.
- Use IndexedDB for a local browser cache, faster starts, and short network interruptions.

### Serverless sign-in

A static page cannot complete GitHub's standard OAuth web application flow: the token exchange requires a client secret, and the authentication endpoint is not the CORS-enabled REST API. Margen Web gets a token in one of two ways:

1. **Pair from desktop (primary).** Select Link device in Margen desktop. Scanning its QR code opens Margen Web with the token in the URL fragment (`#token=...`). The browser does not send the fragment to the server. The page stores the token and clears the fragment. See [pairing requirements](web.md#pairing) for credential scope and handling.
2. **Enter a token manually.** Create a GitHub fine-grained token scoped to the vault repository with Contents read and write access. Paste it at sign-in. Provide step-by-step instructions and a direct link to the relevant GitHub page.

In both cases the browser stores the token, and signing out removes it. The desktop app uses GitHub device flow and keeps its token in the system keyring.

### Priorities

- Read and search notes and complete review sessions, the main workflows on a phone.
- Allow editing without optimizing for touch keyboards in the first version.
- Display one panel at a time on narrow screens and use large rating buttons during review.

### Limitations

- The initial target requires a browser with WebGPU. Show a clear unsupported-browser notice. See the [Rune web development guide](web.md#rune-web-app-development) for the graphics fallback used by this design.
- The web app does not open local folders or have a system keyring or global shortcuts.
- The first load downloads the full app.

## Study mode

Study mode turns notes into flashcards and plans reviews before exams. It uses **FSRS**, the spaced-repetition algorithm Anki has used since 2023, to schedule reviews for the desired retention with fewer repetitions.

### Flashcards in notes

Write cards directly in Markdown with syntax compatible with Obsidian's Spaced Repetition plugin:

| Type | Syntax | Priority |
| --- | --- | --- |
| Single-line question and answer | `What is a mutex? :: A mutual exclusion lock` | P0 |
| Reversed, generating two cards | `Mutex ::: Mutual exclusion lock` | P1 |
| Multiline | Question, a line containing `?`, and answer up to the next blank line. | P0 |
| Cloze | `The TCP handshake has ==3== steps`. Multiple blanks per line are allowed. | P0 |
| From headings | A note with `#flashcards` makes each heading a question and its contents the answer. | P1 |
| Image occlusion | Hide parts of a diagram and ask what they show. | P2 |

Each card gets a stable block reference at the end of the line, such as `^c-3f9a`. Editing a card's text does not reset its review history. Render formulas, code, and images as in the editor.

### Reviews

- **Daily session.** Queue cards due today and up to a configurable number of new cards, 20 by default.
- Show the question, reveal the answer, and rate it Again, Hard, Good, or Easy. The entire flow works with Space and `1` through `4`.
- Provide a way to jump to the source note for context.
- Filter by subject (folder or tag), exam, or note.
- **Quick review.** Review cards from the open note without updating their schedule.

### Exam planner

- Create an exam with a name, date, and scope defined by folders, tags, or notes.
- Calculate how many new cards to review each day to cover the scope by the exam. Raise the FSRS retention target from 90% to 95% in the final week by default.
- Show exams, estimated daily workload, and countdowns in a calendar.
- Warn when the plan will miss the deadline, for example, "340 new cards in 6 days: 57 per day." Offer to prioritize important notes.
- **Mock exam.** Run a timed test using cards in the exam's scope. Show results by topic without updating FSRS.

### Progress

- Show a study activity heatmap, streak, and cards by state: new, learning, or mature.
- Show observed retention by subject and a 30-day workload forecast.
- Identify weak topics by notes with the most failed reviews, with direct access to review them.

### Optional AI assistant (P2)

- Suggest flashcards from a note or selection. Users review suggestions before inserting them.
- Generate open-ended mock exam questions and evaluate answers against the note.
- Use ChatGPT sign-in as the primary option to access OpenAI models on the user's plan. Alternatives are a user-provided API key or a local Ollama model. AI is off by default and sends nothing without explicit action. See [AI readiness](#ai-readiness).

### Review persistence

Store review history in `.app/study/reviews.jsonl`, an append-only log with card, date, rating, and device. The log and exams sync with the vault's notes. The goal is to combine reviews from two devices without dropping records or changing earlier entries. Rebuild each card's state from the log. See [study persistence](study.md#persistence) for merge requirements.

## Non-functional requirements

Measure performance with a test vault of 10,000 notes (about 50 MB of Markdown) on a midrange laptop.

| Requirement | Target |
| --- | --- |
| Cold start to ready to type | < 300 ms |
| Open a note | < 16 ms, roughly one frame |
| Keystroke to screen | < 8 ms |
| Quick switcher and full-text search | Results in < 50 ms |
| Initial vault indexing | < 5 s in the background without blocking the UI |
| Idle memory | < 150 MB |
| Installer size | < 30 MB |
| Platforms | Linux (X11 and Wayland), Windows 10+, macOS 13+, and WebGPU browsers for Margen Web |
| Accessibility | Full keyboard navigation, AA contrast in the default theme, and UI scaling |
| Language | English and Spanish in v1 |
| Privacy | No telemetry by default. Only GitHub and the optional AI provider receive network requests. |
| Durability | Save atomically by writing to a temporary file and renaming it. A crash must not lose more than one second of text. |

## Technical architecture

Application logic lives in a Rust core without UI dependencies. The Rune UI sits on top of it to isolate changes in Rune's pre-release API and let the same logic compile to WebAssembly.

The original PRD references an architecture diagram that is not included in the export. See the [workspace guide](architecture.md#planned-workspace) for the six core modules.

Desktop and web use the same Rune app built for two targets: native and WebAssembly. To build the core for wasm from day one, access notes through a `Storage` trait (`LocalFs` on desktop and `GitHubStore` on web), use asynchronous network and disk I/O, allow an in-memory search index, and compile the core for `wasm32-unknown-unknown` on each commit in CI.

### Workspace structure

```text
crates/
  core-vault/
  core-markdown/
  core-index/
  core-sync/
  core-study/
  core-config/
apps/
  margen/          # One Rune UI crate, built for native and wasm
.github/workflows/
  pages.yml        # Build wasm and deploy to GitHub Pages
```

### Technical decisions

| Component | Proposed choice |
| --- | --- |
| UI | Rune pinned as a Git dependency to a `rev` from `dev`, targeting native and wasm. |
| Editor | Custom editor with a `ropey` buffer and Parley text layout, the same text layout engine Rune uses. |
| Markdown parser | `comrak` or `pulldown-cmark`, with extensions for wikilinks, tags, callouts, and cloze. |
| Code highlighting | Tree-sitter. |
| Search | `tantivy` for full-text search and `nucleo` for fuzzy matching in the quick switcher. Check whether they build for wasm. Otherwise, use an in-memory web index. |
| File watcher | `notify` on desktop only. |
| GitHub | `reqwest` against the REST API, including the Git Data API. The wasm build uses browser `fetch`. |
| Credentials | `keyring` on desktop and browser storage on web. |
| Spaced repetition | The Rust `fsrs` implementation. |
| Configuration | `serde` and `toml`, reloaded by the watcher. |
| Web | Build wasm with `wasm-bindgen` and publish on GitHub Pages using a GitHub Action. |

### AI readiness

AI is outside the MVP. Keep the core independent of providers so later work does not require changing existing features.

- **`core-ai` crate.** An `AiProvider` trait sends messages, streams responses, and requests structured output using JSON Schema. The UI and study mode use the trait rather than a specific provider.
- **Planned providers:**
  - **ChatGPT sign-in (primary).** The [OpenAI guide](https://developers.openai.com/siwc/token-sharing-open-source/sign-in) describes open-source apps using the user's ChatGPT plan without asking for an API key. OAuth with PKCE, dynamic client registration without a secret, and a `127.0.0.1` callback allow the desktop flow to run without a dedicated server.
  - **User-provided API key** for OpenAI or Anthropic.
  - **Local model via Ollama** without sending data off-device.
- **Shared credentials.** A common credential module for GitHub and AI uses the keyring and renews tokens in the core.
- **Typed study tasks.** `core-study` defines inputs and outputs for tasks such as generating flashcards, building a mock exam, evaluating an answer, and explaining a concept. Providers execute those tasks. Which tasks ship first is open.
- **Vault context.** Gather a size-limited set of notes, backlinks, and frequently missed cards.
- **Privacy.** Send data only after explicit action. Keep a local record of what was sent and to which provider.
- **Feature flag.** Build `core-ai` separately so the MVP includes no AI code.

**Mobile.** There is no native app. The initial Margen Web target uses a compatible browser on phones.

## Phased roadmap

Each phase has an exit criterion. Use the app daily as soon as the MVP is ready and let that use guide later work.

| Phase | Deliverables | Exit criterion |
| --- | --- | --- |
| 0. Prototype | Rune window, basic Markdown editing with Parley, and a GitHub commit via the Git Data API. | Write a long note with basic live preview and no noticeable lag, then see it committed on GitHub. |
| 1. MVP | P0 notes features: vault, file explorer, editor, wikilinks, backlinks, tags, search, quick switcher, command palette, tabs, daily notes, themes, shortcuts, and automatic sync. Build the core for wasm in CI. | Use it as the only notes app for two weeks without going back to Obsidian. |
| 2. Study | Single-line, multiline, and cloze cards; FSRS; daily session; exam planner; synced review log. | Prepare for a real midterm using only Margen. |
| 3. Margen Web | App built for wasm and hosted on GitHub Pages; reading, search, review; pairing from desktop by QR code or manual token entry. | Review the day's cards on a phone and see the progress sync to desktop. |
| 4. v1.0 | P1 features, including properties, embeds, graph, templates, LaTeX, callouts, version history, layouts, attachments, study statistics, reversed cards, and cards from headings. | Match everyday Obsidian use and provide installers for friends on all three desktop platforms. |
| 5. Extras | P2 features, including canvas, queries, WASM plugins, AI assistant, Mermaid, Vim mode, export, and theme gallery. | Prioritize according to user requests. |

Web precedes v1.0 because reviewing on a phone is the main mobile use case, and the core will already build for wasm in the MVP.

## Success metrics, risks, and open questions

### Success metrics

- Replace Obsidian entirely for one semester.
- Lose no notes to sync during that semester.
- Complete at least one review session per day during exam weeks and achieve at least 85% observed retention.
- Have five friends or classmates using Margen weekly two months after v1.0.
- Meet the performance targets in CI with the test vault.

### Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Rune is pre-release, has no API compatibility policy, and does not accept pull requests. | Upgrades may break the app, and framework bugs depend on upstream fixes. | Pin a `rev` from `dev`, update deliberately, keep logic out of the UI, and report issues early. |
| Rune may not provide an editor suited to Markdown live preview. | The editor could require the most work. | Prototype it in Phase 0. Evaluate Rune's text support and build on Parley as needed. |
| Some mobile browsers do not support WebGPU. | Margen Web may not open on certain phones. | Keep desktop primary and show an unsupported-browser notice. Evaluate other backends separately. |
| A core dependency may not compile for wasm. | Margen Web ships later or loses features. | Build the core for wasm in CI from the start and choose crates accordingly. |
| The browser stores a token. | Anyone with access to the browser may gain access to the vault repository. | Use a fine-grained token scoped to the vault, and remove it on sign-out. |
| ChatGPT sign-in for open-source apps may change its rules or limits. | AI may stop working with the user's plan. | Keep sign-in behind `AiProvider`, with API keys and Ollama as alternatives. |
| Two devices edit the same note. | Users may end up with duplicate or confusing versions. | Use three-way merges, conflict copies, and an append-only review log. |
| GitHub API rate limits, typically 5,000 requests per hour with a token. | Large vaults may sync slowly. | Batch commits, use ETags for polling, and pull differences between trees. |
| Obsidian parity, study, web, and AI make for a large scope. | The project may not ship. | Use phase exit criteria, use the MVP daily, and defer AI implementation. |

### Decisions and open questions

- **Decided: name.** Margen.
- **Decided: study progress.** Store it in the vault repository so each vault is self-contained.
- **Decided: license.** MIT and open source from the start.
- **Decided: mobile.** No native app. Build Margen Web for wasm and publish it on GitHub Pages.
- **Decided: no dedicated server.** The web app receives a token via a QR code from desktop or manual entry.
- **Decided: AI architecture.** Plan for `core-ai` and `AiProvider`, with ChatGPT sign-in as the primary provider.
- **Open: first AI tasks.** Decide which study tasks to implement first.
- **Open: AI on web.** ChatGPT sign-in needs a loopback callback unavailable to Margen Web. Should the web app receive a session from desktop, or use an API key only?
