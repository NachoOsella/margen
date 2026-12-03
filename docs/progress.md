# Progress

Orchestrated build log. Visual reference: [Obsidian dark](reference/obsidian-dark.png).

Roles: implementers use `pi` `claude-code/claude-opus-5-5` (`thinking: medium`), UI/UX pass uses `pi` `claude-code/claude-opus-5-5` (`thinking: high`), and reviewers use `pi` `openai/gpt-6.2-sol` (`thinking: medium`). The orchestrator plans, coordinates waves (max 2 workers at a time), reviews snapshots, and tracks progress here.

## Commit format

Conventional Commits, one logical change per commit:

```
<type>(<scope>): <imperative summary, lowercase, no period>   # scope is required

<optional body: what and why>
```

- Types: `feat`, `fix`, `refactor`, `test`, `docs`, `build`, `chore`, `style`, `perf`.
- Scopes: `workspace`, `vault`, `markdown`, `index`, `config`, `sync`, `ui`, `editor`, `explorer`, `tabs`, `theme`, `palette`, `search`, `fixtures`, `docs`.
- Example: `feat(explorer): collapse and expand folders with arrow keys`.

## Latest checkpoint — Wave 8 Tooltips, hover craft & UI micro-fixes (`1ca8fa0`)

Last code commit on `main`: `1ca8fa0` (ahead of `origin/main` `7ade954`; nothing pushed to remote). Wave 8 integrated **Opus 8A** (`pi` `claude-code/claude-opus-5-5`, `thinking: high`) from commit `5d00cec`, focusing on fine-grained UX/UI craft across desktop (`apps/margen`) and Margen Web (`apps/margen-web`). Its temporary `t3-*` worktree was removed and pruned; only the 3 pre-existing `Margen-wt` worktrees remain.

### Integrated in Wave 8 (`1ca8fa0`)

| Area | What landed |
| --- | --- |
| Themed tooltips & keycaps (`apps/margen`, `apps/margen-web`) | Configured `cx.help_look(theme.help_look())` in both dark and light themes with `on_focus(false)` so keyboard tabbing never opens tooltips or reintroduces colored focus rings. Added localized EN/ES `.help`, `.help_keys`, `.help_above`, `.help_side`, and `.help_when_truncated` tooltips across Ribbon (with shortcut caps), sidebar/explorer/bookmarks/search, tabs & Close/New-tab buttons, Right Panel tabs, Status Bar, Sync actions, Study rating buttons (`1`–`4`, `S`, `Space`), PDF controls, and Margen Web header/bottom tabs/file tree/review actions. |
| Live Preview & Reading micro-craft (`list_marks.rs`, `editor_view.rs`, `reading.rs`) | Replaced tall checkbox bars with custom small square checkboxes in theme colors (accent-filled tick when checked, vertical clearance between adjacent task lines, hidden `- ` prefix off-caret), bullet dots for `-`/`*`/`+`, margin fold chevrons on hover without shifting heading/paragraph alignment, cohesive callout badges (`> [!note]` / `> [!warning]`), and level markers (`9.`/`10.`, dots, checkboxes) in Reading view. |
| Visual alignment fixes (`workspace.rs`, `sync/view.rs`, `graph/view.rs`) | Added hairline vertical dividers between resting tabs, widened `SYNC_LABEL_WIDTH` / `SYNC_LABEL_GAP` (`124.0` / `16.0`) so `Local changes` and `Pairing scope` cleanly clear their values, and formatted nested Graph folders with parent context (`Notes / UX`) instead of appearing indented beneath `Journal`. |
| Margen Web `desktop-study` scene & headless tests | Registered `desktop-study` (`1280×800`) preview scene and added desktop + web headless assertions covering `help_regions()`, `help_tooltip()` on pointer hover, quiet keyboard focus (`on_focus(false)`), and absence of colored focus rings (`618` desktop + `19` web tests). |

### Verification at `1ca8fa0`

- `cargo fmt --all --check`: **exit 0**.
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- Targeted suites: `core-github` (**24 unit + 35 api + 10 device + 1 transport + 7 doc** passed), `core-web` (**16 unit + 11 sync_tests** passed), `margen-web` (**19 passed**, 0 failed), and `margen` (**618 passed, 0 failed, 2 ignored**).
- `wasm32-unknown-unknown`: `check` across `core-vault`, `core-markdown`, `core-index`, `core-config`, `core-study`, `core-github`, `core-web`, and `margen-web` exited 0 (only the pre-existing `build_part` dead-code warning in `crates/core-index/src/lib.rs:74`); `clippy -p margen-web --target wasm32-unknown-unknown --no-deps -- -D warnings` exited 0 (zero warnings).
- Release bundle `./scripts/web-build.sh --out /tmp/margen-web-dist`: **exit 0** in 5 s (`app_bg.wasm`: `13,703,272` bytes raw / `4,927,345` gzip; `app.js`: `195,443` bytes raw / `27,837` gzip, `node --check` passed).
- Headless PNG audit inspected directly: desktop (`sync`, `tabs-many`, `right-panel`, `graph-local`, `kitchen-sink`, `kitchen-sink-light`, `study`, `pitches`) and web (`desktop-note`, `desktop-study`, `mobile-study-card`, `mobile-menu`).

### Still unverified

- Live desktop window interaction (real pointer hover/delays, smooth scrolling, live checkbox toggling, proportional-font alignment since 1-char-wide custom list marks assume a monospace editor font).
- Live mobile and desktop browser runtime (WebGPU / WebGL2, real tooltips & hover states, pairing fragment sync, IndexedDB persistence across reloads, subpath hosting on GitHub Pages).

## Previous checkpoint — Wave 7 Desktop & Web UX/UI overhaul (`33ac5a3`)

