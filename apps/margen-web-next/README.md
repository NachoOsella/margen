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
npm test             # helper, renderer and theme tests (Node 22.18 or newer)
```

The tests run on Node's built-in test runner without a build step. `tests/text.test.ts` covers snippet clipping around a match, the block a search hit lands on and backlink context; `tests/render.test.ts` covers escaping, the bounded `<u>` and frontmatter lists; `tests/theme.test.ts` covers preset contrast, the stored schema and the boot script the build inlines; `tests/preferences.test.ts` covers the public settings module and storage failures.

## Find, search and backlinks

Find (`Mod+O`, or the Find button) opens the quick switcher; its Text tab, or `Mod+Shift+F`, searches the text of every note with the desktop's query syntax. Notes show their backlinks under the text. All three come from `core-index`, the desktop's index, compiled to WebAssembly in `index-wasm/` and run in a Web Worker. Opening Find shows recent notes and file names without the index, so it can focus the field during the tap. The worker and the 1.6 MB module (about 500 KB gzipped) load when you enter a query or the backlinks section has been on screen for a moment. Once the index is built, later notes ask for their backlinks right away.

The generated files in `src/index-wasm/` are ignored by Git. Run `npm run build:index` after cloning and whenever the adapter or the core crates it uses change.

## Settings

The reader installs as a standalone app: the Pages build ships a relative manifest, a local SVG favicon and 192/512 px icons, and the service worker is not needed for the reader to work. JetBrains Mono (regular and italic, with its OFL licence) ships with the bundle; the system sans and serif stacks need no download.

One dialog holds every preference. It opens from the sliders button in the phone's top bar or at the foot of the desktop rail; Files, Outline and Find keep the three phone dock slots. Inside: theme, reading font, text size, line spacing, the backlinks and statistics sections, and a collapsed list of per-role colors.

- Themes: `system` follows the device; `light` and `dark` keep the palettes the reader had before themes; `gruvbox-material-dark-hard` uses the desktop preset's background `#1d2021`, secondary `#181a1b`, code `#282828`, body `#d4be98`, green accent `#a9b665` and aqua link `#7daea3`, with a warm heading scale. Every Markdown role reads a `--md-*` token, so a theme or an override changes only those values, and the Obsidian presets leave the roles at the body color.
- Reading font: JetBrains Mono (default), System Sans or System Serif.
- Text size: Default 17 px, Large 19 px, Extra large 21 px. Headings, quotes, code and tables scale with it in `em`.
- Line spacing: Default 1.65, Relaxed 1.85.
- Note: show or hide backlinks and the word and character statistics. Hiding backlinks also avoids starting the index when you reach the end of a note.
- Colors: per-role pickers for the active preset, with a WCAG ratio and a warning when a value falls under its minimum (4.5:1 for text, 3:1 for rules and marks, the highlighted text's own ratio for `==highlight==`). Each role has `Reset`, the palette has `Reset all ... colors`, and `Reset settings` returns every preference to its default.

Preferences live in `localStorage` under one key, `margen-web-next:reader-preferences`:

```json
{
  "theme": "system",
  "font": "jetbrains-mono",
  "textSize": "regular",
  "lineSpacing": "regular",
  "showBacklinks": true,
  "showStatistics": true,
  "colors": { "gruvbox-material-dark-hard": { "--md-h1": "#ea6962" } }
}
```

`theme` is `system`, `light`, `dark` or `gruvbox-material-dark-hard`; `font` is `jetbrains-mono`, `system-sans` or `system-serif`; `textSize` is `regular`, `large` or `extra-large`; `lineSpacing` is `regular` or `relaxed`; `colors` maps a preset id to the role tokens in `src/theme.ts` and `#rrggbb` values. Anything else (an unknown theme, a named color, a token outside the list, a non-boolean toggle) is dropped in favour of the default, so a corrupt or hand-edited entry cannot break the page. A theme id from before the reader published `light` and `dark` (`obsidian-light`, `obsidian-dark`) still opens with its palette. Overrides belong to their preset, so switching themes never loses them.

The build inlines the same function the dialog uses into `<head>` (`preferencesBoot` in [vite.config.ts](vite.config.ts)). It applies the saved theme, font choice, size, spacing, colors and browser-bar color before the stylesheet and the app bundle load. Settings loads on demand. The index worker and its Wasm module stay unloaded until a query or the backlinks need them.

The installed app's splash and toolbar colours come from `public/manifest.webmanifest`, which is static. The reader updates the browser's `theme-color` for the current theme, but a manifest cannot follow a runtime choice; the manifest keeps its light colour as a platform limit.

## Format limits

- Raw HTML in a note is shown as text. The one bounded exception is `<u>text</u>`: the exact lowercase pair, no attributes, closed on the same line. Everything else, including `<u class=...>` and `<script>`, is escaped, and rendering never rewrites the Markdown source.
- Strikethrough, highlight, tags, wikilinks and callouts render. Blocks keep their TeX source and carry no syntax highlighting, a deliberate limit that keeps large highlighters out of the startup bundle.
- The article takes its language from the document (`<html lang="en">`). The reader has no per-note language setting yet, so a note written in Spanish is not marked as Spanish for screen readers.

The [Pages workflow](../../.github/workflows/pages.yml) publishes this reader at the site root. **Connect a vault** opens the separate Rune app at `./vault/`. The standalone Vite preview does not include that second build.

The bundle uses relative asset URLs and query-string routes (`?n=<vault path>`), so it works from a GitHub Pages project subpath without rewrites. Heading anchors stay in the URL fragment. Each note is a separate lazy chunk; the startup bundle only holds the list of paths. The last opened note is kept in `localStorage`.
