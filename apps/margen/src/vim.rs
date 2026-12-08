//! Vim input for the editor, the reading view and the file explorer.
//!
//! `core-vim` owns the modal state machines and knows nothing about Rune: this module turns a
//! Rune [`KeyEvent`] into a [`VimKeyEvent`], decides which engine (if any) sees it, applies the
//! editor's text patches to the note's `TextEdit` as one undo step, and runs every effect the
//! engines ask for (scrolling, find, folds, tabs, panes, history, clipboard) through the same
//! `State` methods the mouse and the hotkeys use.
//!
//! Vim is off by default. Each context has its own switch in `[vim]`, so someone can keep the
//! editor modeless and still browse with `j`/`k`. An editor engine belongs to one tab and resets
//! when the tab loads another note; the register survives, as Vim's unnamed register does.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use core_vim::{
    TextPatch, VimEditorAction, VimEditorEngine, VimEditorOutcome, VimKey, VimKeyEvent, VimMode,
    VimMods, VimNavAction, VimNavEngine, VimNavOutcome, VimReadingAction, VimReadingEngine,
    VimReadingOutcome,
};
use rune::{Color, El, Key, KeyEvent, Span, TextEdit, Tx, row, text};

use crate::editor_view::Mode;
use crate::i18n::{Msg, t};
use crate::theme::Theme;
use crate::{State, Tab, pane_key, pane_viewport};

/// Where the last Vim key went, so the status badge names the context the user is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Context {
    #[default]
    Editor,
    Reading,
    Nav,
}

/// One tab's editor engine and what the adapter last told the field.
struct EditorSlot {
    /// The editor's load epoch the engine was made for: a new note resets it.
    epoch: u64,
    engine: VimEditorEngine,
    /// The selection the adapter last applied, so a click that moves it can leave Visual mode.
    applied: (usize, usize),
    pending: String,
    /// When the engine wants `tick`: a mapping or an escape sequence that may time out.
    deadline: Option<u64>,
}

/// The app's Vim state: per-tab editor engines, the reader and explorer engines, and what the
/// status badge shows.
#[derive(Default)]
pub struct VimState {
    editors: HashMap<u64, EditorSlot>,
    reading: VimReadingEngine,
    nav: VimNavEngine,
    /// The unfinished reader or explorer sequence, such as `g` or `2`.
    pending: String,
    pub context: Context,
    /// The last search went backward (`?` or `#`), so `n` steps up and `N` steps down.
    pub(crate) search_backward: bool,
    /// The reader scroll asked for since the last frame: `(pane, offset when asked, target)`.
    /// Keys that arrive before the viewport reports its new offset build on the target, so
    /// rapid `j` presses add up instead of each restarting from a stale offset.
    reading_scroll: Option<(usize, f32, f32)>,
    /// The first key of a side-panel list chord: `g` or Ctrl+W (`w`).
    list_pending: Option<char>,
    /// A focused graph canvas saw Ctrl+W and waits for `h`, `l` or `w`.
    graph_pending: bool,
}

impl VimState {
    fn slot(&mut self, tab_id: u64, epoch: u64, start_insert: bool) -> &mut EditorSlot {
        let slot = self.editors.entry(tab_id).or_insert_with(|| EditorSlot {
            epoch,
            engine: VimEditorEngine::new(start_insert),
            applied: (0, 0),
            pending: String::new(),
            deadline: None,
        });
        if slot.epoch != epoch {
            slot.epoch = epoch;
            slot.engine.reset_for_note(start_insert);
            slot.pending.clear();
            slot.deadline = None;
        }
        slot
    }

    /// Clears every engine's unfinished input and mode, as turning Vim on or off does.
    pub fn reset(&mut self, start_insert: bool) {
        for slot in self.editors.values_mut() {
            slot.engine.reset_for_note(start_insert);
            slot.pending.clear();
            slot.deadline = None;
        }
        self.reading.reset();
        self.nav.reset();
        self.pending.clear();
        self.reading_scroll = None;
        self.list_pending = None;
    }

    /// The Vim mode of tab `tab_id`'s editor, or the mode a fresh one would start in.
    pub fn editor_mode(&self, tab_id: u64, start_insert: bool) -> VimMode {
        self.editors
            .get(&tab_id)
            .map(|slot| slot.engine.mode())
            .unwrap_or(if start_insert {
                VimMode::Insert
            } else {
                VimMode::Normal
            })
    }
}

/// Converts a Rune key into Vim's notation. `Key::Command(c)` is a character typed with the
/// platform's primary modifier: Ctrl off macOS (`mods.ctrl`), Cmd on macOS (`mods.logo`, which
/// becomes Vim's `<M-…>`). A macOS Ctrl chord arrives as `Key::Text` with `mods.ctrl`. Printable
/// keys keep Shift applied (`G`), which is what `core-vim` expects.
pub fn key_event(event: &KeyEvent) -> Option<VimKeyEvent> {
    let mods = event.mods;
    let key = match &event.key {
        Key::Text(text) => {
            let mut chars = text.chars();
            let character = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            VimKey::Char(character)
        }
        Key::Command(character) => VimKey::Char(*character),
        Key::Enter => VimKey::Enter,
        Key::Escape => VimKey::Escape,
        Key::Tab => VimKey::Tab,
        Key::Backspace => VimKey::Backspace,
        Key::Delete => VimKey::Delete,
        Key::Up => VimKey::Up,
        Key::Down => VimKey::Down,
        Key::Left => VimKey::Left,
        Key::Right => VimKey::Right,
        Key::Home => VimKey::Home,
        Key::End => VimKey::End,
        Key::PageUp => VimKey::PageUp,
        Key::PageDown => VimKey::PageDown,
        _ => return None,
    };
    // A script or the web may report only the primary modifier: off macOS that is Ctrl.
    let primary_is_ctrl = mods.cmd && !mods.logo && !cfg!(target_os = "macos");
    Some(VimKeyEvent::new(
        key,
        VimMods {
            ctrl: mods.ctrl || primary_is_ctrl,
            alt: mods.alt,
            shift: mods.shift,
            meta: mods.logo,
        },
    ))
}

/// The character of a key without Ctrl, Alt or Meta (Shift is already in it).
fn plain_char(key: VimKeyEvent) -> Option<char> {
    match key.key {
        VimKey::Char(c) if !(key.mods.ctrl || key.mods.alt || key.mods.meta) => Some(c),
        _ => None,
    }
}

/// Whether `key` is Ctrl with the letter `c`.
fn is_ctrl(key: VimKeyEvent, c: char) -> bool {
    matches!(key.key, VimKey::Char(k) if k.eq_ignore_ascii_case(&c))
        && key.mods.ctrl
        && !key.mods.alt
        && !key.mods.meta
}

fn now_ms(tx: &Tx) -> u64 {
    (tx.clock() * 1000.0).max(0.0) as u64
}

/// The note's line height in points, which a reader's `j` scrolls by.
fn note_line(state: &State) -> f32 {
    let editor = &state.settings.config.editor;
    (editor.font_size * editor.line_height).max(8.0)
}

/// The height the note viewport has, estimated from the window: the tab strip and the view
/// header take the rest. Used before layout has measured a pane, and for the sidebar.
fn viewport_height(state: &State) -> f32 {
    (state.window_height() - 110.0).max(note_line(state) * 6.0)
}

/// Pane `pane`'s note viewport height as layout measured it, or the window estimate.
fn pane_height(state: &State, pane: usize) -> f32 {
    state
        .panes
        .get(pane)
        .map(|pane| pane.height)
        .filter(|height| *height > note_line(state) * 2.0)
        .unwrap_or_else(|| viewport_height(state))
}

/// The width of one character of the note's monospace face, for keeping a column across
/// wrapped lines.
fn note_char_width(state: &State) -> f32 {
    (state.settings.config.editor.font_size * 0.6).max(4.0)
}

fn pane_scroll(state: &State, pane: usize) -> f32 {
    state
        .panes
        .get(pane)
        .and_then(|pane| pane.scroll_live.lock().ok().map(|scroll| *scroll))
        .unwrap_or(0.0)
}

/// Whether a modal, a dialog or a popup owns the keyboard, so Vim stays out of its way.
fn blocked(state: &State) -> bool {
    state.palette.is_open()
        || state.settings.open
        || state.sync_ui.open
        || state.notes.dialog_open()
        || state.help_open
        || state.template_picker.is_open()
        || state.trash_dialog.is_some()
        || state.vault_switcher.open
        || state.image_lightbox.is_some()
        || state.study.is_open()
        || state.editor_ai_menu.is_some()
        || state.more_menu.is_some()
        || state.tab_menu.is_some()
}

fn find_tab(panes: &mut [crate::Pane], tab_id: u64) -> Option<&mut Tab> {
    panes
        .iter_mut()
        .flat_map(|pane| pane.tabs.iter_mut())
        .find(|tab| tab.id == tab_id)
}

// ---------------------------------------------------------------------------------------------
// Editor

