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
- [~] U3. File explorer: tree, folder toggles, active file highlight, toolbar icons, vault footer
- [ ] U4. Tabs and view header: tab strip, breadcrumb, back/forward, reading-mode toggle
- [~] U5. Reading view: headings, paragraphs, lists, quotes, inline code, tables, links
- [ ] U6. Editor: Markdown source editing with live preview styling and autosave
- [ ] U7. Properties panel for frontmatter
- [ ] U8. Status bar: backlinks, properties, words, characters

### Navigation and productivity
- [ ] N1. Quick switcher (Ctrl+O) and command palette (Ctrl+P)
- [ ] N2. Split panes and navigation history
- [ ] N3. Wikilink navigation and autocomplete
- [ ] N4. Backlinks, tags, and search side panels
- [ ] N5. Daily notes
- [ ] N6. File watcher reflects external edits

### Later
- [ ] S1. GitHub sync (`core-sync`)
- [ ] W1. wasm build of the app

## Log

<!-- newest first -->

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
