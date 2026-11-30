# Progress

Orchestrated build log. Visual reference: [Obsidian dark](reference/obsidian-dark.png).

Roles: implementers are `opencode-go/deepseek-v4.1-flash` (max thinking). Each feature gets a reviewer on `openai/gpt-6.2-sol` (medium). The orchestrator plans, critiques UI/UX from headless snapshots, and tracks progress here.

## Commit format

Conventional Commits, one logical change per commit:

```
<type>(<scope>): <imperative summary, lowercase, no period>   # scope is required

<optional body: what and why>
```

- Types: `feat`, `fix`, `refactor`, `test`, `docs`, `build`, `chore`, `style`, `perf`.
- Scopes: `workspace`, `vault`, `markdown`, `index`, `config`, `sync`, `ui`, `editor`, `explorer`, `tabs`, `theme`, `palette`, `search`, `fixtures`, `docs`.
- Example: `feat(explorer): collapse and expand folders with arrow keys`.

## Status at stop (2026-11-30)

`main` is at `628ffba`. Worktrees were removed. These branches are unmerged because they conflict with `main` after other lanes landed. Rebase each one (take `main`'s `Cargo.lock`, regenerate, fix `apps/margen` conflicts), build, and merge:

| Branch | Feature | State and what is missing |
| --- | --- | --- |
| `feat/editor_ui` (11 commits) | U6 live preview editing with autosave | Conflicts in `Cargo.toml`, `main.rs`, `reading.rs`, `tests.rs`. Not reviewed. Based on `feat/editor_core` (`c333fff`), not `main`. Rune text fields cannot hide ranges, so concealed markers render faint and keep their space. Bullets and checkboxes show as source text. Rune's `TextEdit` history is the only undo history. Autosave conflicts show a notice but write no conflict copy. Keystroke cost on a 10k-line note not measured. Ctrl+E should use `commands::TOGGLE_READING_VIEW`. Must call `take_marker_edit` / `decorate_after_marker_edit` from `core-editor` for the fast ordered-list path. Highest priority. |
| `feat/rightpanel` (8 commits) | N4 right sidebar: backlinks, outgoing links, tags, outline | Conflicts in `main.rs`, `theme.rs`. Review fixes implemented, not re-reviewed. Build after the last rebase unverified. Unlinked mentions is an inert header. Cache key is index revision + path. |
| `feat/searchpanel` (2 commits) | N4b sidebar search view | Conflicts in `main.rs`, `sidebar.rs`, `tests.rs`, `theme.rs`. It already failed to build after the previous rebase (3 errors). Line destination is not tab-owned. Matches inside long quotes land on the quote. |
| `feat/resize` (2 commits) | Draggable splitters and persisted panel sizes | Conflicts in `main.rs`, `tests.rs`. Not reviewed. Right sidebar divider not wired (reuse `splitter::vertical`). Collapse-by-drag not implemented. Device file persists only sidebar width, collapsed state and split ratio. |
| `feat/graph_view` (2 commits) | Graph view | Conflict in `theme.rs` (add `graph_node`/`graph_edge` to `Theme::from_config`, use `theme.ui(..)`). Not reviewed. Only the search and orphans filters exist. `Mod+G` is not wired to the palette. |
| `feat/searchpanel-old` | Stale copy from a rebase | Delete. |

Known gaps on `main`:
- Motion policy (`feat/motion` landed only the dev profile): note open, tab switch, tree expand, and sidebar collapse still use Rune's default 0.3 s layout spring. Missing: `Tx::instant()` for content swaps, short hover fades, a first-paint entrance audit, and a settle test.
- Palette (`628ffba`): landed after a rebase without rerunning clippy, tests, or wasm checks. Highlights are recomputed every frame. The text-focus check only knows about the palette input.
- Tabs (`5b6fa2d`): the tab dropdown does not close on an outside click, and focus after picking an item is not handled. Back/forward dispatch must be reconciled with the palette's `hotkeys.rs` dispatcher.
- Settings (`23c0529`): hotkey rebinding is a stub, custom themes and fonts are not exposed, and `.app/settings.toml` is not watched.
- `core-workspace` (`d4708c7`): not wired to the app (no create, rename, daily note, or watcher in the UI). Successful `replace_if` calls leave displaced notes in `.trash/` with no cleanup.
- `core-editor` (`10d019e`): the < 8 ms target for Enter at the head of a 12.5k ordered list plus decoration is unconfirmed on an idle machine.
- Not wired to the UI yet: `core-sync` + `core-github` (no sync UI), `core-study` + `core-review` (no study session UI).
- Status bar character count differs from Obsidian (1,710 vs 1,726 on the pitch note).
- CI has never run on GitHub (nothing pushed).

Process notes for the next session: run one cargo build at a time (`flock /tmp/margen-cargo.lock`) with a shared `CARGO_TARGET_DIR`. Parallel per-worktree builds overloaded the machine (load 70 on 8 cores). The deepseek provider rate-limits around 10 concurrent agents.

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
- [~] U6. Editor: Markdown source editing with live preview styling and autosave
- [ ] U7. Properties panel for frontmatter
- [ ] U8. Status bar: backlinks, properties, words, characters

### Navigation and productivity
- [x] N1. Quick switcher (Ctrl+O) and command palette (Ctrl+P)
- [x] N2. Split panes and navigation history
- [ ] N3. Wikilink navigation and autocomplete
- [~] N4. Backlinks, tags, and search side panels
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