/// Whether Vim handles keys in tab `tab_id`'s editor.
pub fn editor_active(state: &State, tab_id: u64) -> bool {
    let vim = &state.settings.config.vim;
    vim.enabled
        && vim.editor_motions
        && state
            .tab_with_id(tab_id)
            .is_some_and(|tab| tab.editor.mode.is_editable() && !tab.editor.path.is_empty())
}

/// Whether tab `tab_id`'s editor takes text as typed: Vim is off there, or in Insert or Replace.
pub fn editor_inserting(state: &State, tab_id: u64) -> bool {
    !editor_active(state, tab_id)
        || matches!(
            state
                .vim
                .editor_mode(tab_id, state.settings.config.vim.start_in_insert_mode),
            VimMode::Insert | VimMode::Replace
        )
}

/// A key that types, deletes or pastes text on its own, which Normal and Visual mode never let
/// through: plain typing keys, Backspace and Delete with any modifier (word and line deletes),
/// the field's paste and cut chords, and `Shift+Insert`. Copy, select all, undo and the app's
/// own shortcuts still pass.
fn edits_text(event: &KeyEvent) -> bool {
    let mods = event.mods;
    let chord = mods.cmd || mods.ctrl || mods.alt || mods.logo;
    let paste_or_cut = |character: char| matches!(character.to_ascii_lowercase(), 'v' | 'x');
    match &event.key {
        Key::Backspace | Key::Delete => true,
        Key::Insert => mods.shift && !chord,
        Key::Command(character) => paste_or_cut(*character),
        // macOS reports a Ctrl chord as text with `ctrl`.
        Key::Text(text) if mods.ctrl || mods.cmd || mods.logo => {
            let mut chars = text.chars();
            chars.next().is_some_and(paste_or_cut) && chars.next().is_none()
        }
        Key::Text(_) | Key::Enter | Key::Tab => !chord,
        _ => false,
    }
}

/// Feeds one key of tab `tab_id`'s editor to its Vim engine. Returns whether the key is taken:
/// handled by Vim, or a typing key Normal and Visual mode swallow. Keys Vim leaves alone (a
/// platform shortcut, Markdown's Enter and Tab in Insert mode) go on to the editor.
pub fn editor_key(state: &mut State, tab_id: u64, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(key) = key_event(event) else {
        // A key Vim has no notation for (`Shift+Insert`) still may not edit outside Insert.
        return !editor_inserting(state, tab_id) && edits_text(event);
    };
    let now = now_ms(tx);
    let outcome = {
        let State {
            panes,
            vim,
            settings,
            ..
        } = &mut *state;
        let config = &settings.config.vim;
        let Some(tab) = find_tab(panes, tab_id) else {
            return false;
        };
        vim.context = Context::Editor;
        let slot = vim.slot(tab_id, tab.editor.epoch, config.start_in_insert_mode);
        let mode = slot.engine.mode();
        let idle = slot.engine.pending_display().is_empty();
        // Insert mode hands typing back unconsumed (the engine only records it), so Markdown's
        // Enter and Tab, link completion, IME and dead keys run as they do without Vim.
        // A bare Escape in Normal mode with nothing pending is the editor's, as before Vim.
        if mode == VimMode::Normal
            && idle
            && key == VimKeyEvent::new(VimKey::Escape, VimMods::default())
        {
            return false;
        }
        let field = &tab.editor.text;
        slot.engine
            .handle_key(&field.text, field.anchor, field.focus, key, config, now)
    };
    let consumed = outcome.consumed;
    let inserting = matches!(outcome.mode, VimMode::Insert | VimMode::Replace);
    apply_outcome(state, tab_id, outcome, tx);
    consumed || (!inserting && edits_text(event))
}

/// The field's selection changed without Vim (a click or a drag). A drag in Normal mode starts
/// Visual mode over what it covers, so `d`, `y` or `>` act on it at once; a click in Visual mode
/// ends it, as in Vim; a click past a line's end in Normal mode lands on its last character,
/// where the block cursor can sit.
pub fn editor_selection_changed(state: &mut State, tab_id: u64) {
    if !editor_active(state, tab_id) {
        return;
    }
    let State {
        panes,
        vim,
        settings,
        ..
    } = &mut *state;
    let Some(tab) = find_tab(panes, tab_id) else {
        return;
    };
    let slot = vim.slot(
        tab_id,
        tab.editor.epoch,
        settings.config.vim.start_in_insert_mode,
    );
    let field = &mut tab.editor.text;
    let (anchor, focus) = (field.anchor, field.focus);
    if slot.applied == (anchor, focus) {
        return;
    }
    match slot.engine.mode() {
        VimMode::Visual | VimMode::VisualLine if anchor == focus => {
            slot.engine.set_mode(VimMode::Normal);
            slot.pending.clear();
            let at = normal_caret(&field.text, focus);
            if at != focus {
                field.set_caret(at);
            }
        }
        VimMode::Normal | VimMode::Visual | VimMode::VisualLine if anchor != focus => {
            // The field already shows the dragged range; the engine takes it as its Visual
            // selection without moving it under the pointer.
            slot.engine.begin_visual(&field.text, anchor, focus);
            slot.pending.clear();
        }
        VimMode::Normal => {
            let at = normal_caret(&field.text, focus);
            if at != focus {
                field.set_caret(at);
            }
        }
        _ => {}
    }
    slot.applied = (field.anchor, field.focus);
}

/// Where Normal mode may put the caret: on a character, never past a non-empty line's end.
fn normal_caret(text: &str, at: usize) -> usize {
    let at = floor_boundary(text, at);
    let start = text[..at].rfind('\n').map_or(0, |index| index + 1);
    let mut end = text[start..]
        .find('\n')
        .map_or(text.len(), |index| start + index);
    if end > start && text.as_bytes()[end - 1] == b'\r' {
        end -= 1;
    }
    if at >= end && end > start {
        floor_boundary(text, end - 1)
    } else {
        at.min(end)
    }
}

/// After an undo or redo in Normal mode the caret is collapsed and kept on a character.
fn settle_normal_caret(state: &mut State, tab_id: u64) {
    let start_insert = state.settings.config.vim.start_in_insert_mode;
    if state.vim.editor_mode(tab_id, start_insert) != VimMode::Normal {
        return;
    }
    let State { panes, vim, .. } = &mut *state;
    let Some(tab) = find_tab(panes, tab_id) else {
        return;
    };
    let field = &mut tab.editor.text;
    let at = normal_caret(&field.text, field.anchor.min(field.focus));
    field.set_caret(at);
    if let Some(slot) = vim.editors.get_mut(&tab_id) {
        slot.applied = (field.anchor, field.focus);
    }
}

/// The field took focus: the badge follows the keyboard back to the editor.
pub fn editor_focused(state: &mut State) {
    state.vim.context = Context::Editor;
}

/// The byte at or below `at` that starts a character of `text`.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Applies the engine's patches in order. A plain insertion at the caret in Insert mode is typed,
/// so a run of typing joins one undo step as it does without Vim; anything else is one
/// `undo_group`, so `u` and Ctrl+Z revert a Vim command whole.
fn apply_patches(field: &mut TextEdit, edits: &[TextPatch], mode: VimMode) {
    if let [patch] = edits
        && mode == VimMode::Insert
        && patch.range.is_empty()
        && !patch.replacement.is_empty()
        && !patch.replacement.contains('\r')
        && field.anchor == field.focus
        && field.focus == patch.range.start
    {
        let _ = field.key(&KeyEvent::from(Key::Text(patch.replacement.clone())), None);
        return;
    }
    // One character erased before the caret in Insert mode is a Backspace, so a run of them
    // joins the typing's undo step too.
    if let [patch] = edits
        && mode == VimMode::Insert
        && patch.replacement.is_empty()
        && field.anchor == field.focus
        && patch.range.end == field.focus
        && patch.range.start < patch.range.end
        && field
            .text
            .get(patch.range.clone())
            .is_some_and(|erased| erased.chars().count() == 1)
    {
        let _ = field.key(&KeyEvent::from(Key::Backspace), None);
        return;
    }
    // Task boxes and bullets are pills, which a selection grows to cover. The engine's ranges
    // are exact, so the pills go while it edits; the editor rebuilds them from the new text.
    field.set_marks(Vec::new());
    field.undo_group(|field| {
        for patch in edits {
            let start = floor_boundary(&field.text, patch.range.start);
            let end = floor_boundary(&field.text, patch.range.end.max(start));
            field.set_selection(start, end);
            field.insert(&patch.replacement);
        }
    });
}

