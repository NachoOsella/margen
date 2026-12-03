//! Wikilink navigation in the reading view: resolution against the index, the hover preview, and
//! the offer to create a note a link points at.
//!
//! Clicking a link goes through [`activate`]. Hover and `Shift+Enter` on a focused link open a
//! preview built from the indexed source, so showing it never reads the disk.

use core_index::Index;
use core_vault::{LocalFs, Storage, VaultError, VaultPath};
use rune::{Align, El, ScrollSpec, Side, Tx, col, el, row, text};

use crate::theme::{self, Theme};
use crate::vault::block_on;
use crate::widgets::Tier;
use crate::{OpenKind, State};

/// Widest the preview card gets, in points.
const PREVIEW_WIDTH: f32 = 460.0;
/// Tallest the preview body gets before it scrolls, in points.
const PREVIEW_MAX_HEIGHT: f32 = 480.0;
const PREVIEW_MIN_HEIGHT: f32 = 240.0;

/// The card's width: its full width, or what a small window leaves inside a 16-point margin.
fn preview_width(state: &State) -> f32 {
    if state.window_width > 0.0 {
        (state.window_width - 32.0).min(PREVIEW_WIDTH)
    } else {
        PREVIEW_WIDTH
    }
}

/// The body's tallest: most of a short window, up to [`PREVIEW_MAX_HEIGHT`].
fn preview_max_height(state: &State) -> f32 {
    let height = state.window_height();
    if height > 0.0 {
        (height * 0.62).clamp(PREVIEW_MIN_HEIGHT, PREVIEW_MAX_HEIGHT)
    } else {
        PREVIEW_MAX_HEIGHT
    }
}
/// Points between the card and the link it belongs to.
const PREVIEW_GAP: f32 = 6.0;
/// How long a preview outlives the pointer leaving its link, so the pointer can reach the card.
const PREVIEW_GRACE: f64 = 0.18;
const PREVIEW_RADIUS: f32 = 10.0;
const PREVIEW_PAD_X: f32 = 16.0;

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

/// The popover under a hovered or focused link: the target note rendered as Markdown, in a
/// card the pointer can enter and scroll.
pub struct Preview {
    pub id: String,
    /// The link's first drawn line box, `[x, y, w, h]` in window points.
    pub rect: [f32; 4],
    pub title: String,
    /// The target note, or `None` for a link to a note that does not exist.
    pub note: Option<PreviewNote>,
    /// The link names a heading the note does not have.
    pub heading_missing: bool,
}

/// The parsed target of a preview, kept so hovering does not parse it again per frame.
pub struct PreviewNote {
    pub path: String,
    pub source: String,
    pub document: core_markdown::Document,
}

/// Wikilink UI state, kept on [`State`].
#[derive(Default)]
pub struct Links {
    pub preview: Option<Preview>,
    /// The target, as written, the user was offered to create.
    pub create: Option<String>,
    /// When the pointer left a link and the preview should close, unless the pointer reaches
    /// the card first. Crossing the gap between link and card is one frame of no hover.
    dismiss_at: Option<f64>,
    /// Whether the pointer is over the preview card itself.
    over_preview: bool,
}

