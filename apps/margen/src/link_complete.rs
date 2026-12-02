//! Wikilink autocomplete: typing `[[` in the editor lists notes, and `[[Note#` lists headings.
//!
//! The popup holds no copy of the text. Whether it shows, and what it lists, is worked out from
//! the editor's own text and caret each time, so an edit, an undo or a caret move that leaves the
//! `[[...` span closes it without bookkeeping. The state only remembers which editor it follows,
//! the highlighted row, and a span the user dismissed with Escape.

use core_vault::VaultPath;
use rune::{Align, Color, El, Key, KeyEvent, Mods, Side, Tx, col, el, row, text};

use crate::commands::is_subsequence;
use crate::editor_view::Mode;
use crate::i18n::{Msg, t};
use crate::theme::{self, Theme};
use crate::vault;
use crate::{State, pane_key};

/// Most rows the popup lists.
const LIMIT: usize = 8;
const WIDTH: f32 = 320.0;

/// The `[[...` the caret is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    /// Byte offset just after `[[`.
    pub start: usize,
    /// The caret: the typed query is `start..end`.
    pub end: usize,
}

/// The open wikilink the caret at `caret` sits in, on its own line: after `[[`, before any `]]`,
/// `|` or `[` that would end or alter the target.
pub fn trigger(text: &str, caret: usize) -> Option<Trigger> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let line_start = text[..caret].rfind('\n').map_or(0, |index| index + 1);
    let line = &text[line_start..caret];
    let open = line.rfind("[[")?;
    let query = &line[open + 2..];
    if query.contains(']') || query.contains('|') || query.contains('[') {
        return None;
    }
    Some(Trigger {
        start: line_start + open + 2,
        end: caret,
    })
}

/// One row of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    /// The parent folder or the note a heading belongs to; muted.
    pub detail: String,
    /// What replaces the query between `[[` and `]]`.
    pub insert: String,
}

/// Autocomplete state, kept on [`State`].
#[derive(Default)]
pub struct Completion {
    /// The tab whose editor the popup follows.
    pub tab: Option<u64>,
    pub selected: usize,
    /// The `[[` start the user dismissed; it stays closed until the text changes.
    dismissed: Option<usize>,
}

impl State {
    /// The tab, pane and trigger the popup shows for, when it shows.
    fn completion(&self) -> Option<(usize, u64, Trigger)> {
        let id = self.link_complete.tab?;
        let (pane, index) = self.tab_position(id)?;
        let pane_state = &self.panes[pane];
        let tab = pane_state.tabs.get(index)?;
        if pane_state.active != index
            || tab.editor.mode != Mode::Live
            || tab.note.is_none()
            || !tab.editor.text.focused
        {
            return None;
        }
        let field = &tab.editor.text;
        if field.anchor != field.focus || field.is_composing() {
            return None;
        }
        let found = trigger(&field.text, field.focus)?;
        (self.link_complete.dismissed != Some(found.start)).then_some((pane, id, found))
    }

    /// The rows for the current trigger.
    fn completion_items(&self) -> Option<(usize, u64, Trigger, Vec<Item>)> {
        let (pane, id, found) = self.completion()?;
        let tab = self.tab_with_id(id)?;
        let source = tab.note.as_ref()?.path.clone();
        let query = &tab.editor.text.text[found.start..found.end];
        let items = match query.split_once('#') {
            Some((note, heading)) => self.heading_items(&source, tab.editor.body(), note, heading),
            None => self.note_items(&source, query),
        };
        Some((pane, id, found, items))
    }

    fn note_items(&self, source: &str, query: &str) -> Vec<Item> {
        let source_path = VaultPath::new(source).ok();
        self.quick_switch(query.trim(), LIMIT)
            .into_iter()
            .map(|found| {
                let path = found.path.as_str();
                // The shortest target that still resolves to this note: its title, unless
                // another note with that name wins, then its path without the extension.
                let unique = source_path.as_ref().is_some_and(|source| {
                    self.index().resolve(source, &found.title) == Some(&found.path)
                });
                let insert = if unique {
                    found.title.clone()
                } else {
                    path.strip_suffix(".md").unwrap_or(path).to_owned()
                };
                Item {
                    title: found.title,
                    detail: parent_folder(path),
                    insert,
                }
            })
            .collect()
    }