fn apply_outcome(state: &mut State, tab_id: u64, outcome: VimEditorOutcome, tx: &mut Tx) {
    let VimEditorOutcome {
        edits,
        selection,
        mode,
        actions,
        pending_display,
        sequence_deadline_ms,
        ..
    } = outcome;
    let changed = !edits.is_empty();
    let Some(tab) = state.tab_with_id_mut(tab_id) else {
        return;
    };
    let field = &mut tab.editor.text;
    let before = field.text.clone();
    if changed {
        apply_patches(field, &edits, mode);
    }
    if let Some((anchor, focus)) = selection {
        let anchor = floor_boundary(&field.text, anchor);
        let focus = floor_boundary(&field.text, focus);
        field.set_selection(anchor, focus);
    }
    let applied = (field.anchor, field.focus);
    let changed = changed && field.text != before;
    if let Some(slot) = state.vim.editors.get_mut(&tab_id) {
        slot.applied = applied;
        slot.pending = pending_display;
        slot.deadline = sequence_deadline_ms;
    }
    if changed {
        state.editor_changed(tab_id, tx);
        // A buffered `j` of `jk` typed on a mismatch or a timeout is typing too: `[[` and
        // friends must see it.
        if mode == VimMode::Insert {
            state.link_complete_changed(tab_id, true);
        }
    }
    if changed || selection.is_some() {
        state.editor_caret_changed(tab_id);
    }
    if let Some(deadline) = sequence_deadline_ms {
        tx.wake_at(deadline as f64 / 1000.0);
    }
    let mut actions = actions.into_iter().peekable();
    while let Some(action) = actions.next() {
        // `3gj` arrives as three steps; the layout answers asynchronously, so they go as one.
        let step = match action {
            VimEditorAction::MoveVisualLineDown => 1,
            VimEditorAction::MoveVisualLineUp => -1,
            _ => 0,
        };
        if step != 0 {
            let mut lines = step;
            while actions.peek() == Some(&action) {
                actions.next();
                lines += step;
            }
            visual_line_step(state, tab_id, lines, tx);
            continue;
        }
        editor_action(state, tab_id, action, tx);
    }
}

/// Resolves timed-out mappings and escape sequences (`jk`) once their deadline passes.
pub fn poll(state: &mut State, tx: &mut Tx) -> bool {
    // A frame has passed since any reader scroll was asked for: its offset is current now.
    state.vim.reading_scroll = None;
    let now = now_ms(tx);
    let due: Vec<u64> = state
        .vim
        .editors
        .iter()
        .filter(|(_, slot)| slot.deadline.is_some_and(|deadline| now >= deadline))
        .map(|(id, _)| *id)
        .collect();
    let mut changed = false;
    for tab_id in due {
        let outcome = {
            let State {
                panes,
                vim,
                settings,
                ..
            } = &mut *state;
            let Some(slot) = vim.editors.get_mut(&tab_id) else {
                continue;
            };
            slot.deadline = None;
            let Some(tab) = find_tab(panes, tab_id) else {
                continue;
            };
            let field = &tab.editor.text;
            slot.engine.tick(
                &field.text,
                field.anchor,
                field.focus,
                &settings.config.vim,
                now,
            )
        };
        if let Some(outcome) = outcome {
            apply_outcome(state, tab_id, outcome, tx);
            changed = true;
        }
    }
    // A tab that closed takes its engine with it.
    let open: std::collections::HashSet<u64> = state
        .panes
        .iter()
        .flat_map(|pane| pane.tabs.iter().map(|tab| tab.id))
        .collect();
    state.vim.editors.retain(|id, _| open.contains(id));
    changed
}

/// Byte offsets of the Markdown heading lines in `body`, skipping fenced code.
fn heading_starts(body: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut fence: Option<&str> = None;
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
        } else if trimmed.starts_with("```") {
            fence = Some("```");
        } else if trimmed.starts_with("~~~") {
            fence = Some("~~~");
        } else {
            let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
            let rest = &line[hashes..];
            if (1..=6).contains(&hashes)
                && (rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n']))
            {
                starts.push(at);
            }
        }
        at += line.len();
    }
    starts
}

/// The offset `delta` lines from `at`, keeping its column where the target line is long enough.
fn move_lines(body: &str, at: usize, delta: isize) -> usize {
    let at = floor_boundary(body, at);
    let line_start = body[..at].rfind('\n').map_or(0, |index| index + 1);
    let column = body[line_start..at].chars().count();
    let mut start = line_start;
    if delta > 0 {
        for _ in 0..delta {
            match body[start..].find('\n') {
                Some(index) if start + index < body.len() => start += index + 1,
                _ => break,
            }
        }
    } else {
        for _ in 0..delta.unsigned_abs() {
            if start == 0 {
                break;
            }
            start = body[..start - 1].rfind('\n').map_or(0, |index| index + 1);
        }
    }
    let end = body[start..]
        .find('\n')
        .map_or(body.len(), |index| start + index);
    body[start..end]
        .char_indices()
        .nth(column)
        .map_or(end, |(index, _)| start + index)
}

/// Moves tab `tab_id`'s caret to `target` for a motion the adapter runs itself (scrolling,
/// heading jumps, search): in Visual mode the selection grows to it instead of collapsing.
fn move_editor_cursor(state: &mut State, tab_id: u64, target: usize) {
    let State { panes, vim, .. } = &mut *state;
    let Some(tab) = find_tab(panes, tab_id) else {
        return;
    };
    let field = &mut tab.editor.text;
    let target = floor_boundary(&field.text, target);
    let mut slot = vim.editors.get_mut(&tab_id);
    let normal = slot
        .as_deref()
        .is_some_and(|slot| slot.engine.mode() == VimMode::Normal);
    match slot
        .as_deref_mut()
        .and_then(|slot| slot.engine.sync_visual_cursor(&field.text, target))
    {
        Some((anchor, focus)) => field.set_selection(
            floor_boundary(&field.text, anchor),
            floor_boundary(&field.text, focus),
        ),
        None if normal => field.set_caret(normal_caret(&field.text, target)),
        None => field.set_caret(target),
    }
    if let Some(slot) = slot {
        slot.applied = (field.anchor, field.focus);
    }
}

/// `n`, `N`, `*` and `#` once the direction is known: the caret goes to the match, growing a
/// Visual selection rather than ending it.
fn editor_find_step(
    state: &mut State,
    tab_id: u64,
    forward: bool,
    word: Option<String>,
    tx: &mut Tx,
) {
    if !state.vim_find_step(forward, word, tx) {
        return;
    }
    let Some(target) = state.tab_with_id(tab_id).map(|tab| tab.editor.text.focus) else {
        return;
    };
    move_editor_cursor(state, tab_id, target);
    state.editor_caret_changed(tab_id);
}

fn pane_of_tab(state: &State, tab_id: u64) -> usize {
    state
        .tab_position(tab_id)
        .map_or(state.active_pane, |(pane, _)| pane)
}

/// Scrolls pane `pane` by `distance` points from where it is.
fn scroll_pane_by(state: &State, pane: usize, distance: f32, tx: &mut Tx) {
    let target = (pane_scroll(state, pane) + distance).max(0.0);
    tx.scroll_to_y(pane_viewport(pane), target);
}

/// `<C-d>` before the editor has a layout: whole source lines of the note's line height.
fn editor_scroll_by_lines(state: &mut State, tab_id: u64, pane: usize, distance: f32, tx: &mut Tx) {
    let lines = (distance / note_line(state)).round() as isize;
    if let Some(target) = state
        .tab_with_id(tab_id)
        .map(|tab| move_lines(&tab.editor.text.text, tab.editor.text.focus, lines))
    {
        move_editor_cursor(state, tab_id, target);
    }
    state.editor_caret_changed(tab_id);
    scroll_pane_by(state, pane, distance, tx);
}

/// Moves the caret `pages` viewports (fractions allowed) and scrolls the note with it, as Vim's
/// `<C-d>` and `<C-f>` do. The distance is the pane's measured height, and the caret lands on
/// the wrapped line that far below its own, so a long paragraph moves by what is on screen
/// rather than by source lines.
fn editor_scroll(state: &mut State, tab_id: u64, pages: f32, tx: &mut Tx) {
    let pane = pane_of_tab(state, tab_id);
    let distance = pane_height(state, pane) * pages;
    let Some(focus) = state.tab_with_id(tab_id).map(|tab| tab.editor.text.focus) else {
        return;
    };
    let editor = pane_key(pane, "editor");
    tx.text_line(
        editor.clone(),
        focus,
        move |state: &mut State, line, tx: &mut Tx| {
            let Some(line) = line else {
                editor_scroll_by_lines(state, tab_id, pane, distance, tx);
                return;
            };
            let [x, y, _, height] = line.rect;
            tx.text_offset_at(
                editor,
                x + 1.0,
                y + height / 2.0 + distance,
                move |state: &mut State, offset, tx: &mut Tx| {
                    let Some(target) = offset else {
                        editor_scroll_by_lines(state, tab_id, pane, distance, tx);
                        return;
                    };
                    move_editor_cursor(state, tab_id, target);
                    state.editor_caret_changed(tab_id);
                    scroll_pane_by(state, pane, distance, tx);
                },
            );
        },
    );
}