Last code commit on `main`: `33ac5a3` (ahead of `origin/main` `7e5ec29`; nothing pushed to remote). Wave 7 integrated **Opus 7A** desktop craft fixes (`c176026`), **Opus 7B** Margen Web redesign (`663b8a9`), and coordinator micro-polishes (`33ac5a3`). Both Wave 7 `t3-*` worktrees were removed and pruned; only the 3 pre-existing `Margen-wt` worktrees remain.

### Integrated in Wave 7

| Area | What landed |
| --- | --- |
| Zero colored focus rings (`c176026`, `663b8a9`) | Removed default colored outline rings on desktop (`main.rs` transparent focus ring + `.no_focus_ring()` / neutral `text_faint` borders) and web (`lib.rs` transparent focus ring + hover-matched keyboard focus fills) while keeping keyboard navigation and Tab order intact. |
| Desktop UX/UI polish (`c176026`) | Live Preview hides raw markdown syntax off-caret (links, wikilinks, strikethrough, inline code, `#`), shows fold chevrons only on hover or when collapsed, renders clickable task checkboxes (`toggle_task_line`), removes blockquote `>` chevron overlap, and fades pipe tables off-caret. Responsive tab widths up to 250px with hover `×`, 180px Properties keys, deduplicated Motion heading + corner theme check in Settings, fixed Mon/Wed/Fri heatmap labels and relative exam countdown in Study Hub. |
| Margen Web flagship redesign (`663b8a9`, `33ac5a3`) | Vector icon catalog (`icons.rs`), warm obsidian/paper palettes without violet/pills, compact 56px header + floating account/settings popover (`menu.rs`) for Dark/Light, EN/ES, Sync, conflicts & Sign out, native-like bottom tabs with due counts, elevated Sign-in card, full-height editor, code header bars, vector task checkboxes, interactive deck rows, exam readiness progress bars, centered card stage with visible session progress bar and semantic 2×2 FSRS dock, and fixed wikilink search snippet highlights. |

### Verification at `33ac5a3`

- `cargo fmt --all --check`: **exit 0**.
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- Targeted suites: `core-github` (**24 unit + 35 api + 10 device + 7 doc** passed), `core-web` (**16 unit + 11 sync_tests** passed), `margen-web` (**16 headless tests** passed), and `margen` (**611 passed, 0 failed, 2 ignored**).
- `wasm32-unknown-unknown`: `check` passed cleanly for `core-github --features fetch`, `core-web`, and `margen-web --lib`; `--no-deps` `clippy --target wasm32-unknown-unknown -- -D warnings` exited 0 on `margen-web --lib` (only the pre-existing `build_part` dead-code warning in `crates/core-index/src/lib.rs:74` when checking dependencies).
- Release bundle `./scripts/web-build.sh --out /tmp/margen-web-dist`: **exit 0** in 4 s (`app_bg.wasm`: `13,695,342` bytes raw / `4,923,361` gzip; `app.js`: `195,443` bytes raw / `27,839` gzip, `node --check` passed; all 5 `snippets/` directories, `Inter-*.ttf`, `.nojekyll`, and `index.html` present).
- Visual PNG audit inspected across desktop (`pitches`, `kitchen-sink-light`, `search`, `study-planner`, `study`, `settings-appearance`, `settings-appearance-light`, `right-panel`, `sync-pair`) and web (`signin`, `signin-es`, `mobile-files`, `mobile-note`, `mobile-note-light`, `mobile-edit`, `mobile-search`, `mobile-study`, `mobile-study-card`, `mobile-study-light`, `mobile-menu`, `desktop-note`).

### Still unverified

- Live desktop window interaction (hover chevrons, task checkbox clicks, smooth scrolling clearance behind the status bar, table editing transitions).
- Live phone and desktop browsers (WebGPU / WebGL2 fallback, safe-area insets, touch keyboards, IndexedDB across reloads, subpath deploy on GitHub Pages, E2E GitHub private repo sync).

## Previous checkpoint — Phase 3 Margen Web & pairing (`e5e1ef2`)

Last code commit on `main`: `e5e1ef2` (ahead of `origin/main` `7e5ec29`; nothing pushed to remote). Wave 5 (`9301f5e` scaffold, `26503fb` DeepSeek 5A pairing/QR/FetchHttp, `3d68cc1` DeepSeek 5B `core-web`, `51ca677` DeepSeek 5C `scripts/web-build.sh` & `.github/workflows/pages.yml`, `672220d` `sync-pair` preview scenes) and Wave 6 (`e5e1ef2` GPT-6.2 Sol `apps/margen-web`) are integrated into `main`, followed by CI wasm checks and documentation updates. All temporary Wave 5 & Wave 6 `t3-*` worktrees were removed and pruned; only the 3 pre-existing `Margen-wt` worktrees remain.

### Integrated in Phase 3

| Area | What landed |
| --- | --- |
| Pairing & Fetch transport (`26503fb`, `672220d`) | `core-github` `PairingPayload` (`#token=&repo=&branch=` fragment builder/parser with redacted `Debug` and HTTPS/loopback URL checks), `QrMatrix` (`qrcodegen` ECC Medium), `FetchHttp` (`web_sys::fetch` on `wasm32`), and `apps/margen` desktop **Pair a browser** modal (`sync:pair-browser`, strictly gated on `PairingScopeReport::SafeSingleRepo`) plus `sync-pair` / `sync-pair-light` snapshots. |
| Browser engine `crates/core-web` (`3d68cc1`) | Rune-free engine with `wasm32` `js_sys::Date` wall-clock adapter, `CacheBackend` trait (`MemoryCache` + `IndexedDbCache` for `margen-web-v1` with atomic `clear_all`), `read_and_clear_location_fragment`, `WebVaultStore` (offline warm start, ETag `304`, truncated tree walks, `merge3` + lossless `merge_jsonl`, conflict copies, guarded `NotFastForward` retries, `sign_out` full wipe), and FSRS `study` queue/overview helpers. |
| Margen Web app `apps/margen-web` (`e5e1ef2`) | Mobile-first responsive Rune shell (`< 720px` bottom navigation vs. wide sidebar, safe-area padding, EN/ES + Dark/Light, pill-free typography), boot fragment consumption via `history.replaceState`, PAT sign-in, vault tree, Markdown reader with syntax highlight, Unicode math, wikilinks & backlinks, Markdown source edit + offline save, search, FSRS review card stage with touch rating buttons, conflict copy resolution, and cache-wiping sign-out. |
| Web build & Pages CI (`51ca677`) | `scripts/web-build.sh` (reading pinned `wasm-bindgen 0.2.130` from `Cargo.lock`, preserving `snippets/`, copying full Inter fonts, generating `.nojekyll` and zero-CDN subpath-safe `index.html` with EN/ES fallback) and `.github/workflows/pages.yml`. |

