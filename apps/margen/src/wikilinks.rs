//! Wikilink navigation in the reading view: resolution against the index, the hover preview, and
//! the offer to create a note a link points at.
//!
//! Clicking a link goes through [`activate`]. Hover and `Shift+Enter` on a focused link open a
//! preview built from the indexed source, so showing it never reads the disk.

use core_index::Index;
use core_vault::{LocalFs, Storage, VaultError, VaultPath};
use rune::{Align, Color, El, Shadow, Side, Tx, col, el, row, text};

use crate::theme::{self, Theme};
use crate::vault::block_on;
use crate::{OpenKind, State};

/// How many non-empty lines of the target the preview shows.
const PREVIEW_LINES: usize = 5;
/// Longest preview line, in characters; longer lines are cut with an ellipsis.
const PREVIEW_LINE_CHARS: usize = 120;
const PREVIEW_WIDTH: f32 = 340.0;

/// Whether the heading part of a link names a heading of the note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The link has no heading part.
    None,
    Found,
    Missing,
}

/// What a link target points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Note { path: String, anchor: Anchor },
    Missing,
}

/// Resolves `target` as written in the note `source`, then checks `heading` against that note's
/// headings. An empty target is the source note itself.
pub fn resolve(index: &Index, source: &str, target: &str, heading: Option<&str>) -> Resolution {
    let Ok(source) = VaultPath::new(source) else {
        return Resolution::Missing;
    };
    let path = if target.is_empty() {
        source
    } else {
        match index.resolve(&source, target) {
            Some(path) => path.clone(),
            None => return Resolution::Missing,
        }
    };
    let anchor = match heading.map(str::trim).filter(|heading| !heading.is_empty()) {
        None => Anchor::None,
        Some(heading) => {
            let found = index.note(&path).is_some_and(|note| {
                note.headings.iter().any(|candidate| {
                    candidate.id.eq_ignore_ascii_case(heading)
                        || candidate.text.eq_ignore_ascii_case(heading)
                })
            });
            if found {
                Anchor::Found
            } else {
                Anchor::Missing
            }
        }
    };
    Resolution::Note {
        path: path.as_str().to_owned(),
        anchor,
    }
}

/// The note path a link to a missing `target` would create: the target is a path from the vault
/// root, with `.md` added unless it already ends in it.
pub fn creation_path(target: &str) -> Result<VaultPath, VaultError> {
    let target = target.trim().trim_start_matches("./");
    let has_extension = target.len() >= 3 && target[target.len() - 3..].eq_ignore_ascii_case(".md");
    if has_extension {
        VaultPath::new(target)
    } else {
        VaultPath::new(&format!("{target}.md"))
    }
}

/// The first lines of a note, without its frontmatter, for the hover preview.
pub fn first_lines(source: &str) -> Vec<String> {
    let body = strip_frontmatter(source);
    body.lines()
        .map(|line| line.trim_start_matches('#').trim())
        .filter(|line| !line.is_empty())
        .take(PREVIEW_LINES)
        .map(|line| {
            if line.chars().count() > PREVIEW_LINE_CHARS {
                let cut: String = line.chars().take(PREVIEW_LINE_CHARS).collect();
                format!("{cut}...")
            } else {
                line.to_owned()
            }
        })
        .collect()
}

fn strip_frontmatter(source: &str) -> &str {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let Some(rest) = source
        .strip_prefix("---\n")
        .or_else(|| source.strip_prefix("---\r\n"))
    else {
        return source;
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if line.trim_end() == "---" {
            return &rest[offset..];
        }
    }
    source
}

/// The popover under a hovered or focused link.
pub struct Preview {
    pub id: String,
    /// The link's first drawn line box, `[x, y, w, h]` in window points.
    pub rect: [f32; 4],
    pub title: String,
    /// `None` for a link to a note that does not exist.
    pub lines: Option<Vec<String>>,
    /// The link names a heading the note does not have.
    pub heading_missing: bool,
}

/// Wikilink UI state, kept on [`State`].
#[derive(Default)]
pub struct Links {
    pub preview: Option<Preview>,
    /// The target, as written, the user was offered to create.
    pub create: Option<String>,
}