/// `gj` and `gk`: `lines` wrapped lines down (or up, negative), keeping the caret's column.
fn visual_line_step(state: &mut State, tab_id: u64, lines: isize, tx: &mut Tx) {
    if lines == 0 {
        return;
    }
    let pane = pane_of_tab(state, tab_id);
    let char_width = note_char_width(state);
    let Some(focus) = state.tab_with_id(tab_id).map(|tab| tab.editor.text.focus) else {
        return;
    };
    let editor = pane_key(pane, "editor");
    tx.text_line(
        editor.clone(),
        focus,
        move |state: &mut State, line, tx: &mut Tx| {
            let Some(line) = line else {
                if let Some(target) = state
                    .tab_with_id(tab_id)
                    .map(|tab| move_lines(&tab.editor.text.text, focus, lines))
                {
                    move_editor_cursor(state, tab_id, target);
                    state.editor_caret_changed(tab_id);
                }
                return;
            };
            if (lines > 0 && line.next.is_none()) || (lines < 0 && line.prev.is_none()) {
                return;
            }
            let column = state.tab_with_id(tab_id).map_or(0, |tab| {
                let text = &tab.editor.text.text;
                let start = floor_boundary(text, line.start);
                let at = floor_boundary(text, focus).max(start);
                text[start..at].chars().count()
            });
            let [x, y, _, height] = line.rect;
            tx.text_offset_at(
                editor,
                x + (column as f32 + 0.5) * char_width,
                y + height / 2.0 + lines as f32 * height,
                move |state: &mut State, offset, _: &mut Tx| {
                    if let Some(target) = offset {
                        move_editor_cursor(state, tab_id, target);
                        state.editor_caret_changed(tab_id);
                    }
                },
            );
        },
    );
}

/// Where `zt`, `zz` and `zb` put the caret's line in the viewport.
#[derive(Clone, Copy)]
enum LinePlace {
    Top,
    Center,
    Bottom,
}

/// Scrolls the pane so the caret's line sits at the top, middle or bottom of the viewport.
fn place_caret_line(state: &State, tab_id: u64, place: LinePlace, tx: &mut Tx) {
    let pane = pane_of_tab(state, tab_id);
    let Some(at) = state.tab_with_id(tab_id).map(|tab| tab.editor.text.focus) else {
        return;
    };
    tx.text_line(
        pane_key(pane, "editor"),
        at,
        move |_: &mut State, line, tx: &mut Tx| {
            let Some(line) = line else {
                return;
            };
            let viewport = pane_viewport(pane);
            tx.read_layout(
                viewport.clone(),
                move |state: &mut State, rect, tx: &mut Tx| {
                    let Some([_, top, _, height]) = rect else {
                        return;
                    };
                    let [_, y, _, line_height] = line.rect;
                    let scroll = pane_scroll(state, pane);
                    let offset = match place {
                        LinePlace::Top => 0.0,
                        LinePlace::Center => (height - line_height) / 2.0,
                        LinePlace::Bottom => height - line_height,
                    };
                    let target = (scroll + y - top - offset).max(0.0);
                    tx.scroll_to_instant(viewport, 0.0, target);
                },
            );
        },
    );
}

/// Puts the keyboard in pane `pane`'s note: the editor when it is editable, else the reader.
fn focus_pane(state: &mut State, pane: usize, tx: &mut Tx) {
    if pane >= state.panes.len() {
        return;
    }
    state.set_active_pane(pane);
    let tab = state.panes[pane].active_tab();
    if tab.graph {
        state.vim.context = Context::Nav;
        tx.focus_when_shown(crate::graph::canvas_key(pane), true);
        return;
    }
    let editable = tab.note.is_some() && tab.editor.mode.is_editable();
    state.vim.context = if editable {
        Context::Editor
    } else {
        Context::Reading
    };
    tx.focus(
        if editable {
            pane_key(pane, "editor")
        } else {
            pane_viewport(pane)
        },
        true,
    );
}

/// Where the keyboard goes after a tab switch, a history step, a split or a closed tab in pane
/// `pane`. With Vim on, an editable note (or one still loading into an editable view) takes it
/// in its editor, so `j` or `i` works on the first press; otherwise the pane's viewport does,
/// as it always has.
pub fn focus_note(state: &mut State, pane: usize, tx: &mut Tx) {
    let Some(tab) = state.panes.get(pane).map(|pane| pane.active_tab()) else {
        return;
    };
    let vim = &state.settings.config.vim;
    if vim.enabled && tab.graph {
        state.vim.context = Context::Nav;
        tx.focus_when_shown(crate::graph::canvas_key(pane), true);
        return;
    }
    let note = tab.note.is_some() || tab.request != 0;
    let editable = note && !tab.graph && tab.pdf.is_none() && tab.editor.mode.is_editable();
    if vim.enabled && vim.editor_motions && editable {
        state.vim.context = Context::Editor;
        tx.focus_when_shown(pane_key(pane, "editor"), true);
        return;
    }
    if vim.enabled && note && tab.editor.mode == Mode::Reading {
        state.vim.context = Context::Reading;
    }
    tx.focus(pane_viewport(pane), true);
}

fn focus_explorer(state: &mut State, tx: &mut Tx) {
    state.sidebar_panel = crate::sidebar::Panel::Files;
    crate::commands::run(state, "app:focus-explorer", tx);
    state.vim.context = Context::Nav;
}

/// `<C-w>h`: the pane to the left, or the explorer from the first pane.
fn focus_left(state: &mut State, tx: &mut Tx) {
    if state.active_pane > 0 {
        focus_pane(state, state.active_pane - 1, tx);
    } else {
        focus_explorer(state, tx);
    }
}

/// `<C-w>l`: the pane to the right, or the right sidebar from the last pane, opening it when
/// it is closed.
fn focus_right(state: &mut State, tx: &mut Tx) {
    if state.active_pane + 1 < state.panes.len() {
        focus_pane(state, state.active_pane + 1, tx);
        return;
    }
    // A sidebar opened now has not drawn its rows yet: its view tab takes the keyboard.
    let target = if state.right.open {
        list_keys(List::Right).into_iter().next()
    } else {
        state.show_right_view(state.right.view);
        None
    }
    .unwrap_or_else(|| state.right.view.key());
    state.vim.context = Context::Nav;
    tx.focus_when_shown(target, true);
}

/// `<C-w>w`: the next pane, wrapping; with one pane, between it and the explorer.
fn cycle_pane(state: &mut State, tx: &mut Tx) {
    if state.panes.len() > 1 {
        focus_pane(state, (state.active_pane + 1) % state.panes.len(), tx);
    } else {
        focus_explorer(state, tx);
    }
}

fn editor_action(state: &mut State, tab_id: u64, action: VimEditorAction, tx: &mut Tx) {
    use VimEditorAction::*;
    let pane = pane_of_tab(state, tab_id);
    let ratio = state.settings.config.vim.scroll_half_page_ratio;
    match action {
        Undo | Redo => {
            if let Some(tab) = state.tab_with_id_mut(tab_id) {
                if action == Undo {
                    tab.editor.text.undo();
                } else {
                    tab.editor.text.redo();
                }
            }
            settle_normal_caret(state, tab_id);
            state.editor_changed(tab_id, tx);
            state.editor_caret_changed(tab_id);
        }
        YankToClipboard(text) => tx.copy(text),
        RequestPasteFromClipboard { before, count } => {
            tx.read_clipboard(move |state: &mut State, content, tx: &mut Tx| {
                let pasted = content.text().to_owned();
                paste(state, tab_id, &pasted, before, count, tx);
            });
        }
        OpenFind { backward } => {
            state.vim.search_backward = backward;
            state.open_find(false, tx);
        }
        FindNext => {
            let forward = !state.vim.search_backward;
            editor_find_step(state, tab_id, forward, None, tx);
        }
        FindPrev => {
            let forward = state.vim.search_backward;
            editor_find_step(state, tab_id, forward, None, tx);
        }
        SearchWordUnderCursor { word, backward } => {
            state.vim.search_backward = backward;
            editor_find_step(state, tab_id, !backward, Some(word), tx);
        }
        ScrollHalfPageDown => editor_scroll(state, tab_id, ratio, tx),
        ScrollHalfPageUp => editor_scroll(state, tab_id, -ratio, tx),
        ScrollPageDown => editor_scroll(state, tab_id, 0.9, tx),
        ScrollPageUp => editor_scroll(state, tab_id, -0.9, tx),
        CenterCursorLine => place_caret_line(state, tab_id, LinePlace::Center, tx),
        TopCursorLine => place_caret_line(state, tab_id, LinePlace::Top, tx),
        BottomCursorLine => place_caret_line(state, tab_id, LinePlace::Bottom, tx),
        MoveVisualLineDown => visual_line_step(state, tab_id, 1, tx),
        MoveVisualLineUp => visual_line_step(state, tab_id, -1, tx),
        FoldToggle | FoldOpen | FoldClose | FoldAll | UnfoldAll => {
            if let Some(tab) = state.tab_with_id_mut(tab_id)
                && tab.editor.mode == Mode::Live
            {
                let editor = &mut tab.editor;
                match action {
                    FoldToggle => {
                        if !editor.unfold_section_at_caret() {
                            editor.fold_section_at_caret();
                        }
                    }
                    FoldOpen => {
                        editor.unfold_section_at_caret();
                    }
                    FoldClose => {
                        editor.fold_section_at_caret();
                    }
                    FoldAll => editor.fold_all_sections(),
                    _ => editor.unfold_all_sections(),
                }
            }
        }
        JumpHeadingNext | JumpHeadingPrev => {
            let target = state.tab_with_id(tab_id).and_then(|tab| {
                let field = &tab.editor.text;
                let starts = heading_starts(&field.text);
                let caret = field.focus;
                if action == JumpHeadingNext {
                    starts.into_iter().find(|start| *start > caret)
                } else {
                    starts.into_iter().rev().find(|start| *start < caret)
                }
            });
            if let Some(target) = target {
                move_editor_cursor(state, tab_id, target);
            }
            state.editor_caret_changed(tab_id);
        }
        SwitchToReading => {
            state.set_editor_mode(pane, Mode::Reading);
            state.vim.context = Context::Reading;
            tx.focus(pane_viewport(pane), true);
        }
        FocusExplorer => focus_explorer(state, tx),
        FocusPaneLeft => focus_left(state, tx),
        FocusPaneRight => focus_right(state, tx),
        CyclePane => cycle_pane(state, tx),
        NextTab => state.cycle_tab(pane, 1, tx),
        PrevTab => state.cycle_tab(pane, -1, tx),
        GoBack => state.go_back(pane, tx),
        GoForward => state.go_forward(pane, tx),
        FollowLink => {
            let at = state
                .tab_with_id(tab_id)
                .map_or(0, |tab| tab.editor.text.focus);
            crate::editor_view::follow_wikilink(state, tab_id, at, tx);
        }
        Save => {
            let _ = state.save_tab(tab_id, tx.clock());
        }
    }
}