    fn heading_items(&self, source: &str, body: &str, note: &str, query: &str) -> Vec<Item> {
        let headings: Vec<String> = if note.trim().is_empty() {
            // The open note's own headings, from the editor so unsaved ones count.
            let document = core_markdown::parse(body);
            core_markdown::headings(&document)
                .into_iter()
                .map(|heading| heading.text())
                .collect()
        } else {
            let Some(path) = self.resolve_link(source, note.trim()) else {
                return Vec::new();
            };
            let Some(indexed) = VaultPath::new(&path)
                .ok()
                .and_then(|path| self.index().note(&path))
            else {
                return Vec::new();
            };
            indexed
                .headings
                .iter()
                .map(|heading| heading.text.clone())
                .collect()
        };
        let detail = if note.trim().is_empty() {
            vault::note_title(source)
        } else {
            note.trim().to_owned()
        };
        let query = query.trim();
        let mut matched: Vec<(bool, String)> = headings
            .into_iter()
            .filter(|heading| !heading.trim().is_empty() && is_subsequence(query, heading))
            .map(|heading| {
                let prefix = heading.to_lowercase().starts_with(&query.to_lowercase());
                (!prefix, heading)
            })
            .collect();
        // Prefix matches first, then document order.
        matched.sort_by_key(|(rank, _)| *rank);
        matched
            .into_iter()
            .take(LIMIT)
            .map(|(_, heading)| Item {
                insert: format!("{note}#{heading}"),
                title: heading,
                detail: detail.clone(),
            })
            .collect()
    }

    /// The editor of tab `id` changed or its caret moved: follow it. A text change forgets an
    /// Escape, so typing reopens the popup.
    pub(crate) fn link_complete_changed(&mut self, id: u64, edited: bool) {
        if self.link_complete.tab != Some(id) {
            self.link_complete.tab = Some(id);
            self.link_complete.selected = 0;
            self.link_complete.dismissed = None;
        }
        if edited {
            self.link_complete.selected = 0;
            self.link_complete.dismissed = None;
        }
    }

    /// The editor of tab `id` lost focus.
    pub(crate) fn link_complete_blur(&mut self, id: u64) {
        if self.link_complete.tab == Some(id) {
            self.link_complete.tab = None;
        }
    }

    /// Replaces the query with row `index`'s target and closes the link, reusing a `]]` that
    /// already follows the caret.
    fn accept_completion(&mut self, index: usize, tx: &mut Tx) -> bool {
        let Some((_, id, found, items)) = self.completion_items() else {
            return false;
        };
        let Some(item) = items.get(index) else {
            return false;
        };
        let Some(tab) = self.tab_with_id_mut(id) else {
            return false;
        };
        let closed = tab.editor.text.text[found.end..].starts_with("]]");
        let insert = if closed {
            item.insert.clone()
        } else {
            format!("{}]]", item.insert)
        };
        let caret = found.start + item.insert.len() + 2;
        tab.editor.text.undo_group(|text| {
            text.set_selection(found.start, found.end);
            text.insert(&insert);
            text.set_caret(caret);
        });
        self.link_complete.tab = None;
        self.editor_changed(id, tx);
        true
    }

    fn move_completion(&mut self, delta: isize) {
        let len = self
            .completion_items()
            .map_or(0, |(_, _, _, items)| items.len());
        if len == 0 {
            return;
        }
        let current = self.link_complete.selected.min(len - 1);
        self.link_complete.selected = (current as isize + delta).rem_euclid(len as isize) as usize;
    }
}

fn parent_folder(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(folder, _)| folder.to_owned())
        .unwrap_or_default()
}