/// The pieces of a link id: kind, pane, target and heading.
fn parse_id(id: &str) -> Option<(&str, usize, &str, Option<&str>)> {
    let mut parts = id.splitn(4, ':');
    let kind = parts.next()?;
    let pane = parts.next()?.parse().ok()?;
    let _occurrence = parts.next()?;
    let rest = parts.next()?;
    let (target, heading) = rest
        .split_once('\u{1f}')
        .map_or((rest, None), |(target, heading)| (target, Some(heading)));
    Some((kind, pane, target, heading))
}

impl State {
    /// Builds the preview for a wikilink id, or `None` for any other link.
    fn preview_for(&self, id: &str, rect: [f32; 4]) -> Option<Preview> {
        let (kind, pane, target, heading) = parse_id(id)?;
        if kind != "vault" || target.is_empty() {
            return None;
        }
        let source = self.pane_note(pane)?.path.clone();
        match resolve(&self.index, &source, target, heading) {
            Resolution::Missing => Some(Preview {
                id: id.to_owned(),
                rect,
                title: target.to_owned(),
                lines: None,
                heading_missing: false,
            }),
            Resolution::Note { path, anchor } => {
                let note = self.index.note(&VaultPath::new(&path).ok()?)?;
                Some(Preview {
                    id: id.to_owned(),
                    rect,
                    title: note.title.clone(),
                    lines: Some(first_lines(note.source())),
                    heading_missing: anchor == Anchor::Missing,
                })
            }
        }
    }

    /// The pointer entered or left a link of `pane`'s note.
    pub fn link_hover(&mut self, id: Option<&str>, rect: Option<[f32; 4]>, tx: &Tx) {
        self.wikilinks.preview = match (id, rect) {
            (Some(id), Some(rect)) if !tx.pressing() => self.preview_for(id, rect),
            _ => None,
        };
    }

    /// Reports a link heading the note does not have and lands at the top of the note.
    pub(crate) fn heading_not_found(&mut self, pane: usize, heading: &str, tx: &mut Tx) {
        if heading.trim().is_empty() {
            return;
        }
        let note = self
            .pane_note(pane)
            .map(|note| crate::vault::note_title(&note.path))
            .unwrap_or_default();
        self.show_notice(format!("Heading \"{heading}\" was not found in {note}"));
        tx.scroll_to_instant(crate::pane_viewport(pane), 0.0, 0.0);
    }

    /// Opens a clicked wikilink. Ctrl or Cmd opens a new tab and Ctrl+Alt a new split pane; a
    /// link to a missing note offers to create it.
    pub fn activate_wikilink(
        &mut self,
        pane: usize,
        target: &str,
        heading: Option<&str>,
        tx: &mut Tx,
    ) {
        self.wikilinks.preview = None;
        if pane >= self.panes.len() {
            return;
        }
        let Some(source) = self.pane_note(pane).map(|note| note.path.clone()) else {
            return;
        };
        let mods = tx.mods();
        let new_tab = mods.cmd || mods.ctrl;
        match resolve(&self.index, &source, target, heading) {
            Resolution::Missing => self.wikilinks.create = Some(target.to_owned()),
            Resolution::Note { path, .. } if new_tab && mods.alt => {
                self.split_pane(pane, None, tx);
                let at = self.active_pane;
                self.navigate(at, &path, heading, OpenKind::Replace, tx, None);
            }
            Resolution::Note { .. } => self.open_wikilink(pane, target, heading, tx, new_tab),
        }
    }

    /// Creates the note a missing link points at, indexes it and opens it in the active pane.
    pub fn create_linked_note(&mut self, tx: &mut Tx) {
        let Some(target) = self.wikilinks.create.take() else {
            return;
        };
        let path = match creation_path(&target) {
            Ok(path) => path,
            Err(error) => {
                self.show_notice(format!("Could not create {target}: {error}"));
                return;
            }
        };
        // Headless runs and tests render a vault without writing to it.
        if !self.persist {
            self.show_notice("Notes are not created in a read-only run".to_owned());
            return;
        }
        let created = LocalFs::open(&self.root)
            .map_err(|error| error.to_string())
            .and_then(|fs| match block_on(fs.create_new(&path, b"")) {
                // Another writer made it first: opening it is what the user wanted.
                Ok(()) | Err(VaultError::AlreadyExists { .. }) => Ok(()),
                Err(error) => Err(error.to_string()),
            });
        if let Err(error) = created {
            self.show_notice(format!("Could not create {target}: {error}"));
            return;
        }
        if !self.index.contains(&path) {
            self.index.upsert(path.clone(), "");
            self.revision += 1;
        }
        let pane = self.active_pane;
        self.navigate(pane, path.as_str(), None, OpenKind::Replace, tx, None);
    }
}