### Verification at `e5e1ef2`

- `cargo fmt --all --check`: **exit 0**.
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- Targeted workspace crates after integration: `core-github` (**24 unit + 35 api + 10 device + 7 doc** passed), `core-web` (**16 unit + 11 sync_tests** passed), `margen-web` (**8 headless tests** passed), and `margen` (**609 passed, 0 failed, 2 ignored**). Note: the 4 pre-existing fixture-count tests in `core-index`/`core-study`/`core-vault` from commit `e6a490b` were not rerun as part of the targeted post-integration command above.
- `wasm32-unknown-unknown`: `check` passed cleanly across all `crates/core-*` (only the pre-existing `build_part` dead-code warning at `crates/core-index/src/lib.rs:74`), `core-github --features fetch`, and `margen-web --lib`; `--no-deps` `clippy --target wasm32-unknown-unknown -- -D warnings` exited 0 for `core-github --features fetch`, `core-web`, and `margen-web --lib`.
- End-to-end release bundle `./scripts/web-build.sh --out /tmp/margen-web-dist` (`wasm-bindgen 0.2.130`): **exit 0** in 95 s (`app_bg.wasm`: `13,553,032` bytes raw / `4,880,915` gzip; `app.js`: `195,443` bytes raw / `27,839` gzip, `node --check` passed; `snippets/`, `Inter-*.ttf`, `.nojekyll`, and `index.html` verified).
- Headless PNG snapshots visually inspected: `margen` (`sync-pair`, `sync-pair-light`) and `margen-web-preview` (`signin`, `mobile-files`, `mobile-note-light`, `mobile-edit`, `mobile-search`, `mobile-study`, `mobile-study-card`, `mobile-study-light`, `desktop-note`).

### Still unverified

- Real browser runtime testing on phone and desktop (Chrome/Safari/Firefox WebGPU, WebGL2 fallback, IndexedDB persistence across reloads, touch keyboards, safe-area insets).
- End-to-end QR pairing + review sync between desktop and Margen Web against a real private GitHub repository (`#token=...` immediate removal and sign-out access revocation).
- Live GitHub Pages deployment via `.github/workflows/pages.yml` and subpath hosting under `/<repo>/`.

## Previous shutdown checkpoint (`4dd0759`, historical)

Last code commit on `main`: `4dd0759` (ahead of `origin/main` `e6a490b`; nothing pushed to remote). Wave 3 core/plumbing (`ed3aeb2`, `0ae7e42`, `fd8fd5d`) + Step 3 seams/scene wiring (`cdc5cdd`) + Wave 4 UI/UX (`800bfa2`, `4720c75`, `4dd0759`) were integrated into `main`. All Wave 1–4 `t3-*` worktrees (29 total) plus 11 clean `Margen-wt/*` worktrees were removed and pruned (`708G` free); 3 pre-existing dirty `Margen-wt` worktrees were preserved. Note: user commit `e6a490b` on `origin/main` tracked 3 generated notes (`2026-12-02.md`, `Untitled.md`, `Untitled 1.md`) and `.trash/` inside `fixtures/sample-vault/`, causing the 32-note fixture contract tests in `core-index`, `core-study`, and `core-vault` to fail on `main` even with `git ls-files` isolation.

### Integrated since `f328d30`

| Area | What landed |
| --- | --- |
| Markdown highlight, math & mention linker (`ed3aeb2`, `800bfa2`) | `core-markdown` `highlight_code` (`TokenKind`, `CodeToken`) and `format_math` (Unicode LaTeX subset); `core-workspace` `link_mention_in_source` & `Workspace::link_unlinked_mention`; Reading view and Live Preview syntax highlighting + math formatting, `Mode::Source` toggle in view header & More menu, and 1-click inline `Link` / `Enlazar` action in Backlinks unlinked mentions. |
| Vault switcher & footer (`cdc5cdd`, `800bfa2`) | Recent vaults list (`MAX_RECENT_VAULTS`, persisted in `device.toml`), folder path validation, dirty-buffer protection, active footer `vault-switcher` control (`.shrink()` safe), and pill-free modal (`vault-switcher:modal`). |
| Sync scheduling, PAT auth & conflict UI (`0ae7e42`, `800bfa2`) | 30s auto-push debounce (`AUTO_PUSH_DEBOUNCE_SECS`), 60s focused ETag polling (`REMOTE_POLL_INTERVAL_SECS`) with retry backoff, PAT sign-in (`submit_github_pat`), guarded `.trash/` conflict resolution (`ConflictChoice`), quiet status bar indicator (`status-sync`), `Automatic sync` toggle, and inline conflict diff view. |
| Motion, hotkey presets, graph filters & study calendar (`fd8fd5d`, `4720c75`, `4dd0759`) | `core-config` `MotionPreference` (`Full`/`Reduced`/`Off`, wired to `motion::root_with`/`popover_with`) and `HotkeyPreset` (`Obsidian`/`VsCode`), indexed in Settings search (`EN`/`ES`); `graph` local/global scope, depth, folder/tag filters and `Color by folder` with narrow split-pane responsive guard (`< 480px`); `core-review` `build_exam_calendar`/`shift_month` and Study Hub month calendar view + card math formatting (`study/rich.rs`). |

### Verification at `4dd0759`

