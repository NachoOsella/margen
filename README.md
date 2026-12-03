<p align="center">
  <img src="apps/margen-web-next/public/icon-192.png" width="72" height="72" alt="">
</p>
<h1 align="center">Margen</h1>
<p align="center">Markdown notes, private GitHub sync, and spaced repetition.</p>
<p align="center">
  <a href="https://nachoosella.github.io/margen/"><strong>Try the web demo</strong></a> ·
  <a href="#quick-start">Run the desktop app</a> ·
  <a href="#desktop-features">Explore features</a> ·
  <a href="#development">Development</a>
</p>

![Margen desktop in Gruvbox, with a Markdown note between the file tree and heading outline](docs/screenshots/desktop-workspace.webp)

Margen is a desktop notes app built with Rust and [Rune](https://github.com/anomalyco/rune). A **vault** is a regular folder of `.md` files. Open the same folder in Margen, Obsidian, or a text editor. You can write and study offline, with no Margen account. GitHub sync is optional.

## Desktop features

| | What you can do |
| --- | --- |
| **Write and read** | Edit in Live Preview, switch to raw Markdown, or open a read-only view. Work with tables, task lists, footnotes, callouts, highlighted code, and LaTeX-style math. Fold sections or find and replace text in a note. The reading view renders supported Mermaid diagrams, and PDFs open in their own viewer. |
| **Manage your vault** | Open and switch between local folders. Create, rename, and move notes; Margen updates their wikilinks on rename and picks up changes made in other editors. Deleted items go to recoverable trash. |
| **Connect notes** | Autocomplete `[[wikilinks]]` to notes or headings, preview linked notes, and embed notes or images. Inspect backlinks and turn unlinked mentions into links. Browse tags, jump through the heading outline, edit YAML properties, and filter the local or global graph. |
| **Find and organize** | Jump to a note with the quick switcher, search the full vault with filters such as `tag:` and `path:`, or run actions from the command palette. Use tabs, side-by-side panes, bookmarks, daily notes, and Markdown templates. |
| **Set up your workspace** | Choose a built-in theme or make your own palette, including colors for individual Markdown styles. Adjust fonts, workspace scale, and motion, or hide panels with Zen mode. Use English or Spanish and rebind shortcuts with the Obsidian or VS Code preset as a starting point. |

### Study from your notes

Tag a note with `#flashcards` and write a question and answer directly in it:

```markdown
#flashcards

What does FSRS stand for? :: Free Spaced Repetition Scheduler
This sentence has a ==blank== to recall.
```

Margen also supports reversed cards, multiline answers, and cards generated from headings. The Study Hub groups cards by folder and flashcard tag. Review due cards with FSRS scheduling, or use quick review to practice without changing the schedule. Reveal with **Space**, rate with **1** through **4**, or jump straight to the source note.

Plan an exam around selected folders, tags, or notes. Margen estimates the daily workload, lets you prioritize notes, and tracks review activity and retention. Timed mock exams show a score without affecting your review schedule. See [Study mode](docs/study.md) for the syntax and scheduling details.

<p align="center">
  <a href="docs/screenshots/desktop-graph.webp"><img src="docs/screenshots/desktop-graph.webp" width="48%" alt="Local graph with color-coded notes and folder, tag, and depth filters"></a>
  <a href="docs/screenshots/desktop-study.webp"><img src="docs/screenshots/desktop-study.webp" width="48%" alt="Flashcard review with the answer revealed, four ratings, and the next review intervals"></a>
</p>

### Sync through a private GitHub repository

Connect a vault and branch from the desktop sync panel. Margen uses GitHub's API, so you don't need Git installed to sync. Work offline, then sync automatically when you're back online or use **Sync now**. Review history and exam plans travel with the connected vault. If a note can't be merged, Margen keeps a conflict copy. You can also inspect diffs and restore an earlier version from GitHub history. See the [sync guide](docs/sync.md) for setup and credential handling.

## Mobile web reader

<p align="center">
  <a href="docs/screenshots/mobile-reader.webp"><img src="docs/screenshots/mobile-reader.webp" width="29%" alt="Mobile web reader displaying Markdown lists in Gruvbox with a bottom navigation bar"></a>
  <a href="docs/screenshots/mobile-outline.webp"><img src="docs/screenshots/mobile-outline.webp" width="29%" alt="Mobile heading outline open above the bottom navigation bar"></a>
  <a href="docs/screenshots/mobile-search.webp"><img src="docs/screenshots/mobile-search.webp" width="29%" alt="Mobile full-text search with highlighted matches and note excerpts"></a>
</p>

The [GitHub Pages demo](https://nachoosella.github.io/margen/) is a React reader with a sample vault. On a phone, open **Files** for the folder tree, **Outline** to jump to a heading, or **Find** to look up a title or search note text. Follow wikilinks and backlinks, and go back to where you were reading. The reader uses native browser scrolling and text selection.

Settings cover light, dark, and Gruvbox themes, the reading font, text size, line spacing, and per-style colors. You can hide backlinks or note statistics. Preferences stay in the browser. Chrome on Android can install the reader in a standalone window, but installation does not add offline access.

> [!NOTE]
> The public demo is read-only and cannot open private vaults, edit notes, sync, or run study sessions. The [separate Rune web build](docs/web.md#rune-web-app-development) supports private GitHub vaults, search, basic Markdown editing, and FSRS reviews. It caches notes in the browser and connects by desktop QR pairing or a repository-scoped token. It is not deployed to GitHub Pages.

## Quick start

In a checkout of this repository, use [rustup](https://rustup.rs/) to pick up the pinned toolchain in [`rust-toolchain.toml`](rust-toolchain.toml). On Debian or Ubuntu, install `pkg-config`, `libfontconfig1-dev`, `libwayland-dev`, and `libxkbcommon-dev`. The first build fetches the pinned Rune revision.

```sh
cargo run -p margen --locked -- fixtures/sample-vault
```

To use your own vault, replace `fixtures/sample-vault` with the path to a folder of Markdown files. Use **Mod+O** to jump to a note, **Mod+E** to toggle reading view, **Mod+P** for the command palette, and **Mod+Shift+F** to search the vault. These are the default bindings: **Mod** is **Ctrl** on Linux and Windows and **Command** on macOS.

## Development

The desktop app is in [`apps/margen`](apps/margen), the public reader in [`apps/margen-web-next`](apps/margen-web-next), and the separate Rune web app in [`apps/margen-web`](apps/margen-web). The Rust core does not depend on Rune. The React reader uses the same search and backlink index through WebAssembly in a worker.

```sh
cargo build -p margen --locked
cargo test --workspace --locked
cargo check --locked --target wasm32-unknown-unknown -p 'core-*' -p margen-web --lib
cargo run -p margen --locked -- fixtures/sample-vault --scene right-outline --snap target/workspace.png
```

<details>
<summary>Build the web apps locally</summary>

For the React reader, use Node.js 22.12 or newer, the workspace Rust toolchain with the Wasm target, and the `wasm-bindgen` CLI version pinned in the [index manifest](apps/margen-web-next/index-wasm/Cargo.toml).

```sh
npm --prefix apps/margen-web-next ci
npm --prefix apps/margen-web-next run build:index
npm --prefix apps/margen-web-next run build
npm --prefix apps/margen-web-next run preview
```

For the private-vault Rune web build, use the `wasm-bindgen` CLI version pinned in [`Cargo.lock`](Cargo.lock):

```sh
./scripts/web-build.sh --out dist/web-rune
```

See the [web guide](docs/web.md) for pairing and deployment. The [Pages workflow](.github/workflows/pages.yml) publishes only the React reader.

</details>

<details>
<summary>Fast development loop and test data</summary>

```sh
cargo check -p margen --locked --tests
cargo test -p margen --locked
cargo run -p gen-vault --locked -- /tmp/margen-demo-vault --notes 500 --seed 7 --check
```

In parallel worktrees, use `margen-cargo` if installed to share build slots while keeping separate target directories. `gen-vault` writes reproducible synthetic notes to a missing or empty directory. `--check` reads them back, indexes them, and checks that the wikilinks resolve.

Rune's debug builds accept `--list-scenes`, `--snap`, `--tree`, and `--script`. Use a release build to judge UI performance. The [CI workflow](.github/workflows/ci.yml) checks formatting, Clippy, tests, the native build, and Wasm compatibility.

</details>

## Documentation

[Product and roadmap](docs/product.md) · [Architecture](docs/architecture.md) · [GitHub sync](docs/sync.md) · [Study mode](docs/study.md) · [Web apps](docs/web.md) · [Product requirements](docs/prd.md)

[Agent instructions](AGENTS.md) · [Rune development guide](.agents/skills/margen-rune/SKILL.md) · [MIT License](LICENSE)