/// `Escape` dismisses the preview; `Shift+Enter` on a focused wikilink shows it.
pub fn on_key(state: &mut State, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if state.wikilinks.create.is_some() {
        return false;
    }
    if event.key == rune::Key::Escape && state.wikilinks.preview.is_some() {
        state.wikilinks.preview = None;
        return true;
    }
    let mods = event.mods;
    let plain_shift = mods.shift && !mods.cmd && !mods.ctrl && !mods.alt && !mods.logo;
    if event.key != rune::Key::Enter || !plain_shift {
        return false;
    }
    let Some(id) = tx.focused().map(str::to_owned) else {
        return false;
    };
    if state.preview_for(&id, [0.0; 4]).is_none() {
        return false;
    }
    // Link ids are not element keys, so the layout cannot name the link's own box. Anchor to
    // the link's rect when Rune reports one, else to the top of the pane's note.
    if let Some(rect) = tx.link_rect() {
        state.wikilinks.preview = state.preview_for(&id, rect);
        return true;
    }
    let Some((_, pane, _, _)) = parse_id(&id) else {
        return false;
    };
    tx.read_layout(
        crate::pane_key(pane, "note-content"),
        move |state: &mut State, rect, _| {
            if let Some([x, y, w, _]) = rect {
                state.wikilinks.preview = state.preview_for(&id, [x, y, w, 24.0]);
            }
        },
    );
    true
}

/// The layer above the shell: the hover preview and the create prompt.
pub fn overlay(theme: &Theme, state: &State) -> Option<El> {
    let mut layer = None::<El>;
    if let Some(preview) = &state.wikilinks.preview {
        layer = Some(preview_view(theme, preview));
    }
    if let Some(target) = &state.wikilinks.create {
        layer = Some(create_view(theme, target));
    }
    layer
}

fn preview_view(theme: &Theme, preview: &Preview) -> El {
    let [x, y, w, h] = preview.rect;
    let mut body = col().w(PREVIEW_WIDTH).px(12.0).py(10.0).gap(4.0).child(
        text(preview.title.clone())
            .font(theme.ui(600.0))
            .color(theme.text_normal)
            .w_full()
            .truncate(),
    );
    match &preview.lines {
        None => {
            body = body.child(
                text("Note not found. Click the link to create it.")
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .w_full()
                    .wrap(),
            );
        }
        Some(lines) => {
            if preview.heading_missing {
                body = body.child(
                    text("Heading not found; the link opens the top of the note.")
                        .font(theme.ui(400.0))
                        .color(theme.warning)
                        .w_full()
                        .wrap(),
                );
            }
            if lines.is_empty() {
                body = body.child(
                    text("Empty note")
                        .font(theme.ui(400.0))
                        .color(theme.text_faint),
                );
            }
            for line in lines {
                body = body.child(
                    text(line.clone())
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .w_full()
                        .wrap(),
                );
            }
        }
    }
    let card = body
        .key("wikilink-preview")
        .role("tooltip")
        .label(format!("Preview of {}", preview.title))
        .fill(theme.bg_secondary)
        .border(1.0, theme.modal_border)
        .radius(6.0)
        .box_shadow(Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: Color::BLACK.alpha(0.4),
            inset: false,
        })
        .hover_passes_below()
        .anchored_fit("wikilink-preview-anchor", Side::Bottom, Align::Start, 6.0);
    el().key("wikilink-preview-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("wikilink-preview-anchor")
                .absolute(x, y)
                .size(w, h)
                .a11y_hidden(),
        )
        .child(card)
}