/// Keys for the editor of tab `id` while the popup shows: arrows move, Enter and Tab accept,
/// Escape dismisses. Returns whether the key was taken.
pub fn input_key(state: &mut State, id: u64, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return false;
    }
    let Some((_, shown, found, items)) = state.completion_items() else {
        return false;
    };
    if shown != id {
        return false;
    }
    match event.key {
        Key::Escape => {
            state.link_complete.dismissed = Some(found.start);
            true
        }
        _ if items.is_empty() => false,
        Key::Down => {
            state.move_completion(1);
            true
        }
        Key::Up => {
            state.move_completion(-1);
            true
        }
        Key::Enter | Key::Tab => {
            let selected = state.link_complete.selected.min(items.len() - 1);
            state.accept_completion(selected, tx)
        }
        _ => false,
    }
}

/// The popup under the caret. `caret` is the focused editor's caret line in window points,
/// when Rune reports one; without it the popup sits under the editor's top.
pub fn overlay(
    theme: &Theme,
    state: &State,
    caret: impl Fn(&str) -> Option<[f32; 4]>,
) -> Option<El> {
    let (pane, _, _, items) = state.completion_items()?;
    if items.is_empty() {
        return None;
    }
    let selected = state.link_complete.selected.min(items.len() - 1);
    let mut list = col()
        .key("link-complete")
        .role("listbox")
        .label(t(Msg::LinkSuggestions))
        .w(WIDTH)
        .padding(4.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .preserve_focus_on_press(true);
    for (index, item) in items.into_iter().enumerate() {
        let active = index == selected;
        let mut content = col().w_full().min_w(0.0).child(
            text(item.title.clone())
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .w_full()
                .truncate(),
        );
        if !item.detail.is_empty() {
            content = content.child(
                text(item.detail.clone())
                    .font(theme::ui_small(400.0))
                    .color(theme.text_muted)
                    .w_full()
                    .truncate(),
            );
        }
        list = list.child(
            row()
                .key(format!("link-complete:{index}"))
                .role("option")
                .label(item.title)
                .focus_selected(active)
                .w_full()
                .px(8.0)
                .py(4.0)
                .radius(4.0)
                .fill(if active {
                    theme.accent_soft
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.item_hover)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    let _ = state.accept_completion(index, tx);
                })
                .child(content),
        );
    }
    let editor = pane_key(pane, "editor");
    let anchor = match caret(&editor) {
        Some([x, y, w, h]) => el()
            .key("link-complete-anchor")
            .absolute(x, y)
            .size(w.max(1.0), h)
            .a11y_hidden(),
        None => el()
            .key("link-complete-anchor")
            .size(1.0, 1.0)
            .anchored(editor, Side::Top, Align::Start, 0.0)
            .a11y_hidden(),
    };
    Some(
        el().key("link-complete-layer")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .hover_passes_below()
            .child(anchor)
            .child(list.anchored_fit("link-complete-anchor", Side::Bottom, Align::Start, 4.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_open_link_before_the_caret() {
        assert_eq!(trigger("see [[Loc", 9), Some(Trigger { start: 6, end: 9 }));
        assert_eq!(trigger("see [[", 6), Some(Trigger { start: 6, end: 6 }));
        assert_eq!(trigger("[[Note#He", 9), Some(Trigger { start: 2, end: 9 }));
    }

    #[test]
    fn a_closed_link_an_alias_or_another_line_is_not_a_trigger() {
        assert_eq!(trigger("[[Note]] x", 10), None);
        assert_eq!(trigger("[[Note|ali", 10), None);
        assert_eq!(trigger("[[Note\nnext", 11), None);
        assert_eq!(trigger("plain text", 5), None);
    }

    #[test]
    fn multi_byte_text_stays_on_char_boundaries() {
        let text = "café [[Ñan";
        let caret = text.len();
        let found = trigger(text, caret).expect("a trigger");
        assert_eq!(&text[found.start..found.end], "Ñan");
        assert_eq!(trigger(text, 4), None);
    }
}