/// `p` and `P` once the clipboard answered: its text when it has some, else the register.
fn paste(state: &mut State, tab_id: u64, pasted: &str, before: bool, count: usize, tx: &mut Tx) {
    let outcome = {
        let State { panes, vim, .. } = &mut *state;
        let Some(tab) = find_tab(panes, tab_id) else {
            return;
        };
        let Some(slot) = vim.editors.get_mut(&tab_id) else {
            return;
        };
        let field = &tab.editor.text;
        if pasted.is_empty() {
            slot.engine
                .paste_register(&field.text, field.anchor, field.focus, before, count)
        } else {
            slot.engine.apply_pasted_text(
                &field.text,
                field.anchor,
                field.focus,
                pasted,
                before,
                count,
            )
        }
    };
    apply_outcome(state, tab_id, outcome, tx);
}

/// The character the Normal- or Replace-mode block cursor covers in tab `tab`'s editor, and
/// the mode, when Vim draws one. An empty line has no character to cover.
pub fn block_cursor(state: &State, tab: &Tab) -> Option<(std::ops::Range<usize>, VimMode)> {
    let mode = block_mode(state, tab)?;
    let field = &tab.editor.text;
    if field.anchor != field.focus {
        return None;
    }
    let at = floor_boundary(&field.text, field.focus);
    let character = field.text[at..].chars().next()?;
    if matches!(character, '\n' | '\r') {
        return None;
    }
    Some((at..at + character.len_utf8(), mode))
}

/// Normal or Replace mode in an editor Vim drives: the modes that draw a block.
fn block_mode(state: &State, tab: &Tab) -> Option<VimMode> {
    if !editor_active(state, tab.id) {
        return None;
    }
    let mode = state
        .vim
        .editor_mode(tab.id, state.settings.config.vim.start_in_insert_mode);
    matches!(mode, VimMode::Normal | VimMode::Replace).then_some(mode)
}

/// How tab `tab`'s editor draws its cursor: the caret bar's color and, in Normal and Replace
/// mode, a solid block over the character. The block replaces the bar (which turns
/// transparent), so Normal never reads as Insert; on an empty line, where there is no
/// character, the bar stays in the mode's color so the cursor never disappears.
pub fn cursor_look(state: &State, tab: &Tab, theme: &Theme) -> (Color, Option<Span>) {
    let Some(mode) = block_mode(state, tab) else {
        return (theme.accent, None);
    };
    let ink = if mode == VimMode::Replace {
        theme.text_error
    } else {
        theme.accent
    };
    match block_cursor(state, tab) {
        Some((range, _)) => (
            Color::TRANSPARENT,
            Some(
                Span::new(range.start, range.end)
                    .bg(ink.alpha(0.88), 2.0)
                    .color(theme.on_accent),
            ),
        ),
        None => (ink, None),
    }
}

// ---------------------------------------------------------------------------------------------
// Reading view

/// Whether Vim's reader motions apply to pane `pane` now.
fn reading_active(state: &State, pane: usize) -> bool {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.reading_motions) || blocked(state) {
        return false;
    }
    state.panes.get(pane).is_some_and(|pane| {
        let tab = pane.active_tab();
        tab.note.is_some() && !tab.graph && tab.pdf.is_none() && tab.editor.mode == Mode::Reading
    })
}

/// The pane whose note `key` belongs to, and whether `key` is the pane's chrome (a tab, the
/// history buttons, the view toggles) rather than its viewport. Focus rests on the chrome after
/// a click on it, and Vim keys there go to the note.
fn note_focus(state: &State, key: &str) -> Option<(usize, bool)> {
    (0..state.panes.len()).find_map(|pane| {
        if key == pane_viewport(pane) {
            return Some((pane, false));
        }
        let rest = key.strip_prefix(&format!("pane:{pane}:"))?;
        (rest.starts_with("tab:")
            || matches!(rest, "reading-mode" | "source-mode" | "back" | "forward"))
        .then_some((pane, true))
    })
}

/// Keys a focused tab or button keeps: they press it, move between tabs or move focus.
fn chrome_key(event: &KeyEvent) -> bool {
    match &event.key {
        Key::Text(text) => text == " ",
        Key::Enter
        | Key::Tab
        | Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown => true,
        _ => false,
    }
}

/// The window's key when nothing has focus, or when a note's viewport or its chrome has it:
/// Vim's reader takes it in Reading view, and the editor in Live Preview and Source, even
/// though the field itself does not have focus yet (after opening a note, switching tabs or
/// going back). The first key both moves focus into the field and runs, so `j`, `i` or
/// `<C-w>h` work at once and `<C-w>` never falls through to the shell's Close tab. Side panel
/// lists and the explorer's frame get their own list motions here too.
pub fn shell_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let focused = tx.focused().map(str::to_owned);
    if panel_key(state, focused.as_deref(), event, tx) {
        return true;
    }
    if let Some(focused) = focused.as_deref() {
        if let Some(list) = side_list(tx, focused) {
            return list_key(state, list, focused, event, tx);
        }
        if matches!(
            focused,
            "file-tree" | "sidebar-files" | crate::sidebar::TREE_SCROLL
        ) {
            return explorer_frame_key(state, event, tx);
        }
    }
    let (pane, chrome) = match focused.as_deref() {
        None => (state.active_pane, false),
        Some(key) => match note_focus(state, key) {
            Some(found) => found,
            None => return false,
        },
    };
    if chrome && chrome_key(event) {
        return false;
    }
    if reading_active(state, pane) {
        return reading_key(state, pane, event, tx);
    }
    editor_from_shell(state, pane, event, tx) || other_pane_key(state, pane, event, tx)
}

/// The side `<C-h>` or `<C-l>` moves focus to, when `event` is one and Vim's panel motions are
/// on. Linux reports Ctrl+H as `Key::Command('h')` with both `ctrl` and `cmd`, the same chord
/// as `Mod+H` (Find and replace), so these are taken before the hotkeys see them.
fn panel_direction(state: &State, event: &KeyEvent) -> Option<bool> {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.navigation_motions) || blocked(state) {
        return None;
    }
    let key = key_event(event)?;
    if key.mods.shift {
        return None;
    }
    if is_ctrl(key, 'h') {
        Some(false)
    } else if is_ctrl(key, 'l') {
        Some(true)
    } else {
        None
    }
}

/// Text fields in the side panels, where Ctrl+H and Ctrl+L keep their usual meaning.
fn text_field(focused: &str) -> bool {
    matches!(
        focused,
        "search-input"
            | "notes-dialog-field"
            | "ai:prompt"
            | "ai:folder-path"
            | "ai:folder-instructions"
            | crate::ai::shell::INLINE_PROMPT_KEY
    )
}

/// `<C-h>` and `<C-l>` (and `<C-w>` on a graph) outside a note: the graph canvas, the left
/// sidebar (explorer, search results, bookmarks) and the right sidebar. The left sidebar is the
/// leftmost panel and the right sidebar the rightmost, so moving past them is a no-op that
/// still keeps the chord from reaching `Mod+H`.
fn panel_key(state: &mut State, focused: Option<&str>, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(focused) = focused else {
        return false;
    };
    if let Some(pane) = crate::graph::pane_of_key(focused) {
        return graph_key(state, pane, event, tx);
    }
    if text_field(focused) {
        return false;
    }
    let Some(right) = panel_direction(state, event) else {
        return false;
    };
    let explorer = focused.starts_with("tree:")
        || matches!(
            focused,
            "file-tree" | "sidebar-files" | crate::sidebar::TREE_SCROLL
        )
        || tx.focus_within("sidebar");
    if explorer {
        state.vim.pending.clear();
        if right {
            focus_pane(state, state.active_pane, tx);
        }
        return true;
    }
    if tx.focus_within("right-sidebar") {
        state.vim.list_pending = None;
        if !right {
            focus_pane(state, state.panes.len().saturating_sub(1), tx);
        }
        return true;
    }
    false
}