fn create_view(theme: &Theme, target: &str) -> El {
    let confirm = dialog_button(theme, "wikilink-create-confirm", "Create")
        .default_button()
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.create_linked_note(tx));
    let cancel = dialog_button(theme, "wikilink-create-cancel", "Cancel")
        .on_press(|state: &mut State| state.wikilinks.create = None);
    let panel = col()
        .key("wikilink-create")
        .role("dialog")
        .label("Create note")
        .modal(true, |state: &mut State| state.wikilinks.create = None)
        .w(420.0)
        .padding(16.0)
        .gap(12.0)
        .radius(theme::PALETTE_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .child(
            text(format!("\"{target}\" does not exist."))
                .font(theme.ui(600.0))
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        )
        .child(
            text("Create it as an empty note?")
                .font(theme.ui(400.0))
                .color(theme.text_muted),
        )
        .child(
            row()
                .gap(8.0)
                .justify_end()
                .w_full()
                .child(cancel)
                .child(confirm),
        );
    col()
        .key("wikilink-create-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(theme.scrim())
        .items_center()
        .pt(theme::PALETTE_TOP)
        .child(panel)
}

fn dialog_button(theme: &Theme, key: &str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .px(14.0)
        .py(6.0)
        .radius(4.0)
        .fill(theme.item_active)
        .hover_fill(theme.item_hover)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(theme.text_normal),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        let mut index = Index::new();
        let notes = [
            ("Source.md", "# Source\n"),
            (
                "Pitches/Local LLMs.md",
                "---\naliases: [Local AI]\n---\n# Local LLMs\n\n## Latency\n\nText.\n",
            ),
            ("Folder/Nested/Deep note.md", "# Deep note\n"),
        ];
        for (path, source) in notes {
            index.upsert(VaultPath::new(path).unwrap(), source);
        }
        index
    }

    fn note(path: &str, anchor: Anchor) -> Resolution {
        Resolution::Note {
            path: path.to_owned(),
            anchor,
        }
    }

    #[test]
    fn resolves_a_stem_and_a_nested_note() {
        let index = index();
        assert_eq!(
            resolve(&index, "Source.md", "Local LLMs", None),
            note("Pitches/Local LLMs.md", Anchor::None)
        );
        assert_eq!(
            resolve(&index, "Source.md", "Deep note", None),
            note("Folder/Nested/Deep note.md", Anchor::None)
        );
        assert_eq!(
            resolve(&index, "Source.md", "Folder/Nested/Deep note", None),
            note("Folder/Nested/Deep note.md", Anchor::None)
        );
    }

    #[test]
    fn a_link_alias_is_display_text_and_does_not_change_the_target() {
        // `[[Local LLMs|Local AI]]` splits into target `Local LLMs` before it reaches `resolve`.
        // A frontmatter alias is not a file name, so it does not resolve as a target.
        let index = index();
        assert_eq!(
            resolve(&index, "Source.md", "Local LLMs", None),
            note("Pitches/Local LLMs.md", Anchor::None)
        );
        assert_eq!(
            resolve(&index, "Source.md", "Local AI", None),
            Resolution::Missing
        );
    }

    #[test]
    fn heading_anchors_are_checked_against_the_target_note() {
        let index = index();
        assert_eq!(
            resolve(&index, "Source.md", "Local LLMs", Some("Latency")),
            note("Pitches/Local LLMs.md", Anchor::Found)
        );
        assert_eq!(
            resolve(&index, "Source.md", "Local LLMs", Some("latency")),
            note("Pitches/Local LLMs.md", Anchor::Found)
        );
        assert_eq!(
            resolve(&index, "Source.md", "Local LLMs", Some("Nope")),
            note("Pitches/Local LLMs.md", Anchor::Missing)
        );
    }

    #[test]
    fn a_same_note_heading_link_resolves_against_the_source() {
        let index = index();
        assert_eq!(
            resolve(&index, "Pitches/Local LLMs.md", "", Some("Latency")),
            note("Pitches/Local LLMs.md", Anchor::Found)
        );
    }

    #[test]
    fn a_missing_note_does_not_resolve() {
        let index = index();
        assert_eq!(
            resolve(&index, "Source.md", "No such note", Some("Latency")),
            Resolution::Missing
        );
    }

    #[test]
    fn creation_paths_add_the_markdown_extension_once() {
        assert_eq!(creation_path("Idea").unwrap().as_str(), "Idea.md");
        assert_eq!(
            creation_path("Folder/Idea").unwrap().as_str(),
            "Folder/Idea.md"
        );
        assert_eq!(creation_path("Idea.md").unwrap().as_str(), "Idea.md");
        assert!(creation_path("../escape").is_err());
    }

    #[test]
    fn the_preview_skips_frontmatter_and_blank_lines() {
        let lines = first_lines("---\ntags: [a]\n---\n\n# Title\n\nFirst line.\n\nSecond.\n");
        assert_eq!(lines, ["Title", "First line.", "Second."]);
        assert_eq!(first_lines("---\nunclosed\n"), ["---", "unclosed"]);
    }
}

