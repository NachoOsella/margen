# Code audit findings

This audit covers the Rust core, desktop and web apps, CI, and supporting tools. The fixes share one worktree. Unrelated changes in the worktree are not part of this report.

## Rust core

| Finding | Fix |
| --- | --- |
| A browser vault could interpret a missing cached file as permission to delete a remote note. It could also send a deletion for a note that never reached GitHub or acknowledge an excluded deletion it did not send. | [Browser sync](../crates/core-web/src/store.rs) refreshes the remote tree if a pending write has no cached bytes. It queues deletions for tracked files only and acknowledges only those included in the push. |
| A second remote edit arriving between merge and push could produce a false conflict on retry. | [Browser sync](../crates/core-web/src/store.rs) records the incoming blob and its merge base together, while keeping the merged local version queued. The retry uses the latest remote version as the common ancestor. |
| When a pull stopped midway, a new ETag could hide the incomplete sync, or accepted notes could remain absent from the index. | [Browser sync](../crates/core-web/src/store.rs) drops the ETag on error, refreshes views for files it already accepted, and retains the paths needed to retry an interrupted view update. |
| Recording a web review could rewrite malformed bytes in the study log if the existing tail did not parse or the new timestamp sorted earlier. | The [web review store](../crates/core-web/src/store.rs) appends a line to the original bytes and orders only the in-memory records. |
| An incremental review after a pull could mark stale FSRS state current and skip the remote reviews. | The [study history](../crates/core-web/src/study.rs) advances incrementally only from the preceding revision and otherwise rebuilds on demand. |
| Loading an out-of-order review log repeatedly shifted vectors as lines were inserted in sorted order. | The [review log parser](../crates/core-review/src/log.rs) collects, sorts, and deduplicates each list once, avoiding quadratic element moves in the worst case while preserving the canonical order and line diagnostics. |
| Search sessions could reuse candidates from the wrong index when two snapshots had the same local revision number. A narrowed scan also kept visiting notes after the last candidate. | The [index](../crates/core-index/src/lib.rs) assigns a distinct revision to each changed snapshot. [Search](../crates/core-index/src/search.rs) stops once it has visited all selected candidates. The [workspace integration test](../crates/core-workspace/tests/local_fs.rs) checks that unchanged source was reused instead of assuming consecutive revision numbers. |

Six regressions failed before the fixes and passed after. In the final temporary workspace without Rune, 1,217 tests passed, including the generator and filesystem tests, with 10 ignored. The core Wasm check also passed there. Both runs excluded `core-ai` because unrelated AI edits in that snapshot did not compile. Clippy with `-D warnings` passed for the modified Rust core crates and `gen-vault`. No performance benchmark was run.

## Applications and CI

| Finding | Fix |
| --- | --- |
| Reopening desktop Find or switching to Replace could overwrite the query with the selected match. Case-insensitive searches could change spelling, for example from `one` to `One`. | [Find](../apps/margen/src/find.rs) seeds the query from the editor selection only when opening a new search, not when refocusing the same search. |
| Signing out of the private web vault could clear offline edits before they made it to GitHub. | The [web command](../apps/margen-web/src/engine.rs) checks pending writes and deletions before clearing the cache. [Settings](../apps/margen-web/src/menu.rs) offers Sync and a separate, explicitly labeled discard action. |
| The private web editor left a single long line in one field even when it exceeded the chunk limit. | The [draft editor](../apps/margen-web/src/state.rs) prefers line breaks but can split at a UTF-8 character boundary. It rejoins the original text and counts a word spanning multiple fields only once. |
| Repeated headings could get the same anchor as headings ending in a numeric suffix. The outline could jump to the wrong heading. | The [reader renderer](../apps/margen-web-next/src/render.ts) records every assigned slug, including generated ones, and skips suffixes already in use. |
| The React reader tests did not run in the pull request workflow, and the Pages build job had deploy permissions it did not need. | [CI](../.github/workflows/ci.yml) runs the reader's Node tests. The [Pages workflow](../.github/workflows/pages.yml) gives deploy permissions only to the deploy job. |

The heading-anchor regression failed before the fix. After the fix, all 36 React tests, the Wasm index build, TypeScript checking, and the React production build passed. The index's native thread helper is no longer compiled as dead code on Wasm. The long Unicode line regression failed before the fix and passed in an isolated Rust harness. The Rune desktop Find and Rune web sign-out regressions use the existing headless tests.

## Web build

### The private vault could get stuck on its loading screen

If `app.js` or one of its dependencies failed to load, the browser could not evaluate the startup module. The static import ran before the code that shows the startup error, so the page kept saying it was loading.

The [web build script](../scripts/web-build.sh) now loads `app.js` inside the same error handler that covers WebAssembly initialization. It checks for WebAssembly before loading the app, hides the loading status on failure, and uses the same fragment-free error message in the notice and the console.

Verification: the missing `app.js` case failed before the fix. After the fix, a Node.js module harness with a mock DOM passed for a missing app module, a missing dependency, a rejected Wasm initializer, unavailable WebAssembly, and successful initialization. The headless browser timed out before loading a page, so this does not verify actual browser startup.

### The Wasm build preflight returned success with an unusable CLI

`./scripts/web-build.sh --check-only` reported success when `wasm-bindgen` was missing or differed from `Cargo.lock`, although an actual build would stop. The [script](../scripts/web-build.sh) now counts both cases as failures and prints the install command.

Verification: `bash -n scripts/web-build.sh` passed. The preflight returned zero with the installed, pinned CLI and nonzero with a missing CLI or a substitute reporting the wrong version. The mismatched version returned zero before the fix.

## Vault generator

The generator's `--check` only needs to count notes with backlinks. It was building the full backlink snippets and discarding them. [`gen-vault`](../tools/gen-vault/src/main.rs) now uses the index's lightweight backlink count. The output format is unchanged. All six generator tests passed in the temporary Rust workspace.

## Follow-up

The following risks were identified by reading the code. They were not reproduced end to end or changed in this pass.

- [Browser persistence](../crates/core-web/src/store.rs) writes file bytes and sync metadata separately. If persisting metadata fails and the tab reloads, the cache can contain an edit that is no longer queued. Make the write and queue update atomic, then test failures and reloads against IndexedDB.
- [Browser push](../crates/core-web/src/store.rs) does not apply the [desktop planner's](../crates/core-sync/src/plan.rs) protections for conflict groups and colliding paths. In particular, the original can be pushed while its conflict copy is excluded or too large. Keep both versions together in the push decision.
- [Desktop study](../apps/margen/src/study/store.rs) keeps implicit card IDs in `cards.tsv`, while the [web store](../crates/core-web/src/store.rs) inserts IDs in Markdown. Agree on one identity scheme so reviews follow the same card on both platforms.
- Two private-vault tabs have separate in-memory state but share IndexedDB. [The browser shell](../apps/margen-web/src/browser.rs) and [cache backend](../crates/core-web/src/idb.rs) do not coordinate writes across tabs. Test concurrent edits in a browser before changing the write model.
- Reloading or closing a tab can discard an unsaved draft. Draft text lives only in the [web app state](../apps/margen-web/src/state.rs). Reload warnings and draft recovery were not added.

The [web guide](web.md#pairing) now clarifies a pairing limitation: the access check covers the selected repository and cannot verify that the token is scoped to that repository alone. The pairing checks themselves were not changed.

The desktop and private web Rune checks in the full workspace could not resolve the pinned Rune revision from the local cache. A shallow fetch attempt timed out. The headless scenes, real-browser behavior, GitHub sync against a private test repository, and Pages deployment remain unverified.