/// A key on pane `pane`'s focused graph canvas: `<C-h>`, `<C-l>` and `<C-w>h`, `l`, `w` move
/// between panels as they do from a note; every other key keeps panning and zooming.
fn graph_key(state: &mut State, pane: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.navigation_motions) || blocked(state) {
        state.vim.graph_pending = false;
        return false;
    }
    let Some(key) = key_event(event) else {
        state.vim.graph_pending = false;
        return false;
    };
    if pane != state.active_pane {
        state.set_active_pane(pane);
    }
    if std::mem::take(&mut state.vim.graph_pending) {
        match plain_char(key) {
            Some('h') => focus_left(state, tx),
            Some('l') => focus_right(state, tx),
            Some('w') => cycle_pane(state, tx),
            _ => {}
        }
        return true;
    }
    if is_ctrl(key, 'w') && !key.mods.shift {
        state.vim.graph_pending = true;
        return true;
    }
    match panel_direction(state, event) {
        Some(false) => focus_left(state, tx),
        Some(true) => focus_right(state, tx),
        None => return false,
    }
    true
}

/// `<C-h>` and `<C-l>` from the viewport of a pane that holds no editable or readable note (a
/// graph still loading, a PDF, an empty tab): the editor and the reader handle their own.
fn other_pane_key(state: &mut State, pane: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(tab) = state.panes.get(pane).map(|pane| pane.active_tab()) else {
        return false;
    };
    if tab.note.is_some() && !tab.graph && tab.pdf.is_none() {
        return false;
    }
    let Some(right) = panel_direction(state, event) else {
        return false;
    };
    if pane != state.active_pane {
        state.set_active_pane(pane);
    }
    if right {
        focus_right(state, tx);
    } else {
        focus_left(state, tx);
    }
    true
}

/// A key for pane `pane`'s editable note that reached the window instead of the field: the
/// field takes focus and Vim takes the key.
fn editor_from_shell(state: &mut State, pane: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
    if blocked(state) || event.key == Key::Tab {
        return false;
    }
    let Some(tab) = state.panes.get(pane).map(|pane| pane.active_tab()) else {
        return false;
    };
    let tab_id = tab.id;
    if tab.graph || tab.pdf.is_some() || tab.note.is_none() || !editor_active(state, tab_id) {
        return false;
    }
    if pane != state.active_pane {
        state.set_active_pane(pane);
    }
    // Asked first, so an action that moves focus itself (`<C-w>h`, `gt`) has the last word.
    tx.focus(pane_key(pane, "editor"), true);
    if editor_key(state, tab_id, event, tx) {
        return true;
    }
    // Insert mode types a plain character the field never saw.
    let chord = event.mods.ctrl || event.mods.cmd || event.mods.logo || event.mods.alt;
    if let Key::Text(_) = &event.key
        && !chord
        && editor_inserting(state, tab_id)
    {
        if let Some(tab) = state.tab_with_id_mut(tab_id) {
            let _ = tab.editor.text.key(event, None);
        }
        state.editor_changed(tab_id, tx);
        state.editor_caret_changed(tab_id);
        state.link_complete_changed(tab_id, true);
        return true;
    }
    false
}

/// A key while the reader of pane `pane`, or a link inside it, has focus.
pub fn reading_key(state: &mut State, pane: usize, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !reading_active(state, pane) {
        return false;
    }
    let Some(key) = key_event(event) else {
        return false;
    };
    // Escape with nothing pending clears a text selection in the note before anything else.
    if key == VimKeyEvent::new(VimKey::Escape, VimMods::default())
        && state.vim.pending.is_empty()
        && tx.text_selection().is_some()
    {
        tx.clear_text_selection();
        state.vim.reading.reset();
        return true;
    }
    let outcome = state
        .vim
        .reading
        .handle_key(key, &state.settings.config.vim);
    match outcome {
        VimReadingOutcome::Ignored => {
            state.vim.pending.clear();
            false
        }
        VimReadingOutcome::Pending(keys) => {
            state.vim.context = Context::Reading;
            state.vim.pending = keys;
            true
        }
        VimReadingOutcome::Action(action) => {
            state.vim.context = Context::Reading;
            state.vim.pending.clear();
            if pane != state.active_pane {
                state.set_active_pane(pane);
            }
            reading_action(state, pane, action, tx);
            true
        }
    }
}

/// Scrolls the reader by `delta` points. A scroll asked for since the last frame is built on,
/// so a burst of `j` presses travels the sum of them rather than repeating the first.
fn reading_scroll(state: &mut State, pane: usize, delta: f32, tx: &mut Tx) {
    let live = pane_scroll(state, pane);
    let from = match state.vim.reading_scroll {
        Some((asked_pane, asked_at, target)) if asked_pane == pane && asked_at == live => target,
        _ => live,
    };
    let target = (from + delta).max(0.0);
    state.vim.reading_scroll = Some((pane, live, target));
    tx.scroll_to_y(pane_viewport(pane), target);
}

/// Where `]]` puts a heading: this far below the viewport's top.
const HEADING_LANDING: f32 = 12.0;

/// `]]` and `[[`: the next or previous heading from where the reader is scrolled now, read from
/// the layout, so a manual scroll in between counts.
fn reading_heading(state: &mut State, pane: usize, forward: bool, count: usize, tx: &mut Tx) {
    let Some(tab) = state.panes.get(pane).map(|pane| pane.active_tab()) else {
        return;
    };
    let Some(note) = &tab.note else {
        return;
    };
    let keys: Vec<String> = core_markdown::headings(&note.document)
        .into_iter()
        .map(|heading| format!("pane:{pane}:heading-{}", heading.id))
        .collect();
    if keys.is_empty() {
        return;
    }
    let viewport = pane_viewport(pane);
    let top = Rc::new(Cell::new(None::<f32>));
    let tops = Rc::new(RefCell::new(vec![None::<f32>; keys.len()]));
    {
        let top = top.clone();
        tx.read_layout(viewport.clone(), move |_: &mut State, rect, _: &mut Tx| {
            top.set(rect.map(|[_, y, _, _]| y));
        });
    }
    for (index, key) in keys.iter().enumerate() {
        let tops = tops.clone();
        tx.read_layout(key.clone(), move |_: &mut State, rect, _: &mut Tx| {
            tops.borrow_mut()[index] = rect.map(|[_, y, _, _]| y);
        });
    }
    let count = count.max(1);
    tx.read_layout(viewport.clone(), move |_: &mut State, _, tx: &mut Tx| {
        let Some(top) = top.get() else {
            return;
        };
        let tops = tops.borrow();
        let below = |y: f32| y - top > HEADING_LANDING + 1.0;
        let above = |y: f32| y - top < HEADING_LANDING - 1.0;
        let found = if forward {
            let candidates: Vec<usize> = (0..keys.len())
                .filter(|&index| tops[index].is_some_and(below))
                .collect();
            candidates.get(count - 1).or(candidates.last()).copied()
        } else {
            let candidates: Vec<usize> = (0..keys.len())
                .rev()
                .filter(|&index| tops[index].is_some_and(above))
                .collect();
            candidates.get(count - 1).or(candidates.last()).copied()
        };
        match found {
            Some(index) => tx.scroll_key_to(keys[index].clone(), HEADING_LANDING),
            None if forward => tx.scroll_to_bottom_instant(viewport),
            None => tx.scroll_to_y(viewport, 0.0),
        }
    });
}

/// Switches pane `pane` to Live Preview with the keyboard in the editor, in Insert mode: `i` and
/// `a` in the reader mean "let me type here".
fn enter_edit(state: &mut State, pane: usize, tx: &mut Tx) {
    state.set_editor_mode(pane, Mode::Live);
    let Some(tab) = state.panes.get(pane).map(|pane| pane.active_tab()) else {
        return;
    };
    let (tab_id, epoch) = (tab.id, tab.editor.epoch);
    let start_insert = state.settings.config.vim.start_in_insert_mode;
    if state.settings.config.vim.editor_motions {
        state
            .vim
            .slot(tab_id, epoch, start_insert)
            .engine
            .set_mode(VimMode::Insert);
    }
    state.vim.context = Context::Editor;
    tx.focus(pane_key(pane, "editor"), true);
}

