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

The app on `main` opens a vault read-only. It has the explorer, reading view, properties, tabs, split panes, history, the quick switcher (Ctrl+O), the command palette (Ctrl+P), and settings (Ctrl+,). Notes cannot be edited yet: the editor is on an unmerged branch. All worktrees were removed. The work in progress is in the local branches listed below.

### Next steps, in order

1. Rebase and merge `feat/editor_ui` so notes can be edited.
2. Rebase and merge `feat/resize`, `feat/rightpanel`, `feat/searchpanel`, and `feat/graph_view`, one at a time, building after each one.
3. Run full verification on `main`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, and the wasm check for every `crates/core-*`.
4. Apply the motion policy (instant content swaps).
5. Connect `core-workspace` to the UI: create, rename, delete, daily note, and watcher.
6. Build the sync UI (`core-sync` + `core-github`) and the study session UI (`core-study` + `core-review`).

### How to rebase an unmerged branch

```sh
git worktree add ../Margen-wt/<name> feat/<name>
cd ../Margen-wt/<name>
git rebase main            # on Cargo.lock conflicts: git checkout --theirs Cargo.lock, then regenerate with cargo build
CARGO_TARGET_DIR=/home/nacho/Documents/Margen/target flock /tmp/margen-cargo.lock cargo build --workspace
git -C /home/nacho/Documents/Margen merge --ff-only feat/<name>
```

### Unmerged branches

#### `feat/editor_ui`: U6, editable live preview with autosave (highest priority)

- Base: `feat/editor_core` (`c333fff`), not `main`. Last commit: `f58ccbf`.
- Rebase conflicts: `Cargo.toml`, `main.rs`, `reading.rs`, `tests.rs`, `workspace.rs`. Since the branch was created, `main` gained settings, the extra argument to `reading::properties`, `HistoryEntry`, `tab_active`, and command bindings.
- Not reviewed. Verified only on its own base (29 tests, clippy, fmt). Nothing has been verified after a rebase.
- Ctrl+E must use the `commands::TOGGLE_READING_VIEW` binding from `main`. This change was written during the aborted rebase but never committed.
- Live preview gaps compared with Obsidian:
  - Rune text fields cannot hide ranges, so Markdown markers (`**`, `#`, `[[`) render faint and keep their space instead of being hidden.
  - Bullets and task checkboxes appear as source text (`-`, `[ ]`) instead of being drawn as glyphs.
  - Heading spacing is tighter than in the reading view.
- Undo: the only history is Rune `TextEdit`'s. A Markdown command is a single `undo_group` step. The history in `core-editor` is unused.
- Autosave: if the file changed on disk, the app keeps the buffer and shows a notice but does not write a conflict copy. On quit, the final blocking save can race a save already in flight (a very small window).
- The index refresh after a save runs in `poll` and has not been measured.
- To get the fast ordered-list path, call `take_marker_edit` / `decorate_after_marker_edit` from `core-editor`.
- Not measured: keystroke cost on a 10k-line note in release. Not tried in a real window, only headless.

#### `feat/rightpanel`: N4, right sidebar (backlinks, outgoing links, tags, outline)

- Last commit: `bf9a3ec`. Conflicts in `main.rs` and `theme.rs`.
- The review fixes are implemented but were not re-reviewed. The build after the last rebase was never verified.
- "Unlinked mentions" is an inert header.
- Snippet cleanup only covers common inline markup.
- Tag selection and unresolved outgoing links are inert.
- The model cache uses index revision + note path as its key, so a note reloaded at the same path can show stale data.

#### `feat/searchpanel`: N4b, search view in the sidebar

- Last commit: `31deddf`. Conflicts in `main.rs`, `sidebar.rs`, `tests.rs`, and `theme.rs`.
- It already failed to build after the previous rebase: 3 errors (E0432, E0599) from collisions with settings and the editor.
- The jump-to-line destination is stored in `State.pending_line`, not in the tab's `PendingOpen`.
- A match inside a long quote scrolls to the whole quote, not to the matching paragraph.
- Match case now lives in `core-index` (`search_with`). Its tests were not rerun after the last rebases.

#### `feat/resize`: resizable panels

- Last commit: `ec9bc3d`. Conflicts in `main.rs` and `tests.rs`. Not reviewed.
- The right panel divider is not wired. Reuse `splitter::vertical` once `feat/rightpanel` lands.
- Dragging the sidebar below ~120 px does not collapse it.
- The device file (`~/.config/margen/device.toml`) only stores the sidebar width, its collapsed state, and the ratio between two panes. With 3 or more panes, the weights stay in memory only.

