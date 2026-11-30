# Fixtures

Synthetic data used for development, tests, and visual comparison against
[docs/reference/obsidian-dark.png](../docs/reference/obsidian-dark.png).

## sample-vault

A plain Markdown vault with no `.obsidian` folder, so every tool reads the same
files Obsidian would. All content is fictional.

- The file tree mirrors the reference screenshot: `Assets`, `Daily`, `index`,
  `Journal`, `Notes/UX`, `Personal & Identity`, `Pitches`, `References`,
  `System & Maintenance`, plus `Welcome.md`. Three one-page synthetic PDFs sit
  at the vault root, as in the reference: `JUNK_skeuomorphism-2018.pdf`,
  `REF_color-theory-fundamentals.pdf`, and `REF_ia-principles.pdf`.
- `index/active-projects.md` and `Pitches/Local LLMs make note-taking private
  again.md` are the two notes open in the reference. Their text matches it.
- Note titles come from file names, as in Obsidian with inline titles on.
  Notes only carry an `# H1` where it differs from the file name: the `index`
  dashboards, whose display titles are spaced out (see `active-projects`).
- `Assets/margen-diagram.png` is a generated 320x180 placeholder, embedded by
  the kitchen sink note. `Assets` holds only attachments.
- `System & Maintenance/Markdown kitchen sink.md` exercises the harder
  Markdown: three level lists, a heading link, an aliased link, a footnote,
  inline and block math, a collapsible callout, and an image embed.
- The `categories` property of the pitch notes is `[[Pitches]]`, which resolves
  to `References/Pitches.md`, the category note. `References` is collapsed in
  the reference, so the visible tree does not change.

Do not load this vault as a user vault in a release build.