/// A note with a resolved, an unresolved and a missing-heading link, over a vault that holds the
/// notes the first two point at. Used by the `wikilinks` scene and the UI tests.
pub const DEMO_PATH: &str = "Demo.md";
pub const DEMO_SOURCE: &str = "# Demo\n\nSee [[Local LLMs make note-taking private again]], [[Ghost note]] and [[Local LLMs make note-taking private again#Nope|a bad heading]].\n";

pub fn scene(state: &mut State) {
    use crate::vault::LoadedNote;
    let notes = [(DEMO_PATH, DEMO_SOURCE)];
    for (path, source) in notes {
        state
            .index
            .upsert(VaultPath::new(path).expect("valid path"), source);
    }
    state.panes[0].tabs[0].note = Some(LoadedNote {
        path: DEMO_PATH.to_owned(),
        source: DEMO_SOURCE.to_owned(),
        document: core_markdown::parse(DEMO_SOURCE),
    });
    state.panes[0].tabs[0].editor.mode = crate::editor_view::Mode::Reading;
    state.expanded.clear();
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn demo() -> Runtime<State> {
        let mut state = State::open(
            vec![
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/sample-vault"),
            ],
            true,
        );
        scene(&mut state);
        let mut rt = Runtime::new(state, crate::view, (1200.0, 700.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.frame(0.0);
        rt
    }

    fn link(target: &str, heading: Option<&str>, occurrence: usize) -> String {
        match heading {
            Some(heading) => format!("vault:0:{occurrence}:{target}\u{1f}{heading}"),
            None => format!("vault:0:{occurrence}:{target}"),
        }
    }

    #[test]
    fn hovering_a_link_shows_the_target_preview_and_escape_dismisses_it() {
        let mut rt = demo();
        let (x, y) = rt
            .find(&link("Local LLMs make note-taking private again", None, 0))
            .expect("link");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert!(rt.find("wikilink-preview").is_some());
        let preview = rt.state.wikilinks.preview.as_ref().unwrap();
        assert!(
            preview
                .lines
                .as_ref()
                .unwrap()
                .iter()
                .any(|line| line.starts_with("For three years"))
        );
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(rt.find("wikilink-preview").is_none());
    }

    #[test]
    fn shift_enter_on_a_focused_link_opens_the_preview() {
        let mut rt = demo();
        let id = link("Local LLMs make note-taking private again", None, 0);
        rt.update(|_, tx| tx.focus(id.clone(), true));
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        });
        rt.frame(0.0);
        rt.frame(0.0);
        assert!(rt.find("wikilink-preview").is_some());
    }

    #[test]
    fn clicking_an_unresolved_link_offers_to_create_without_opening_anything() {
        let mut rt = demo();
        let (x, y) = rt.find(&link("Ghost note", None, 1)).expect("link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.wikilinks.create.as_deref(), Some("Ghost note"));
        assert!(rt.find("wikilink-create").is_some());
        assert_eq!(rt.state.active_path(), Some(DEMO_PATH));
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(rt.find("wikilink-create").is_none());
    }

    #[test]
    fn a_missing_heading_opens_the_note_with_a_notice() {
        let mut rt = demo();
        let (x, y) = rt
            .find(&link(
                "Local LLMs make note-taking private again",
                Some("Nope"),
                2,
            ))
            .expect("link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            rt.state.active_path(),
            Some("Pitches/Local LLMs make note-taking private again.md")
        );
        assert!(
            rt.state
                .notice
                .as_deref()
                .is_some_and(|n| n.contains("Nope"))
        );
        assert!(rt.find("note-notice").is_some());
    }
}
