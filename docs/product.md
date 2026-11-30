# Product and roadmap

Margen is for students who use the same notes for classes, work, and exams and switch between devices. A vault is a folder of Markdown files that Margen and other editors can open. The [PRD](prd.md) has the full feature list and its priorities.

## Scope

- **Notes.** Open a vault, write in Markdown, follow wikilinks and backlinks, search, and open today's note from the keyboard. Configure themes, fonts, and shortcuts without plugins.
- **Sync.** Use the desktop app offline and sync to a private repository when the network returns. No Git installation or terminal required.
- **Study.** Write flashcards in existing notes, review them with FSRS, and plan reviews leading up to an exam.
- **Web.** Prioritize reading, search, and review on phones. Editing is planned, but the first version will not optimize it for touch keyboards.

Native mobile apps, real-time collaboration, Obsidian plugin compatibility, and note publishing are outside v1. Margen does not require its own account or server and has no telemetry by default.

## Phases and exit criteria

| Phase | Deliverable | Exit criterion |
| --- | --- | --- |
| 0. Prototype | Rune window, basic Markdown live preview with Parley, and one commit via the Git Data API. | Write a long note without noticeable lag and see it in the private test repository. |
| 1. Notes MVP | Vault, file explorer, editor, wikilinks, backlinks, tags, search, quick switcher, command palette, tabs, daily notes, themes, shortcuts, and automatic sync. CI builds the core for wasm. | Use Margen as the only notes app for two weeks. |
| 2. Study | Single-line, multiline, and cloze cards; FSRS, daily review, exams, and review sync. | Prepare for a real midterm using only Margen. |
| 3. Web | App on Pages with reading, search, review, and pairing by QR code or manual token entry. | Review on a phone and see the progress on desktop. |
| 4. v1.0 | P1 features such as graphs, properties, embeds, templates, formulas, attachments, trash, history, layouts, and study upgrades. | Cover everyday note-taking and ship installers for Linux, Windows, and macOS. |
| 5. Extras | P2 features such as canvas, queries, WASM plugins, optional AI, Mermaid, Vim mode, export, and a theme gallery. | Prioritize according to requests and actual use. |

Phase 1 covers the P0 notes and editor requirements. P0 flashcards are part of Phase 2, and the web app is Phase 3.

## Success measures

- Daily use: a full semester without relying on Obsidian and without losing notes to sync.
- Study: at least one review session per day during exam weeks and at least 85% observed retention.
- Adoption: five friends or classmates using Margen every week two months after v1.0.
- Performance, accessibility, and platforms: see [validation requirements](architecture.md#validation).