impl Links {
    fn close(&mut self) {
        self.preview = None;
        self.dismiss_at = None;
        self.over_preview = false;
    }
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
                note: None,
                heading_missing: false,
            }),
            Resolution::Note { path, anchor } => {
                let note = self.index.note(&VaultPath::new(&path).ok()?)?;
                let source = note.source().to_owned();
                Some(Preview {
                    id: id.to_owned(),
                    rect,
                    title: note.title.clone(),
                    note: Some(PreviewNote {
                        document: core_markdown::parse(&source),
                        path,
                        source,
                    }),
                    heading_missing: anchor == Anchor::Missing,
                })
            }
        }
    }

    /// The pointer entered or left a link of `pane`'s note. Leaving schedules the close so the
    /// pointer has time to travel the gap into the card.
    pub fn link_hover(&mut self, id: Option<&str>, rect: Option<[f32; 4]>, tx: &mut Tx) {
        let now = tx.clock();
        match (id, rect) {
            (Some(id), Some(rect)) if !tx.pressing() => {
                self.wikilinks.preview = self.preview_for(id, rect);
                self.wikilinks.dismiss_at = None;
                self.wikilinks.over_preview = false;
            }
            _ => {
                if self.wikilinks.preview.is_none() {
                    return;
                }
                if tx.pressing() {
                    self.wikilinks.close();
                } else {
                    let due = *self.wikilinks.dismiss_at.get_or_insert(now + PREVIEW_GRACE);
                    tx.wake_at(due);
                }
            }
        }
    }

    /// The pointer entered or left the preview card. Entering keeps the preview open across
    /// the gap from its link; leaving schedules the same grace before it closes.
    pub fn preview_hover(&mut self, over: bool, now: f64, tx: &mut Tx) {
        self.wikilinks.over_preview = over;
        if over {
            self.wikilinks.dismiss_at = None;
            return;
        }
        if self.wikilinks.preview.is_none() {
            return;
        }
        let due = *self.wikilinks.dismiss_at.get_or_insert(now + PREVIEW_GRACE);
        tx.wake_at(due);
    }

    /// Closes a preview the pointer left once its grace has run out.
    pub fn poll_preview(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(due) = self.wikilinks.dismiss_at else {
            return false;
        };
        if self.wikilinks.over_preview || self.wikilinks.preview.is_none() {
            self.wikilinks.dismiss_at = None;
            return false;
        }
        if now < due {
            tx.wake_at(due);
            return false;
        }
        self.wikilinks.close();
        true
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
        self.show_notice(match crate::i18n::active() {
            crate::i18n::Lang::Es => format!("No se encontró el encabezado «{heading}» en {note}"),
            crate::i18n::Lang::En => format!("Heading \"{heading}\" was not found in {note}"),
        });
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
        self.wikilinks.close();
        if pane >= self.panes.len() {
            return;
        }
        let Some(source) = self.pane_note(pane).map(|note| note.path.clone()) else {
            return;
        };
        let mods = tx.mods();
        let new_tab = mods.cmd || mods.ctrl;
        // A wikilink to a PDF names an attachment, not a note in the index: it opens the viewer
        // instead of offering to create a note with that name.
        if !target.is_empty()
            && let Some(path) = self.resolve_link(&source, target)
            && crate::pdf::is_pdf(&path)
        {
            let page = crate::pdf::page_of(heading);
            self.open_pdf(pane, &path, page, tx, new_tab);
            return;
        }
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
            self.index_upsert(path.clone(), "");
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
        state.wikilinks.close();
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
        state.wikilinks.dismiss_at = None;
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
                state.wikilinks.dismiss_at = None;
            }
        },
    );
    true
}

/// The layer above the shell: the hover preview and the create prompt.
pub fn overlay(theme: &Theme, state: &State) -> Option<El> {
    let mut layer = None::<El>;
    if let Some(preview) = &state.wikilinks.preview {
        layer = Some(preview_view(theme, state, preview));
    }
    if let Some(target) = &state.wikilinks.create {
        layer = Some(create_view(theme, state, target));
    }
    layer
}