- `cargo fmt --all --check`: **exit 0** (zero diffs).
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- `MARGEN_JOBS=3 margen-cargo test -p margen`: **602 passed, 0 failed, 2 ignored**.
- `MARGEN_JOBS=3 margen-cargo test --workspace --no-fail-fast`: **1,721 passed, 4 failed, 10 ignored** across 71 suites (`MARGEN_JOBS=3`, exit `101`). The 4 failures are exclusively `core-index/tests/sample_vault.rs` (`quick_switch_without_a_query_lists_titles_alphabetically`, `indexes_every_note_in_the_vault`), `core-study/tests/sample_vault.rs` (`the_sample_vault_has_no_cards`), and `core-vault/tests/fixture_tree.rs` (`sample_vault_top_level_matches_the_reference_tree`) asserting the 32-note tree while `e6a490b` tracks 35 notes in `fixtures/sample-vault/`.
- `MARGEN_JOBS=3 margen-cargo check -p core-vault -p core-markdown -p core-index -p core-config -p core-editor -p core-workspace -p core-github -p core-sync -p core-study -p core-review --target wasm32-unknown-unknown`: **exit 0** (only the pre-existing `build_part` dead-code warning at `crates/core-index/src/lib.rs:74`).
- `MARGEN_JOBS=3 margen-cargo build -p margen`: **exit 0**.
- Integrated dark & light PNG snapshots visually inspected: `right-panel`, `study-calendar`, `study-calendar-light`, `vault-switcher`, `sync-conflict`, `graph-local`, `graph-local-light`, `source-mode`, `kitchen-sink-light`, `settings-hotkeys`, `settings-appearance-light`.

### Still unverified

- Live native desktop window interaction (GPU surface, OS event loop, native file/clipboard dialogs).
- End-to-end GitHub sync against a real private repository (PAT sign-in, 30s auto-push, 60s ETag poll, conflict resolution).
- Phase 3 Margen Web browser runtime build, web storage, and GitHub Pages deploy workflow.
- Remaining P2 backlog (`core-study` image occlusion, inline PDF viewer enhancements / annotations, live-editor drag-and-drop image paste).

## Previous checkpoint (`8a4bc75`, historical)

Last code commit on `main`: `8a4bc75` (ahead of `origin/main` `2fd2fde`; nothing pushed to remote). Waves 6 (Study, Workspace, Shell features) and 7 (dual Opus 5.5 UX/UI overhaul + ribbon active states) were rebased, verified, visually inspected via dark/light headless snapshots, and fast-forward merged into `main`. Note: `fixtures/sample-vault/` holds local user edits (`settings.toml` and `.trash/`) left intentionally untouched; test harnesses isolate from both.

### Integrated since `2fd2fde`

| Area | What landed |
| --- | --- |
| Study Mode depth & inspector (`b868fdb`, `eaf6c14`) | `core-review` `Scheduler::preview_intervals`; FSRS interval previews on rating buttons (`1d`, `3d`, `2w`), card kind & maturity metadata, skip/defer (`s`) without touching `reviews.jsonl`, auto-discovered decks in Study Hub, append-only exam editing, clickable weak-topic review/open actions, Summary & Empty Study Hub links, and a 5th `Flashcards` inspector tab in the right sidebar (`study:flashcards-panel`). |
| Workspace UI & Explorer (`121c0ef`) | `core-vault` `SortOrder` (`NameAsc`/`NameDesc`/`ModifiedDesc`/`ModifiedAsc`) + `VaultTree::resort`; wired explorer sort cycling, collapse/expand all, real vault footer name, persistent `Bookmarks` sidebar tab + context menu pinning, `Insert template` modal (`templates:insert`), and `Restore from trash` browser (`trash:open`). |
| Shell controls, Zen & Help (`9fa8e96`, `f53cf45`, `7a93ac2`) | Wired all ribbon slots (new note, search, daily note, graph, study, sync, command palette, Zen mode) with active left-edge accent indicators; enabled empty-tab quick actions; added clickable note flashcards badge in the view header; expanded pane More menu; made status-bar backlinks interactive; added transient `ZenState` (`app:toggle-zen-mode`) and EN/ES shortcuts & flashcard syntax reference modal (`app:help`, sidebar Help button). |
| Fixture isolation (`57f6d70`) | Isolated `core-index`, `core-study`, `core-markdown`, `rightpanel` and `apps/margen/src/fixture.rs` from hidden vault dirs (`.trash/`, `.app/local/`, `.app/cache/`) and local `settings.toml` overrides. |
| App-wide UX/UI overhaul (`e0444ff`) | Unified `Theme` UI typography scaling across all 22 shell/editor/modal modules, shared `Theme::keycap` + `widgets::{icon_toggle, segment_track, segment_tab, count_pill}`, segmented sidebar tabs, active tab top accent & unsaved dot, editorial empty tab, icon/keycap menus, Reading view code-block headers/callouts/tables/Properties dividers, Find bar count pill, and unified dialog headers. |
| Study Studio UX/UI overhaul (`4881a35`, `8a4bc75`) | Two-column responsive Study Hub (decks, subject filter, exams with coverage bar, KPI tiles, 12-week heatmap, 30-day forecast with exam markers, retention table, weak topics), typography-first hierarchy with pill clutter and verbose copy removed, distraction-free card stage, and polished Markdown/cloze/code/math card rendering. |

### Verification at `8a4bc75`

- `cargo fmt --all --check`: **exit 0** (zero diffs).
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- `MARGEN_JOBS=3 margen-cargo test --workspace`: **1,665 passed, 0 failed, 10 ignored** across 71 test/doc suites (includes `570 passed, 0 failed, 2 ignored` in `margen`).
- `MARGEN_JOBS=3 margen-cargo check -p core-config -p core-editor -p core-github -p core-index -p core-markdown -p core-review -p core-study -p core-sync -p core-vault -p core-workspace --target wasm32-unknown-unknown`: **exit 0** (only the pre-existing `build_part` dead-code warning at `crates/core-index/src/lib.rs:74` on wasm32).
- `MARGEN_JOBS=3 margen-cargo build -p margen`: **exit 0**.
- Headless PNG snapshots inspected in dark and light modes (`study-planner`, `study-question`, `study`, `pitches`, `split`, `right-panel`, `palette-switcher`, `kitchen-sink`).

