# Margen Web (React prototype)

A React and Vite reader with Margen's desktop palettes, file tree, and note outline. On phones, Files and Outline open over the reader. On wider screens, they sit beside the note. The Markdown stays in a single HTML article for native scrolling and text selection.

The reader uses the synthetic vault in `fixtures/sample-vault` at build time, excluding `.trash/` and `.app/`. It has no sync, editing or review.

Use Node.js 22.12 or newer, the repository's Rust toolchain with the `wasm32-unknown-unknown` target, and the `wasm-bindgen` CLI pinned in `index-wasm/Cargo.toml`.

```sh
npm ci
npm run build:index  # generate the Wasm worker bindings
npm run dev          # development server
npm run build        # type check and static bundle in dist/
npm run preview      # serve dist/
npm test             # text helper regression tests (Node 22.18 or newer)
```

The tests cover the pure helpers in `src/text.ts`: snippet clipping around a match, the block a search hit lands on, and backlink context. They run on Node's built-in test runner without a build step.

## Find, search and backlinks

Find (`Mod+O`, or the Find button) opens the quick switcher; its Text tab, or `Mod+Shift+F`, searches the text of every note with the desktop's query syntax. Notes show their backlinks under the text. All three come from `core-index`, the desktop's index, compiled to WebAssembly in `index-wasm/` and run in a Web Worker. The worker and the 1.6 MB module (about 500 KB gzipped) load only when Find opens or the backlinks section has been on screen for a moment, so opening a note never waits for them. Once the index is built, later notes ask for their backlinks right away.

The generated files in `src/index-wasm/` are ignored by Git. Run `npm run build:index` after cloning and whenever the adapter or the core crates it uses change.

The [Pages workflow](../../.github/workflows/pages.yml) publishes only this reader at the site root. It does not publish the Rune web app or support pairing.

The bundle uses relative asset URLs and query-string routes (`?n=<vault path>`), so it works from a GitHub Pages project subpath without rewrites. Heading anchors stay in the URL fragment. Each note is a separate lazy chunk; the startup bundle only holds the list of paths. The last opened note is kept in `localStorage`.