fn reading_action(state: &mut State, pane: usize, action: VimReadingAction, tx: &mut Tx) {
    use VimReadingAction::*;
    let line = note_line(state);
    let half = (pane_height(state, pane) * state.settings.config.vim.scroll_half_page_ratio)
        .max(line * 4.0);
    let page = (pane_height(state, pane) * 0.9).max(line * 4.0);
    match action {
        ScrollDown(lines) => reading_scroll(state, pane, lines as f32 * line, tx),
        ScrollUp(lines) => reading_scroll(state, pane, -(lines as f32) * line, tx),
        HalfPageDown => reading_scroll(state, pane, half, tx),
        HalfPageUp => reading_scroll(state, pane, -half, tx),
        PageDown => reading_scroll(state, pane, page, tx),
        PageUp => reading_scroll(state, pane, -page, tx),
        ScrollTop => {
            state.vim.reading_scroll = None;
            tx.scroll_to_y(pane_viewport(pane), 0.0);
        }
        ScrollBottom => {
            state.vim.reading_scroll = None;
            tx.scroll_to_bottom_instant(pane_viewport(pane));
        }
        NextHeading(count) => reading_heading(state, pane, true, count, tx),
        PrevHeading(count) => reading_heading(state, pane, false, count, tx),
        OpenFind | OpenFindBackward => {
            state.vim.search_backward = action == OpenFindBackward;
            state.open_find(false, tx);
        }
        FindNext | FindPrev => {
            if state.find.query.text.is_empty() {
                state.open_find(false, tx);
            } else {
                let forward = (action == FindNext) != state.vim.search_backward;
                state.vim_find_step(forward, None, tx);
                state.vim.context = Context::Editor;
                tx.focus(pane_key(pane, "editor"), true);
            }
        }
        EnterEditMode => enter_edit(state, pane, tx),
        CopySelection => {
            if let Some(selected) = tx
                .text_selection()
                .map(|selection| selection.text().to_owned())
                .filter(|selected| !selected.is_empty())
            {
                tx.copy(selected);
                state.show_notice(t(Msg::VimCopied).to_owned());
            }
        }
        GoBack => state.go_back(pane, tx),
        GoForward => state.go_forward(pane, tx),
        NextTab => state.cycle_tab(pane, 1, tx),
        PrevTab => state.cycle_tab(pane, -1, tx),
        CloseTab => state.close_active_tab(tx),
        FocusExplorer => focus_explorer(state, tx),
        FocusPaneLeft => focus_left(state, tx),
        FocusPaneRight => focus_right(state, tx),
        CyclePane => cycle_pane(state, tx),
        QuickSwitcher => crate::commands::run(state, core_config::commands::QUICK_SWITCHER, tx),
    }
}

// ---------------------------------------------------------------------------------------------
// File explorer

/// A key while an explorer row has focus. Registered on the tree, so it runs before the tree's
/// arrows, Return and typeahead; keys Vim does not bind keep those.
pub fn nav_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.navigation_motions) || blocked(state) {
        return false;
    }
    let Some(focused) = tx
        .focused()
        .and_then(|key| key.strip_prefix("tree:"))
        .map(str::to_owned)
    else {
        return false;
    };
    let Some(key) = key_event(event) else {
        return false;
    };
    match state.vim.nav.handle_key(key, &state.settings.config.vim) {
        VimNavOutcome::Ignored => {
            state.vim.pending.clear();
            false
        }
        VimNavOutcome::Pending(keys) => {
            state.vim.context = Context::Nav;
            state.vim.pending = keys;
            true
        }
        VimNavOutcome::Action(action) => {
            state.vim.context = Context::Nav;
            state.vim.pending.clear();
            nav_action(state, &focused, action, tx);
            true
        }
    }
}

/// Puts the keyboard on the explorer row for `path`. The tree only builds the rows near its
/// viewport, so the row is revealed first and focused once it is mounted.
fn focus_row(path: &str, tx: &mut Tx) {
    let key = format!("tree:{path}");
    tx.scroll_into_view_in(crate::sidebar::TREE_SCROLL, key.clone());
    tx.focus_when_shown(key, true);
}

/// `j` or `k` with the explorer's frame focused (its panel tab, or the tree itself after a
/// click between rows): the keyboard lands on the open note's row, or the first one.
fn explorer_frame_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.navigation_motions) || blocked(state) {
        return false;
    }
    if !matches!(key_event(event).and_then(plain_char), Some('j' | 'k')) {
        return false;
    }
    let rows = crate::sidebar::visible_entries(state);
    let target = state
        .active_path()
        .filter(|path| rows.iter().any(|(row, _)| row == path))
        .map(str::to_owned)
        .or_else(|| rows.first().map(|(path, _)| path.clone()));
    let Some(target) = target else {
        return false;
    };
    state.vim.context = Context::Nav;
    focus_row(&target, tx);
    true
}

/// Opens the note on `path` in the active pane (or a new tab) and puts the keyboard in it.
fn open_note(state: &mut State, path: &str, new_tab: bool, tx: &mut Tx) {
    state.open_path(path, new_tab, tx);
    focus_note(state, state.active_pane, tx);
}

fn nav_action(state: &mut State, focused: &str, action: VimNavAction, tx: &mut Tx) {
    use VimNavAction::*;
    let rows = crate::sidebar::visible_entries(state);
    let position = rows.iter().position(|(path, _)| path == focused);
    let is_dir = state
        .tree_index
        .node(focused)
        .is_some_and(|node| node.is_dir);
    let page = ((viewport_height(state) * state.settings.config.vim.scroll_half_page_ratio)
        / tree_row_height(state))
    .max(1.0) as usize;
    let step = |delta: isize| -> Option<&str> {
        if rows.is_empty() {
            return None;
        }
        let from = position.unwrap_or(0) as isize;
        let to = (from + delta).clamp(0, rows.len() as isize - 1) as usize;
        Some(rows[to].0.as_str())
    };
    match action {
        MoveDown(count) => {
            if let Some(path) = step(count as isize) {
                focus_row(path, tx);
            }
        }
        MoveUp(count) => {
            if let Some(path) = step(-(count as isize)) {
                focus_row(path, tx);
            }
        }
        HalfPageDown => {
            if let Some(path) = step(page as isize) {
                focus_row(path, tx);
            }
        }
        HalfPageUp => {
            if let Some(path) = step(-(page as isize)) {
                focus_row(path, tx);
            }
        }
        First => {
            if let Some((path, _)) = rows.first() {
                focus_row(path, tx);
            }
        }
        Last => {
            if let Some((path, _)) = rows.last() {
                focus_row(path, tx);
            }
        }
        CollapseOrParent => {
            if is_dir && state.expanded.remove(focused) {
                return;
            }
            if let Some(parent) = state
                .tree_index
                .node(focused)
                .and_then(|node| node.parent.clone())
            {
                focus_row(&parent, tx);
            }
        }
        ExpandOrOpen => {
            if is_dir {
                if state.expanded.insert(focused.to_owned()) {
                    return;
                }
                if let Some(child) = state
                    .tree_index
                    .node(focused)
                    .and_then(|node| node.first_child.clone())
                {
                    focus_row(&child, tx);
                }
            } else {
                open_note(state, focused, false, tx);
            }
        }
        Open => {
            if is_dir {
                state.toggle_folder(focused);
            } else {
                open_note(state, focused, false, tx);
            }
        }
        Preview => {
            if is_dir {
                state.toggle_folder(focused);
            } else {
                state.open_path(focused, false, tx);
                state.vim.context = Context::Nav;
            }
            // Asked last, so the keyboard stays on this row whatever the open asked for.
            focus_row(focused, tx);
        }
        OpenInNewTab => {
            if !is_dir {
                open_note(state, focused, true, tx);
            }
        }
        NewNote => state.new_note(tx),
        Rename => state.begin_rename(tx),
        Delete => state.begin_delete(tx),
        ExpandAll => crate::sidebar::expand_all_folders(state),
        CollapseAll => {
            state.expanded.clear();
            // The focused row may now be hidden: keep the keyboard on its top-level folder.
            let top = focused.split('/').next().unwrap_or(focused).to_owned();
            if top != focused && state.tree_index.node(&top).is_some() {
                focus_row(&top, tx);
            }
        }
        FocusNote => focus_pane(state, state.active_pane, tx),
        NextTab => state.cycle_tab(state.active_pane, 1, tx),
        PrevTab => state.cycle_tab(state.active_pane, -1, tx),
        GoBack => state.go_back(state.active_pane, tx),
        GoForward => state.go_forward(state.active_pane, tx),
        OpenSearch => {
            state.open_sidebar();
            state.sidebar_panel = crate::sidebar::Panel::Search;
            tx.focus_when_shown("search-input", true);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Side panel lists: the right sidebar (outline, backlinks, outgoing links, tags) and bookmarks

/// A list beside the note that `j` and `k` walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Right,
    Bookmarks,
}

thread_local! {
    /// The focusable rows each list drew in the last build, top to bottom. Views take `&State`,
    /// so they note their rows here as they build them; a list is cleared when its view starts.
    static LISTS: RefCell<[Vec<String>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) };
}

/// Starts `list`'s row index afresh, at the top of its view.
pub fn list_begin(list: List) {
    LISTS.with(|lists| lists.borrow_mut()[list as usize].clear());
}

/// Notes a focusable row of `list`, in drawing order, and returns its key.
pub fn list_row(list: List, key: impl Into<String>) -> String {
    let key = key.into();
    LISTS.with(|lists| lists.borrow_mut()[list as usize].push(key.clone()));
    key
}

fn list_keys(list: List) -> Vec<String> {
    LISTS.with(|lists| lists.borrow()[list as usize].clone())
}

/// The side list `focused` sits in, when it is one of its rows or (for the right sidebar) one
/// of its view tabs.
fn side_list(tx: &Tx, focused: &str) -> Option<List> {
    if tx.focus_within("right-sidebar") {
        let row = list_keys(List::Right).iter().any(|key| key == focused);
        return (row || tx.focus_within("right-tablist")).then_some(List::Right);
    }
    if tx.focus_within("bookmarks:panel")
        && list_keys(List::Bookmarks).iter().any(|key| key == focused)
    {
        return Some(List::Bookmarks);
    }
    None
}

/// Vim's list motions in a side panel: `j`/`k` move, `gg`/`G` jump to the ends, `Esc` and
/// `<C-w>` (`h` from the right sidebar, `l` from bookmarks, `w` from either) go back to the note.
/// Return, Space and the arrows keep pressing and walking rows as they do without Vim.
fn list_key(state: &mut State, list: List, focused: &str, event: &KeyEvent, tx: &mut Tx) -> bool {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.navigation_motions) || blocked(state) {
        return false;
    }
    let Some(key) = key_event(event) else {
        state.vim.list_pending = None;
        return false;
    };
    let rows = list_keys(list);
    let position = rows.iter().position(|row| row == focused);
    let pending = state.vim.list_pending.take();
    let go = |index: usize, state: &mut State, tx: &mut Tx| {
        if let Some(target) = rows.get(index) {
            state.vim.context = Context::Nav;
            tx.focus(target.clone(), true);
            tx.scroll_into_view(target.clone());
        }
    };
    let back_to_note = |state: &mut State, tx: &mut Tx| {
        let pane = state.active_pane;
        focus_pane(state, pane, tx);
    };
    match pending {
        Some('w') => {
            match plain_char(key) {
                Some('w') => back_to_note(state, tx),
                Some('h') if list == List::Right => back_to_note(state, tx),
                Some('l') if list == List::Bookmarks => back_to_note(state, tx),
                _ => {}
            }
            return true;
        }
        Some('g') => {
            if plain_char(key) == Some('g') {
                go(0, state, tx);
            }
            return true;
        }
        _ => {}
    }
    if key == VimKeyEvent::new(VimKey::Escape, VimMods::default()) {
        back_to_note(state, tx);
        return true;
    }
    if is_ctrl(key, 'w') {
        state.vim.list_pending = Some('w');
        return true;
    }
    match plain_char(key) {
        Some('j') => go(
            position.map_or(0, |at| (at + 1).min(rows.len().saturating_sub(1))),
            state,
            tx,
        ),
        Some('k') => go(position.map_or(0, |at| at.saturating_sub(1)), state, tx),
        Some('G') => go(rows.len().saturating_sub(1), state, tx),
        Some('g') => state.vim.list_pending = Some('g'),
        _ => return false,
    }
    true
}