#### `feat/graph_view`: graph view

- Last commit: `17eda40`. Conflict in `theme.rs`: add `graph_node`/`graph_edge` to `Theme::from_config`, and replace the free `theme::ui(..)` functions with `theme.ui(..)`.
- Not reviewed. Verified only against `5b6fa2d`.
- Only the "Search files" and "Orphans" filters exist. There are no groups, colors, or forces, and no local graph.
- `Mod+G` (`graph:open`) is bound in `core-config` but not dispatched from the palette.
- With 10k notes, the layout takes 1.7 s on a background thread. Interactive pan and hover were not profiled.

#### `feat/searchpanel-old`

- A stale copy left over from a rebase. Delete it.

### Known gaps on `main`

- Animations: only the dev profile changed (`cba6d5b`), which reduced dev CPU per frame from 6.0 to 1.3 ms on average. Opening a note, switching tabs, expanding folders, and collapsing the sidebar still use Rune's default 0.3 s spring. Missing: `Tx::instant()` for content swaps, short hover fades, an audit of first-paint entrance animations, and a test that asserts the UI settles in the same frame.
- Palette (`628ffba`): landed after a rebase without rerunning clippy, tests, or wasm. Highlights are recomputed every frame. The "text field has focus" check only knows about the palette input; revisit it when the editor lands.
- Tabs (`5b6fa2d`): the tab dropdown does not close on an outside click, and focus is not handled after picking an item. Back/forward dispatch must be unified with the `hotkeys.rs` dispatcher.
- Settings (`23c0529`): hotkey rebinding is a stub. Custom themes and fonts are not exposed. `.app/settings.toml` is not watched. Several settings are written but nothing uses them yet: new note location, attachment folder, link format, default view.
- `core-workspace` (`d4708c7`): not connected to the app. Every successful `replace_if` leaves the displaced note in `.trash/`, and nothing cleans it up. Attachment embeds are not rewritten on rename. The watcher was tested on Linux only.
- `core-editor` (`10d019e`): the < 8 ms target for Enter at the head of a 12.5k-item ordered list plus decoration is unconfirmed (it was measured with the machine overloaded).
- No UI for sync (`core-sync` + `core-github`) or for study (`core-study` + `core-review`).
- The status bar character count differs from Obsidian (1,710 vs 1,726 on the pitch note).
- CI has never run on GitHub: nothing has been pushed.

### Process notes for the next session

- Run one cargo build at a time (`flock /tmp/margen-cargo.lock`) with a shared `CARGO_TARGET_DIR`. Parallel builds, each worktree with its own `target/` (2-7 GB), overloaded the machine (load 70 on 8 cores).
- The deepseek provider rate-limits (429) around 10 concurrent agents. Launch agents in batches of 3-4.
- Several branches landed with conflicts because they lived too long. Merge small, frequent pieces.

## Wave: 2026-11-30 evening (parallel lanes)

Landed since the stop note. `main` reached `a501ab8` with the editor, Spanish/English UI, embeds, trash pruning, parallel index build and instant motion.

Editor and writing:
- U6 live preview editing with autosave (`210901c`). Notes open in edit mode by default.
- Autosave livelock fixed (`eabe4cb`): a failed save retried on every poll, which hangs the app on a read-only note or vault.
- Trash pruning, empty and restore with hold markers for displaced originals (`8a87e56`).

Navigation and reading:
- Wikilink navigation in the reading view with hover preview and a create prompt (`70688b2`, `79ee05a`).
- Images, PDF and audio cards, and transclusions (`a501ab8`).
- Tabs: menu dismiss, disabled history commands, overflow test (`702cae1`).

Infrastructure:
- Index builds on several threads: 986 ms to 370 ms on a 10k-note vault (`015db06`, `8c0f217`).
- Motion policy: content swaps are instant, hover and popovers fade in under 120 ms (`6ae5774`).
- Status bar: backlinks, properties, words and characters; the character count now matches Obsidian's UTF-16 rule (`fd08d18`).
- English and Spanish message catalog with a `language` setting (`93b27ce` to `9b9beaa`).

Process notes:
- One `margen-cargo` entry point wraps cargo in a global `flock`, a hard timeout and a per-worktree target directory. A target directory shared between worktrees mixes artifacts and produces false failures and false greens.
- Headless runs must use a copy of the fixture vault: the editor writes, and one run toggled a checkbox in `fixtures/sample-vault`.
- The deepseek provider allows about three concurrent agents per model. `claude-code/claude-sonnet-5-5` (high) is the overflow lane.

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
