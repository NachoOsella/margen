# Margen

Margen is a desktop app built with Rust and Rune for writing Markdown notes, syncing them to a private GitHub repository, and reviewing them with flashcards. Notes live in a regular folder. You can open them in Obsidian or any text editor without importing or converting them.

The desktop app is designed to work offline. Margen Web will run the same app in WebAssembly so you can read, search, and review notes on your phone. GitHub Pages will host the app, not your notes.

## Status

The project is in the documentation phase. There is no application code, installer, or web release yet. The first milestone is a prototype that can edit a long note with a live preview and sync it to a private test repository.

This public repository contains the project. Each user will sync their notes to a separate private repository.

## Documentation

- [Product requirements document](docs/prd.md)
- [Product and roadmap](docs/product.md)
- [Architecture and development](docs/architecture.md)
- [GitHub sync](docs/sync.md)
- [Study mode](docs/study.md)
- [Margen Web](docs/web.md)
- [Agent instructions](AGENTS.md) and [Rune skill for Margen](.agents/skills/margen-rune/SKILL.md)