/// An explorer row's height for paging: `Theme::tree_row_height` at the interface font size.
fn tree_row_height(state: &State) -> f32 {
    let size = state.settings.config.appearance.ui_font_size;
    ((size * crate::theme::UI_LINE / crate::theme::UI_SIZE).round() + 8.0)
        .max(crate::theme::TREE_ROW_HEIGHT)
}

// ---------------------------------------------------------------------------------------------
// Commands and the status badge

/// `editor:toggle-vim`: turns Vim on or off for the vault and starts every engine afresh.
pub fn toggle(state: &mut State, tx: &mut Tx) {
    let next = !state.settings.config.vim.enabled;
    state.set_setting(&["vim", "enabled"], next.into(), |config| {
        config.vim.enabled = next;
    });
    let start_insert = state.settings.config.vim.start_in_insert_mode;
    state.vim.reset(start_insert);
    state.show_notice(
        t(if next {
            Msg::VimEnabled
        } else {
            Msg::VimDisabled
        })
        .to_owned(),
    );
    let _ = tx;
}

/// The commands Vim adds to the palette and the hotkeys page.
pub fn commands() -> Vec<crate::commands::Command> {
    vec![crate::commands::Command::new(
        core_config::commands::TOGGLE_VIM,
        "Toggle Vim mode",
        toggle,
    )]
}

/// What the badge says: the mode, and the keys of an unfinished command.
pub fn indicator(state: &State) -> Option<(String, Tone)> {
    let vim = &state.settings.config.vim;
    if !(vim.enabled && vim.show_mode_indicator) {
        return None;
    }
    let tab = state.panes.get(state.active_pane)?.active_tab();
    let (label, tone, pending) = match state.vim.context {
        Context::Nav if vim.navigation_motions => {
            (t(Msg::VimModeNav), Tone::Quiet, state.vim.pending.as_str())
        }
        _ if tab.note.is_some() && tab.editor.mode.is_editable() && vim.editor_motions => {
            let mode = state.vim.editor_mode(tab.id, vim.start_in_insert_mode);
            let pending = state
                .vim
                .editors
                .get(&tab.id)
                .map_or("", |slot| slot.pending.as_str());
            let (label, tone) = match mode {
                VimMode::Normal => (Msg::VimModeNormal, Tone::Normal),
                VimMode::Insert => (Msg::VimModeInsert, Tone::Insert),
                VimMode::Visual => (Msg::VimModeVisual, Tone::Visual),
                VimMode::VisualLine => (Msg::VimModeVisualLine, Tone::Visual),
                VimMode::Replace => (Msg::VimModeReplace, Tone::Replace),
            };
            (t(label), tone, pending)
        }
        _ if tab.note.is_some() && tab.editor.mode == Mode::Reading && vim.reading_motions => {
            (t(Msg::VimModeRead), Tone::Quiet, state.vim.pending.as_str())
        }
        _ => (t(Msg::VimModeVim), Tone::Quiet, ""),
    };
    let mut text = label.to_owned();
    if !pending.is_empty() {
        text.push_str(" · ");
        text.push_str(pending);
    }
    Some((text, tone))
}

/// The badge's tint, one per family of modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Insert,
    Visual,
    Replace,
    Quiet,
}

/// The mode badge at the start of the status bar. Pressing it opens Settings → Vim.
pub fn badge(theme: &Theme, state: &State) -> Option<El> {
    let (label, tone) = indicator(state)?;
    let ink = match tone {
        Tone::Normal => theme.accent,
        Tone::Insert => theme.added(),
        Tone::Visual => theme.warning,
        Tone::Replace => theme.text_error,
        Tone::Quiet => theme.text_muted,
    };
    Some(
        row()
            .key("status-vim")
            .role("button")
            .label(crate::i18n::fill(Msg::VimModeBadge, &label))
            .help(t(Msg::VimOpenSettings))
            .help_above()
            .focusable(true)
            .press_on_return()
            .h(theme.status_height() - 6.0)
            .px(6.0)
            .items_center()
            .radius(4.0)
            .fill(ink.alpha(0.16))
            .border(1.0, ink.alpha(0.35))
            .hover_group_pointer()
            .hover_fill(ink.alpha(0.26))
            .press_scale(0.97)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                state.open_settings(tx);
                state.select_page(crate::settings::Page::Vim, tx);
            })
            .child(
                text(label)
                    .font(
                        rune::TextStyle {
                            weight: 650.0,
                            ..theme.status()
                        }
                        .tracking(0.4),
                    )
                    .color(ink)
                    .nowrap(),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn event(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key, mods }
    }

    #[test]
    fn rune_keys_become_vim_notation() {
        let plain = key_event(&KeyEvent::from(Key::Text("j".into()))).unwrap();
        assert_eq!(plain.to_string(), "j");
        let shifted = key_event(&event(
            Key::Text("G".into()),
            Mods {
                shift: true,
                ..Mods::default()
            },
        ))
        .unwrap();
        assert_eq!(shifted.to_string(), "G");
        // Ctrl+D off macOS: the primary modifier with Ctrl.
        let ctrl_d = key_event(&event(
            Key::Command('d'),
            Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        ))
        .unwrap();
        assert_eq!(ctrl_d.to_string(), "<C-d>");
        // Ctrl+D on macOS arrives as text with Ctrl.
        let mac_ctrl = key_event(&event(
            Key::Text("d".into()),
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        ))
        .unwrap();
        assert_eq!(mac_ctrl.to_string(), "<C-d>");
        let escape = key_event(&KeyEvent::from(Key::Escape)).unwrap();
        assert_eq!(escape.to_string(), "<Esc>");
        assert!(key_event(&KeyEvent::from(Key::Function(5))).is_none());
    }

    #[test]
    fn headings_skip_fenced_code() {
        let body = "# One\ntext\n```\n# not\n```\n## Two\n#hashtag\n";
        let starts = heading_starts(body);
        assert_eq!(starts.len(), 2);
        assert_eq!(&body[starts[1]..starts[1] + 6], "## Two");
    }

    #[test]
    fn line_moves_keep_the_column() {
        let body = "abcd\nxy\nlonger line\n";
        assert_eq!(move_lines(body, 2, 1), 7);
        assert_eq!(move_lines(body, 2, 2), 10);
        assert_eq!(move_lines(body, 10, -2), 2);
        assert_eq!(move_lines(body, 0, -5), 0);
    }
}