### Still unverified

- Live native desktop window interaction (GPU surface, OS event loop, native file/clipboard dialogs).
- End-to-end GitHub sync against a real private repository.
- Browser runtime testing and full Margen Web wasm app build.

## Previous checkpoint (`03d7bec`, historical)

Last code commit on `main`: `03d7bec` (ahead of `origin/main` `0baf7a9`; nothing pushed to remote). All Waves 4 and 5 feature branches were rebased, verified, and fast-forward merged into `main`. No subagents or Cargo jobs are running. Note: `fixtures/sample-vault/.app/settings.toml` holds an uncommitted local user edit (`JetBrainsMono Nerd Font`, size `14.0`) left intentionally untouched.

### Integrated since `0baf7a9`

| Area | What landed |
| --- | --- |
| Study Quad (`054b217`) | Rich Markdown/code/image/LaTeX/cloze flashcards, complete EN/ES localization, configurable `[study]` settings + `Page::Study`, and theme-agnostic UI test updates. |
| Typography, buttons & fonts (`cff3be7`, `b3421f6`, `03d7bec`) | Unified font stack (`theme.rs`) with bundled Inter + `rune::text::installed_families()` + `NF`/`NFM`/`NFP` Nerd Font alias resolution (`JetBrainsMono NF`), 4-tier button contrast system (`widgets.rs`), global `Pointer` cursors, and isolated font-picker settings test. |
| Settings redesign (`31a463c`) | Complete Settings modal overhaul (`design-taste-frontend`): open hairline sections without nested cards, global EN/ES search (`settings/search.rs`), unified font picker + editorial specimen, 300x320 Studio mini-workspace preview, and click-to-record Hotkeys. |
| Study analytics & priority (`4db20f9`, `4887f4f`, `bf73792`) | `core-review` and Study UI support for 12-week activity heatmap, subject retention table, 30-day workload forecast stacked bar chart (day-0 overdue), and `priority_notes` in Exam Planner/queue. |
| Sync & GitHub (`ac7b4af`, `34353d1`, `137e2a4`) | `core-github` path history/blob fetch/branch creation/pairing scope check; `core-sync` lossless `.app/study/*.jsonl` reconciliation, `.app/cache/` pruning, and Myers diff; wired in `apps/margen/src/sync` (`GitHub: Open note history`, colored diffs, `replace_if` restore). |
| Editor & Workspace (`056e434`, `2ce87bc`, `fbeeddc`) | `core-editor` folding ranges/state + UI pill chevrons, dimmed collapsed bodies, auto-unfold on jumps/edits, 4 palette commands EN/ES; `core-workspace` `.app/bookmarks.toml` + rename retargeting, template rendering, and trash listing/restore. |
| Graph drag (`7003980`) | Pointer node click-and-drag with live `Followers` spring physics (no snap-back), 4 pt click slop, camera pan, and `Pointer`/`Grab`/`Grabbing` cursors. |
| Native Mermaid diagrams (`9b00c22`) | Pure-Rust GPU-rendered Mermaid diagrams in Reading View (`flowchart`/`graph`, `sequenceDiagram`, `stateDiagram`, `classDiagram`, `pie`) with `Diagram`/`Source` toggle and error fallback (`apps/margen/src/mermaid`). |
| Native PDF viewer & embeds (`351320f`) | In-app PDF viewer tabs and inline `![[file.pdf]]` preview embeds with background `pdfinfo`/`pdftoppm` worker, bounded LRU cache, zoom/page toolbar, keyboard navigation, and vault symlink confinement (`apps/margen/src/pdf.rs`). |

### Verification at `03d7bec`

- `MARGEN_JOBS=3 margen-cargo test --workspace`: **1,623 passed, 0 failed, 10 ignored** across 71 test/doc suites (0 failures; includes `531 passed, 0 failed, 2 ignored` in `margen`).
- `MARGEN_JOBS=3 margen-cargo clippy --workspace --all-targets -- -D warnings`: **exit 0** (zero warnings).
- `MARGEN_JOBS=3 margen-cargo check -p core-config -p core-editor -p core-github -p core-index -p core-markdown -p core-review -p core-study -p core-sync -p core-vault -p core-workspace --target wasm32-unknown-unknown`: **exit 0** (only the pre-existing `build_part` dead-code warning at `crates/core-index/src/lib.rs:74` on wasm32).

### Still unverified

- Live native desktop window interaction (GPU surface, OS event loop, native file/clipboard dialogs).
- End-to-end GitHub sync against a real private repository.
- Browser runtime testing and full Margen Web wasm app build.

`../Margen-wt/search_fix` had no uncommitted changes after its interrupted follow-up. Resume it from current `main`.

### Verification and build workflow

The study lane reported 323 app tests passing and 2 ignored before final integration, plus a successful all-target landing check. The full workspace suite, workspace clippy, and all core wasm checks were not rerun together at this checkpoint. Headless tests do not verify native window behavior.

