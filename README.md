# Margen

Margen is a desktop app built with Rust and Rune for writing Markdown notes, syncing them to a private GitHub repository, and reviewing them with flashcards. Notes live in a regular folder. You can open them in Obsidian or any text editor without importing or converting them.

The desktop app is designed to work offline. Margen Web will run the same app in WebAssembly so you can read, search, and review notes on your phone. GitHub Pages will host the app, not your notes.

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
cargo check -p core-vault -p core-markdown -p core-index -p core-config --target wasm32-unknown-unknown
cargo run -p margen                             # the window
cargo run -p margen -- --snap target/snap.png   # headless render, no window
```

Debug builds always accept Rune's headless flags (`--snap`, `--tree`, `--script`); release builds need Rune's `tooling` feature. The core crates under `crates/` must not depend on Rune and must keep building for `wasm32-unknown-unknown`.
