---
name: margen-rune
description: Implement and verify Margen's UI with Rune from anomalyco. Use for the desktop window, Markdown editor, components, focus and keyboard navigation, headless tests, Rune updates, and WebAssembly builds for GitHub Pages.
---

# Rune in Margen

Use this skill for Margen's Rust app on desktop and web. The [OpenCode Rune `rune-ui` skill](https://github.com/anomalyco/opencode-rune/blob/dev/skills/rune-ui/SKILL.md) renders mockups in OpenCode replies; it is not a guide to building a standalone app.

## Choose the reference

1. Read [architecture](../../../docs/architecture.md) and check the current phase in [product and roadmap](../../../docs/product.md). If the Cargo workspace does not exist yet, do not assume Margen's commands are available.
2. Once the workspace has a pinned Rune `rev`, use it in place of the source revision linked below. The links reference `3592b1e33c4ffd62162c47ad71128a3109956df9`; they do not pin Margen's dependency.
3. Check an upstream example, source file, or test at the pinned revision before assuming an API signature.

## Dependencies and structure

- Use `anomalyco/rune`, the graphics framework, not the scripting language crate of the same name. Pin a `dev` revision and use the exact same URL and revision for all Rune crates and patches.
- Check [Rune's Cargo.toml](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/Cargo.toml) and add its `[patch.crates-io]` entries to the workspace root manifest, pointing to the Rune Git URL and revision. Cargo does not inherit patches. When updating Rune, review the full patch list and the [upstream toolchain](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/rust-toolchain.toml), update the lockfile, and verify native and wasm builds.
- The [official CLI](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/crates/rune-cli/README.md) includes `rune new`, `rune dev`, and `rune check`. Use the scaffold as a reference. Keep one UI crate in the Margen workspace and keep Rune out of the core.

## Implement the UI

- Start from [`examples/hello`](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/examples/hello/src/main.rs): `AppSpec`, Rust state, and a view function returning `El`. Check the [example index](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/examples/README.md) for an existing component or interaction before writing one.
- Give interactive controls stable keys, roles, and accessible names. Verify visible focus and keyboard navigation. Keep file access, indexing, and network requests out of views and synchronous handlers. Feed results back into UI state when ready.
- For the prototype editor, read [text editing](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/crates/rune/README.md#rich-text-editing) and [`rich-clipboard`](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/examples/rich-clipboard/src/main.rs) before implementing selection, IME, or clipboard handling. Try `TextEdit` and Parley with a long note. Keep Markdown as the source rather than the UI's rich-text format. Check the cursor, selection, undo, and paste when showing or hiding syntax on the active line.

## Verify changes

- For apps that start with `rune::run` or `App::run`, use the [headless flags](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/crates/rune/README.md#agent-tooling-headless-no-window-same-renderer-fixed-virtual-clock) in the debug binary. Render PNGs with `--snap`, inspect roles and keys with `--tree`, and replay input with `--script`. Release builds need the `tooling` feature for these flags.
- For repeatable behavior tests, use [`headless_runtime`](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/crates/rune/README.md#testing-an-app-headless) or the test pattern in `hello`. Check the result of the interaction, such as focus returning to the editor after closing the command palette.
- For web changes, follow [`web-hello`](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/examples/web-hello/src/lib.rs) and the [wasm guide](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/WEB.md#give-your-app-a-wasm-entrypoint) for `cdylib`, `wasm-bindgen`, target-specific features, and the official build script. Disable `hot` and `native-file-dialog` on wasm. Match the `wasm-bindgen-cli` version to the lockfile. Test the canvas, focus, and text input in a supported browser, including the Pages subpath when relevant. See [Margen Web](../../../docs/web.md) for pairing.
