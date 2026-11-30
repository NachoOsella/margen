# Agent instructions

Margen is a Markdown notes app built with Rust and Rune. The workspace has started: `crates/core-vault`, `crates/core-markdown`, `crates/core-index` and `crates/core-config` hold the Rune-free core, and `apps/margen` holds the Rune window. `core-sync`, `core-study` and the Pages workflow are still planned. The [Development](README.md#development) section of the README lists the build, test, wasm check and headless snapshot commands.

## Before making changes

- Read the [PRD](docs/prd.md) and the relevant phase in [Product and roadmap](docs/product.md). If a proposal changes the scope, mark it as a proposal, not a decision.
- For UI, editor, Rune dependencies, headless captures, or web builds, load the [Rune skill](.agents/skills/margen-rune/SKILL.md). Check examples and APIs against the pinned revision.
- Read the guide for the area you are changing: [architecture](docs/architecture.md), [sync](docs/sync.md), [study](docs/study.md), or [web](docs/web.md).

## Constraints

- Keep the Rust core independent of Rune. Isolate disk, network, and credential access behind the interfaces each platform needs. Do not block the UI on saving, indexing, or syncing.
- Keep Markdown as the source of truth. Do not introduce a proprietary note format or overwrite a conflicting version without preserving its contents.
- Keep private user data out of this repository. Test sync with synthetic vaults and a private test repository. Do not log or commit tokens, pairing QR codes, or real notes.
- Start with the prototype. Plugins and AI are outside the MVP. Support keyboard navigation and plan for English and Spanish in v1.

## Verification

- Test the behavior you changed. Prioritize data loss, external edits, conflicts, reconnection, and keyboard workflows.
- Check the native target and confirm the core still builds for `wasm32-unknown-unknown`. Use headless scenes for UI changes, but test browser behavior in a browser.
- Update the docs if contracts or commands change. State what you ran and what remains unverified.