fn preview_view(theme: &Theme, state: &State, preview: &Preview) -> El {
    let [x, y, w, h] = preview.rect;
    let mut content = col()
        .key("wikilink-preview-content")
        .w_full()
        .px(PREVIEW_PAD_X)
        .pt(12.0)
        .pb(14.0)
        .gap(10.0);
    match &preview.note {
        None => {
            content = content.child(
                text(crate::notes_ops::localized(
                    "Note not found. Click the link to create it.",
                    "No se encontró la nota. Haz clic en el enlace para crearla.",
                ))
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
            );
        }
        Some(note) => {
            if preview.heading_missing {
                content = content.child(
                    text("Heading not found; the link opens the top of the note.")
                        .font(theme.ui(400.0))
                        .color(theme.warning)
                        .w_full()
                        .wrap(),
                );
            }
            content = content.child(crate::reading::preview_body(
                theme,
                state,
                &note.path,
                &note.source,
                &note.document,
            ));
        }
    }
    let body_key = format!("wikilink-preview-body:{}", preview.id);
    let body = col()
        .key(body_key.clone())
        .w_full()
        .min_h(0.0)
        .max_h(preview_max_height(state))
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(18.0)
        .child(content);
    let header = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .px(PREVIEW_PAD_X)
        .pt(12.0)
        .pb(10.0)
        .child(
            text(preview.title.clone())
                .font(theme.ui(600.0))
                .color(theme.text_normal)
                .w_full()
                .truncate(),
        );
    let card = col()
        .key("wikilink-preview")
        .role("tooltip")
        .label(match crate::i18n::active() {
            crate::i18n::Lang::Es => format!("Vista previa de {}", preview.title),
            crate::i18n::Lang::En => format!("Preview of {}", preview.title),
        })
        .w(preview_width(state))
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(PREVIEW_RADIUS)
        .clip_rounded(PREVIEW_RADIUS)
        .box_shadow(theme.menu_shadow())
        // The header is not a viewport, so a wheel there turns the body instead of the note.
        .wheel_scrolls(body_key)
        .on_hover_change(|state: &mut State, over: bool, tx: &mut Tx| {
            let now = tx.clock();
            state.preview_hover(over, now, tx);
        })
        .child(header)
        .child(el().w_full().h(1.0).fill(theme.border))
        .child(body)
        .anchored_fit(
            "wikilink-preview-anchor",
            Side::Bottom,
            Align::Start,
            PREVIEW_GAP,
        );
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

fn create_view(theme: &Theme, state: &State, target: &str) -> El {
    let confirm = crate::widgets::button(
        theme,
        "wikilink-create-confirm",
        crate::notes_ops::localized("Create", "Crear"),
        Tier::Primary,
    )
    .default_button()
    .on_press_tx(|state: &mut State, tx: &mut Tx| state.create_linked_note(tx));
    let cancel = dialog_button(
        theme,
        "wikilink-create-cancel",
        crate::i18n::t(crate::i18n::Msg::Cancel),
    )
    .on_press(|state: &mut State| state.wikilinks.create = None);
    let panel = col()
        .key("wikilink-create")
        .role("dialog")
        .label(crate::notes_ops::localized("Create note", "Crear nota"))
        .modal(true, |state: &mut State| state.wikilinks.create = None)
        .w(420.0)
        .padding(16.0)
        .gap(12.0)
        .radius(theme::PALETTE_RADIUS)
        .fill(theme.bg_primary)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(
            text(match crate::i18n::active() {
                crate::i18n::Lang::Es => format!("«{target}» no existe."),
                crate::i18n::Lang::En => format!("\"{target}\" does not exist."),
            })
            .font(theme.ui(600.0))
            .color(theme.text_normal)
            .w_full()
            .wrap(),
        )
        .child(
            text(crate::notes_ops::localized(
                "Create it as an empty note?",
                "¿Crearla como una nota vacía?",
            ))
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
        .pt(theme::palette_top(state.window_height()))
        .child(panel)
}

fn dialog_button(theme: &Theme, key: &str, label: &str) -> El {
    crate::widgets::button(theme, key, label, crate::widgets::Tier::Secondary)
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
    fn the_preview_parses_frontmatter_out_of_the_body() {
        let document =
            core_markdown::parse("---\ntags: [a]\n---\n\n# Title\n\nFirst line.\n\nSecond.\n");
        assert_eq!(document.properties.len(), 1);
        let text = core_markdown::inlines_text(match &document.blocks[2].kind {
            core_markdown::BlockKind::Paragraph(inlines) => inlines,
            other => panic!("a paragraph follows the heading, got {other:?}"),
        });
        assert_eq!(text, "Second.");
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
        state.index_upsert(VaultPath::new(path).expect("valid path"), source);
    }
    state.panes[0].tabs[0].note = Some(LoadedNote {
        path: DEMO_PATH.to_owned(),
        source: DEMO_SOURCE.to_owned(),
        document: core_markdown::parse(DEMO_SOURCE),
    });
    state.panes[0].tabs[0].editor.mode = crate::editor_view::Mode::Reading;
    state.expanded.clear();
}

/// `--scene wikilinks-preview`: the demo note with a resolved link's preview open, for
/// inspecting the card without moving the pointer.
pub fn preview_scene(state: &mut State) {
    scene(state);
    let id = "vault:0:0:Local LLMs make note-taking private again";
    state.wikilinks.preview = state.preview_for(id, [360.0, 132.0, 260.0, 22.0]);
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn demo() -> Runtime<State> {
        let mut state = State::open(vec![crate::fixture::root()], true);
        scene(&mut state);
        let mut rt = Runtime::new(state, crate::view, (1200.0, 700.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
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
        let note = preview.note.as_ref().expect("the target note");
        let prose = note
            .document
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                core_markdown::BlockKind::Paragraph(inlines) => {
                    Some(core_markdown::inlines_text(inlines))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            prose.contains("For three years"),
            "the preview parses the target note's Markdown"
        );
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(rt.find("wikilink-preview").is_none());
    }

    #[test]
    fn the_preview_holds_while_the_pointer_is_over_it_and_closes_after_it_leaves() {
        let mut rt = demo();
        let (x, y) = rt
            .find(&link("Local LLMs make note-taking private again", None, 0))
            .expect("link");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        let card = rt.presented("wikilink-preview").expect("preview card").0;
        rt.pointer_move(card[0] + card[2] / 2.0, card[1] + 18.0);
        rt.frame(0.0);
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.state.wikilinks.preview.is_some(),
            "the card outlives the pointer leaving its link"
        );
        rt.pointer_move(20.0, 20.0);
        rt.frame(0.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.state.wikilinks.preview.is_none(),
            "the card closes once its grace runs out"
        );
        assert!(rt.find("wikilink-preview").is_none());
    }

    #[test]
    fn the_wheel_over_the_preview_scrolls_the_note_inside_it() {
        let mut rt = demo();
        let id = link("Local LLMs make note-taking private again", None, 0);
        let (x, y) = rt.find(&id).expect("link");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        let card = rt.presented("wikilink-preview").expect("preview card").0;
        let body = rt
            .presented(&format!("wikilink-preview-body:{id}"))
            .expect("preview body")
            .0;
        let content = rt
            .presented("wikilink-preview-content")
            .expect("preview content")
            .0;
        assert!(
            body[3] <= preview_max_height(&rt.state) + 0.5,
            "the preview body is bounded: {body:?}"
        );
        assert!(
            content[3] > body[3],
            "a long note overflows the preview body"
        );
        let note = crate::pane_key(0, "note-content");
        let before = rt.presented(&note).expect("note content").0;
        let (cx, cy) = (card[0] + card[2] / 2.0, body[1] + body[3] / 2.0);
        rt.pointer_move(cx, cy);
        rt.frame(0.0);
        rt.wheel(cx, cy, -160.0);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let after = rt
            .presented("wikilink-preview-content")
            .expect("preview content")
            .0;
        assert!(
            after[1] < content[1] - 40.0,
            "the wheel scrolls the preview: {} -> {}",
            content[1],
            after[1]
        );
        assert_eq!(
            rt.presented(&note).expect("note content").0[1],
            before[1],
            "the note behind the preview stays put"
        );
        // A wheel over the header, which is not a viewport, still scrolls the preview body.
        rt.wheel(cx, card[1] + 12.0, -120.0);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let header_wheel = rt
            .presented("wikilink-preview-content")
            .expect("preview content")
            .0;
        assert!(
            header_wheel[1] < after[1] - 20.0,
            "the wheel over the header scrolls the preview too: {} -> {}",
            after[1],
            header_wheel[1]
        );
        assert_eq!(
            rt.presented(&note).expect("note content").0[1],
            before[1],
            "the note behind the header stays put"
        );
    }

    #[test]
    fn the_preview_draws_the_callout_blocks_of_the_target_note() {
        let mut rt = demo();
        let id = link("Affordances tell users what is possible", None, 0);
        rt.update(|state, _| {
            state.wikilinks.preview = state.preview_for(&id, [300.0, 200.0, 220.0, 20.0]);
        });
        rt.frame(0.0);
        let start = rt
            .state
            .wikilinks
            .preview
            .as_ref()
            .and_then(|preview| preview.note.as_ref())
            .and_then(|note| {
                note.document
                    .blocks
                    .iter()
                    .find_map(|block| match &block.kind {
                        core_markdown::BlockKind::Callout(_) => Some(block.span.start),
                        _ => None,
                    })
            })
            .expect("the note has a callout");
        let key = format!("pane:{}:callout-{start}", crate::reading::PREVIEW_PANE);
        assert!(
            rt.find(&key).is_some(),
            "the preview renders the callout card, not its source"
        );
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