Sol measured a warm incremental app test build at about one second and confirmed that the toolchain already uses LLD. The long waits came in part from hardlinked Cargo locks shared across worktrees, not the size of the test crate. The local `margen-cargo` wrapper no longer seeds targets with hardlinks and defaults to three Cargo commands with two jobs each. New worktrees pay a cold build. See [Development](../README.md#development) for the fast loop. The queue was not rebenchmarked after that change.

## Status at stop (2026-11-30, second stop; historical)

`main` is at `8bd144a`. `cargo build --workspace` passes, `cargo test --workspace`
gives 1027 passed and 0 failed, and `cargo clippy --workspace --all-targets -- -D
warnings` is clean. Worktrees were removed; the unmerged work lives in the local
branches below.

### What works now

`cargo run -p margen` opens a vault that can be written to:
- Live preview editing with autosave, undo, Markdown commands, and save-conflict
  handling that keeps the buffer and the external bytes.
- Tabs, split panes, per-tab history, resizable-by-command panels, tab menu.
- Reading view with properties, wikilinks (resolved, unresolved, hover preview),
  images, PDF and audio cards, transclusions.
- Editable frontmatter properties.
- Quick switcher (Ctrl+O), command palette (Ctrl+P), sidebar search, settings,
  status bar with backlinks and Obsidian-matching character counts.
- Study session overlay with FSRS ratings.
- GitHub sync panel with device flow, manual sync and conflict copies.
- English and Spanish UI.
- Instant content swaps, index built on several threads (370 ms for 10k notes).

### Priority for the next session

1. Study data safety: the study lane has four unfixed defects that can lose a
   review or fight the editor (see below). Fix before anyone relies on study mode.
2. Land `feat/notes_ops` (3 commits, green on its old base): create, rename,
   delete, daily note and the watcher. It is the last big missing feature.
3. Land `feat/resize` (2 commits), `feat/rightpanel` (8), `feat/graph_view` (2).
   All three need a rebase onto the current `main`.
4. `vault_recovery`: nothing was implemented. A crash between displacing a note
   and publishing its replacement can make the note vanish until the trash is
   restored by hand.
5. Editor deferred-action targeting (see below), then the remaining polish list.

### Unmerged branches

| Branch | State | What it needs |
| --- | --- | --- |
| `feat/notes_ops` (3 commits, `7044b01`) | Green on `207a0ee`: build, 84 tests, clippy, wasm. Not landed. | Rebase onto current `main`; conflicts in `main.rs` (8 hunks), `commands.rs`, `sidebar.rs`, `tests.rs`. Reconcile its `Tab.loaded_source` with the editor's dirty tracking. |
| `feat/rightpanel` (8 commits, `bf9a3ec`) | Unknown after the last rebase. | Conflicts in `main.rs`, `theme.rs`. "Unlinked mentions" is inert; cache key is index revision plus path. |
| `feat/resize` (2 commits, `ec9bc3d`) | Mid-rebase when the run stopped; resolutions saved in `/tmp/resize-checkpoint` (outside the repo, may be gone). | `main.rs`, `sidebar.rs`, `tests.rs`. Right-panel divider not wired. |
| `feat/graph_view` (2 commits, `17eda40`) | Untouched, based on `5b6fa2d`. | `theme.rs`: add `graph_node`/`graph_edge` to `Theme::from_config` and replace free `theme::ui(..)`. No group or folder filters; `Mod+G` not dispatched from the palette. |
| `feat/vault_recovery` | Empty, nothing implemented. | Startup recovery of held trash buckets, report what was restored. |

### Known defects on `main`

Study (`apps/margen/src/study/`):
- `store.rs`: `append_review` is read-modify-write with an unconditional
  `write_atomic`, so two writers can drop a rating. Use `Storage::replace_if`
  with a re-read and merge.
- `mod.rs`: a rating advances the session before the worker persists it, and quit
  only flushes editors, so rating then quitting loses the review.
- Starting a session writes `^c-` ids into notes behind the editor's back: an
  open dirty tab gets a conflict, and its edits can be dropped. The sidecar plan
  is `.app/study/cards.tsv` keyed by note path plus a card-text hash.
- After a refresh the next card is rateable before its data is confirmed.

Editor (`apps/margen/src/main.rs`, `editor_view.rs`):
- `main.rs:506-513`: a deferred close or navigation can apply to the wrong tab.
  Close B in [A, B, C], close A while B saves, and C is closed instead.
- `editor_view.rs:491-498,558-586`: a worker that never replies stalls deferred
  actions; the 2 s quit deadline does not cancel it.
- `editor_view.rs:626-632`: with a read-only note directory the write fails before
  conflict detection and quit drops the draft.
- `local.rs:222-253`: replacing a note with a byte-identical file defeats the
  content comparison for an in-flight draft.
- Index upsert and reparse after a save still run on the UI thread.
- A CRLF frontmatter block with no final newline gets a bare LF after the fence.

Embeds: a swap between the open-time check and the open itself is still possible
(`Tx::open_path` takes a path); the reviewed window was narrowed, not closed.

Search: the jump-to-line destination lives in `State::pending_line` rather than on
the tab. Matches inside long quotes scroll to the quote.

Sync: real GitHub sync was never exercised, only a scripted transport. Branch
creation is not wired; `.app/cache/` base blobs are never pruned.

Notes: the app still has no create, rename, delete or daily-note UI on `main`
(that is `feat/notes_ops`). Index rebuild after a mutation is unmeasured.

Cross-cutting: nothing has been run in a native window or a browser, only
headless; no release-build profiling; CI has never run on GitHub.

### Process notes

- One entry point, `margen-cargo`, wraps cargo in a global `flock`, a hard
  timeout, and a target directory per worktree. A shared target directory mixes
  artifacts between branches: it produced false failures and false greens, and
  cost one debugging round.
- Headless runs must use a copy of the fixture vault. The editor writes, and one
  run toggled a checkbox in `fixtures/sample-vault`.
- Never run `cargo fmt --all` inside a lane; it rewrites files other lanes own.
- The deepseek provider allows about three concurrent agents per model;
  `claude-code/claude-sonnet-5-5` (high) carried the rest.
- Agents merge too eagerly when a shell chain does not stop on a failed test. Two
  landings arrived red; one of those merged before its build was green.

## Parallel workflow

Each implementer works in its own git worktree and branch so agents never share an index or working tree.

1. Create: `git -C /home/nacho/Documents/Margen worktree add /home/nacho/Documents/Margen-wt/<name> -b feat/<name> main`. Work only inside that directory. It has its own `target/`.
2. Commit atomically on `feat/<name>` using the format below. Do not edit `docs/progress.md` (orchestrator only).
3. Report to the orchestrator. A `openai/gpt-6.2-sol` reviewer reviews the branch (`git log main..feat/<name>`).
4. Land only after the orchestrator says LAND: `git rebase main` inside the worktree (resolve conflicts, keep both sides' intent), rerun the checks, then `git -C /home/nacho/Documents/Margen merge --ff-only feat/<name>`. If main moved, rebase again. Never force-push, never reset main.

## Plan

Status: `[ ]` pending, `[~]` in progress, `[x]` done and reviewed.

### Foundation
- [x] F1. Cargo workspace, pinned Rune rev, toolchain, `apps/margen` window, headless `--snap` works
- [x] F2. Synthetic sample vault in `fixtures/sample-vault` mirroring the reference tree

### Core (Rune-free, builds for wasm32)
- [x] C1. `core-vault`: `Storage` trait, `LocalFs`, atomic save, vault tree listing
- [x] C2. `core-markdown`: parse CommonMark/GFM, frontmatter, wikilinks, tags, callouts, headings
- [x] C3. `core-index`: backlinks, tags, fuzzy file search, full-text search
- [x] C4. `core-config`: TOML settings and theme tokens with Obsidian-dark defaults

### UI shell (visual parity with the reference)
- [x] U1. Theme tokens and typography matching Obsidian dark
- [x] U2. Layout: ribbon, left sidebar, workspace, status bar, window title bar
- [x] U3. File explorer: tree, folder toggles, active file highlight, toolbar icons, vault footer
- [x] U4. Tabs and view header: tab strip, breadcrumb, back/forward, reading-mode toggle
- [x] U5. Reading view: headings, paragraphs, lists, quotes, inline code, tables, links
- [x] U6. Editor: Markdown source editing with live preview styling and autosave
- [~] U7. Properties: read-only in the reading view, editing in progress
- [ ] U8. Status bar: backlinks, properties, words, characters

### Navigation and productivity
- [x] N1. Quick switcher (Ctrl+O) and command palette (Ctrl+P)
- [x] N2. Split panes and navigation history
- [~] N3. Wikilink navigation (reading view done, autocomplete pending)
- [~] N4. Backlinks, tags, and search side panels (unmerged branches)
- [ ] N5. Daily notes
- [ ] N6. File watcher reflects external edits

### Core, wave 2 (parallel worktrees)
- [x] E1. `core-editor`: rope buffer, selections, undo grouping, Markdown commands, live-preview conceal ranges, find/replace
- [x] K1. `core-workspace`: load, external changes, rename with link rewrite, daily notes, templates, watcher
- [x] S1. `core-sync`: sync state, change classification, three-way merge, conflict copies, plan
- [x] S2. `core-github`: Git Data API client, ETag polling, device flow
- [x] T1. `core-study`: flashcard extraction and stable block ids
- [x] T2. FSRS scheduling, review log merge, daily queue, exam planner
- [x] X1. CI workflow and synthetic vault generator

### Later
- [ ] W1. wasm build of the app

## Log

<!-- newest first -->

- Stopped for the night. Landed: settings (`23c0529`), tabs fixes (`5b6fa2d`), core-workspace (`d4708c7`), core-editor (`10d019e`), dev profile (`cba6d5b`), palette (`628ffba`). See Status at stop for the unmerged branches.

- K1 `core-workspace` approved after 6 rounds; landing.
- N1 palette approved; landing.
- Provider rate limit (429) is again stopping several deepseek lanes (resize, motion, settings, search, tabs fixes). Retrying them one at a time.
- User reported that no panel can be resized. Started `feat/resize`: draggable splitters for the sidebar and split panes (right panel when it lands), keyboard resize, per-device persistence.
- User reported slow, ugly animations. Started `feat/motion`: optimize dependencies in dev builds (Rune at opt-level 0 is the likely cause) and a snappy motion policy (instant content swaps, short hover fades).
- Started U6 editor UI on `feat/editor_ui`, branched from `feat/editor_core`.
- Reprioritized after user feedback: the app was still read-only, and most merged work was core crates not wired to the UI. New order: (1) U6 editable live preview with autosave, highest priority; (2) land palette and search; (3) minimal sync UI and study session UI. Review policy from now on: only data loss, crashes, wrong links, or broken core flows block a merge. Other findings go to follow-up tasks.
- S1 landed on main (`be06290`): `core-sync` pure engine (state, classification, three-way merge, conflict copies, guarded plans, Git-compatible `.syncignore`).
- N4b search view implemented on `feat/searchpanel`. Review: changes requested (UTF-8 clipping panic, stale-query Enter, match case in core-index, reveal deepest match, rebase onto split panes). Fix in progress.
- K1 round 3: `replace_if` still had a race window. Decision: displace-then-verify through the trash, so external bytes are never deleted. Also fixed Unicode key reuse from core-index and retry revalidation.
- S1 approved after 5 rounds; landing.
- Decision: the app keeps the index as `Arc<Index>` with a revision counter. Later mutations build a new revision off the UI thread and swap it in.
- U4+N2 on main (`a3cb3ba`, `d24645a`, `e492f41`): tabs, per-tab history, split panes, `--scene split` reproducing the reference layout. Review: changes requested (history on failed loads, split focus, tab overflow, scroll restore, keybinding dispatch). Fix in progress.
- N4 right panel implemented on `feat/rightpanel` (backlinks, outgoing, tags, outline, real backlink count); review in progress.
- Started settings modal (`feat/settings_ui`) and graph view (`feat/graph_view`).
- T1 landed on main (`d544445`..`b1a40f8`): `core-study` flashcard extraction, upstream-compatible `#flashcards` gate, stable ids, after 5 review rounds.
- N1 palette implemented on `feat/palette`; review in progress.
- T2 landed on main (`eeebb38`..`c965185`): `core-review` with FSRS-5 (matches py-fsrs 5.1.3), lossless review log, queue, exam planner.
- T1 round 2: blockers left (id placement vs code spans, setext headings, id ownership, YAML tags).
- UI fan-out: U4+N2 (tabs, history, split, `--scene split` for the reference layout) on main via u1_shell; N1 palette, N4 right panel (backlinks/outgoing/tags/outline), N4b search view on separate branches.
- S2 landed on main (`c6c4d64`..`d2ca22c`): `core-github`.
- T2 round 2: 2 blockers left (raw payload dedup, timestamp invariant).
- X1 landed on main (`e7ac5b8`): CI workflow, `tools/gen-vault` (10k notes, 50.7 MB, 0 unresolved links).
- S2 approved (`core-github`), landing.
- K1 `feat/workspace_ops` implemented. Review: changes requested (rename overwrote external edits, non-exclusive creates, partial failure, link retargeting, YAML escaping, watcher gaps). Fix in progress; adds `Storage::create_new` to core-vault.
- U3+U5 fix round landed (`c1ac34b`..`9e3218d`); 3 small issues remain (missing heading scroll, relative Markdown links, list property links).
- C2 frontmatter rework done: approved after `9990e2e`, `8e9115a`, `d683a55`, `98bd23e`, `70c1648` (event-based YAML, exact spans, alias and byte budgets).
- Wave 2 implemented on branches; reviews requested changes on all of them (normal for a first pass):
  - S1 `feat/sync_engine`: case aliases, device-local state, ignore re-includes, stale-plan preconditions, binary merge.
  - S2 `feat/sync_github`: branch URL encoding, empty repo flow, secret redaction, ETag reuse, shallow tree.
  - T1 `feat/study_cards`: `#flashcards` opt-in like upstream, id placement, id allocation, source-span masking, cloze keys.
  - T2 `feat/study_fsrs` (`core-review`): lossless log writeback, timestamp panic, event ids, local-day cutoff, stability clamp, past exams.
  - X1 `feat/ci_tools`: stale lockfile, drop `--force`, CI concurrency and cache keys.
  - E1 `feat/editor_core`: implemented (88 tests, 10k-line decoration 2-3 ms release); review in progress.
- U3+U5 implemented (`99a21e1`, `1d88ef4`, `00e16fd`): real vault in explorer and reading view, properties block, wikilink navigation. Review: changes requested (scroll reset, source-aware links via core-index, scene loading, key namespacing, error notices, link activation) plus properties visual polish. Fix in progress.
- Provider rate limit (429) killed most of wave 2 on launch. Relaunching agents in staggered batches.
- C2 frontmatter rework landed (`9990e2e`, `8e9115a`). Two issues left (alias expansion bound, quoted link decoding). Fix in progress.
- Switched to git worktrees per agent. Launched wave 2 in parallel: E1, K1, S1, S2, T1, T2, X1. UI fan-out follows once U3+U5 lands.
- C3 done: approved after fixes `dca6f36`, `ff64752`.
- C4 done: approved after fixes `289a1c6`, `c08592e`.
- C2 increment `3132a50` (link occurrence spans): review requested a YAML-event-based frontmatter link scan. Fix in progress.
- C3 round 2 (`dca6f36`): 3 issues left (reverse index for `.md`-suffixed targets, sigma folding, literal fuzzy pattern). Fix in progress. Benchmark: 49 MB / 10k notes, quick switch p95 4.7 ms, search p95 16.6 ms.
- C4 implemented (`8cf3ac5`, `7d5315f`). Review: changes requested (section deletion on remove, `Mod` persisted as physical key, prefix conflicts, theme fallback, `code_bg`, Obsidian hotkey defaults). Fix in progress.
- C3 implemented (`f6ca3b8`, `636d276`). Review: changes requested (nested link spans, slash-qualified and source-aware resolution, rename title, query normalization, benchmark validity). Fix in progress; C2 is adding `link_occurrences` with source spans for it.
- Started U3+U5: explorer and reading view driven by the real vault.
- U1+U2 done: approved after fixes `bd9a320`, `2181b93`, `d3adfb6`.
- Started C3 (index) and C4 (config).
- C2 done: approved after fixes `5878031`, `107601e`.
- U1+U2 review: changes requested (keyboard focus, note scroller focus, inert Tab stops, tab semantics, table rules) plus visual critique (inline code color, tree contrast, status bar box, tab shape). Fix in progress.
- U1+U2 implemented (`ad462a5`, `a513068`, `cc04b91`): static Obsidian-style shell. Code review and visual critique in progress.
- C1 done: approved after fixes `d4bcdc9`, `0a774a4`, `2b8468c`, `e45f7e3`. Accepted MVP limitation: handle-relative traversal (documented TOCTOU race).
- C2 implemented (`0d66f29`..`5a23ff0`). Review: changes requested (tight-list inline loss, tag false positives, math, BOM, callout hard break, code trailing lines). Fix in progress.
- C1 implemented (`de45ef4`). Review: changes requested (symlink escape, non-exclusive temp, check-then-rename races, permissions/fsync, non-transitive sort, trash parent collision). Fix in progress.
- F2 done: review fixes in `a4d89e0`, `f5b5abb`, `250acdb`, `662f55e` (PDFs, category note, kitchen sink note, binary attributes).
- F1 done: review fixes in `d27c720`, `63c6981`.
- F2 review: changes requested (attachment PDFs, unresolved `[[Pitches]]`, missing syntax coverage). Fix in progress.
- F1 review: changes requested (stale docs, placeholder tests). Fix in progress. `docs:` commit `c07f56a` lacks a scope; scope is required from now on.
- F1 implemented: workspace, Rune pinned at `3592b1e3`, window renders headlessly (`6f437c3`..`c07f56a`).
- F2 implemented: `fixtures/sample-vault`. Its files landed in `744f60f` due to a shared-index collision; agents now commit with explicit pathspecs.
- Started C1 (vault), C2 (markdown), U1+U2 (static shell).
