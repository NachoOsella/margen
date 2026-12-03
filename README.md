# Margen

Margen is a desktop app built with Rust and Rune for writing Markdown notes, syncing them to a private GitHub repository, and reviewing them with flashcards. Notes live in a regular folder. You can open them in Obsidian or any text editor without importing or converting them.

The desktop app is designed to work offline. [Margen on GitHub Pages](https://nachoosella.github.io/margen/) opens a read-only React reader with sample notes. Choose **My vault** to open the Rune app for private notes, editing, and reviews. GitHub Pages does not host private notes.

## Status

The project is at the start of the prototype. The Cargo workspace and the first Rune window exist; the editor, the vault, and sync are still to come. The first milestone is a prototype that can edit a long note with a live preview and sync it to a private test repository.

This public repository contains the project. Each user will sync their notes to a separate private repository.

## Documentation

- [Product requirements document](docs/prd.md)
- [Product and roadmap](docs/product.md)
- [Architecture and development](docs/architecture.md)
- [GitHub sync](docs/sync.md)
- [Study mode](docs/study.md)
- [Margen Web](docs/web.md)
- [Agent instructions](AGENTS.md) and [Rune skill for Margen](.agents/skills/margen-rune/SKILL.md)

## Development

`Cargo.toml` pins Rune to a `dev` revision and mirrors its `[patch.crates-io]` table; `rust-toolchain.toml` pins Rust 1.99.1 with the `wasm32-unknown-unknown` target. The first build fetches that revision, so it needs network access.

```sh
cargo build -p margen
cargo test --workspace
cargo check -p core-vault -p core-markdown -p core-index -p core-config -p core-github -p core-sync --target wasm32-unknown-unknown
cargo run -p margen                             # the window
cargo run -p margen -- --snap target/snap.png   # headless render, no window
cargo run -p gen-vault -- /tmp/vault --check    # synthetic vault, indexed after writing
cargo run -p margen-web --bin margen-web-preview -- --scene mobile-note --snap target/web-mobile.png
./scripts/web-build.sh --out dist/web           # static Margen Web bundle (requires matching wasm-bindgen-cli)
```

Debug builds always accept Rune's headless flags (`--snap`, `--tree`, `--script`); release builds need Rune's `tooling` feature. The core crates under `crates/` must not depend on Rune and must keep building for `wasm32-unknown-unknown`.

### Fast development loop

In parallel worktrees, use `margen-cargo` to share build slots and keep a separate target directory per checkout. In a standalone checkout without the wrapper, use `cargo` instead.

```sh
margen-cargo check -p margen                    # type-check app edits, without linking
margen-cargo check -p margen --tests            # type-check edits to the tests
margen-cargo test -p margen <test-name>         # build the app test harness and run matches
```

The test harness does not need a preceding `build -p margen`. A test-name filter skips unrelated tests at runtime, not at compile time. Keep the target directory warm and save workspace-wide checks for verification. Use `--timings` to distinguish Cargo's build time from time spent waiting for a wrapper slot.

### Performance

`cargo run -p margen` leaves the workspace crates unoptimised but compiles Rune and its dependencies at `opt-level = 2` (`[profile.dev.package."*"]` in the root manifest). Springs, layout and the renderer at `opt-level = 0` take several times the CPU per frame and make motion feel sluggish, so a plain debug build is not what users feel. `cargo run --release -p margen` is the build to judge smoothness and latency by. For numbers, `cargo run -p margen -- --snap target/snap.png --frames 60` prints per-frame CPU times, and `RUNE_COMMIT_BUDGET_MS=8` prints any commit over budget with where its time went.

### Synthetic vaults

`tools/gen-vault` writes a Markdown vault for benchmarks, index work and manual exploration: 10,000 notes totalling about 50 MB by default, spread over folders, with frontmatter, tags, tables, code blocks and wikilinks that name other notes of the same vault. The destination must be missing or empty, so a run never overwrites or mixes with an existing vault. Output depends only on the seed and the note count, so a run is reproducible. The tool writes files and is therefore native only.

```sh
cargo run -p gen-vault -- /tmp/vault                    # 10,000 notes, seed 1
cargo run -p gen-vault -- /tmp/vault-500 --notes 500 --seed 7 --check
```

`--check` reads the written files back, indexes them with `core-index`, and fails when a wikilink does not resolve. Because the generator only writes into a missing or empty folder, the check covers exactly the vault it just wrote.

### Continuous integration

`.github/workflows/ci.yml` runs on every pull request and on pushes to `main`. Jobs install the toolchain named by `rust-toolchain.toml` and cache Cargo; the Linux libraries Rune links (`libfontconfig1-dev`, `libwayland-dev`, `libxkbcommon-dev`) are installed wherever the workspace is built.

- `fmt`: `cargo fmt --all --check`.
- `clippy`: `cargo clippy --workspace --all-targets --locked -- -D warnings`.
- `test`: `cargo test --workspace --locked`.
- `wasm`: checks every package under `crates/core-*` plus `core-github --features fetch` and `margen-web --lib` for `wasm32-unknown-unknown`. The core list comes from `cargo metadata`, so a new core crate joins automatically.
- `app`: `cargo build -p margen --locked`.

The [Pages workflow](.github/workflows/pages.yml) publishes the React sample reader and the Rune vault app together on relevant pushes to `main` or by manual dispatch. See [Margen Web](docs/web.md#build-and-verification).
