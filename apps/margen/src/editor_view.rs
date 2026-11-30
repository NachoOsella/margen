//! Live preview: one editable Markdown surface over the note source.
//!
//! Rune's `TextEdit` owns the text, the caret and the undo history: typing, IME, selection and
//! clipboard stay native, and Markdown commands are applied as a single `TextEdit::undo_group`,
//! so there is exactly one undo history. `core_editor` mirrors the text to decorate it: the
//! `Decorator` reports per-line style spans and the markers to conceal, and `Command` implements
//! list continuation, indentation, inline toggles and line moves.
//!
//! Syntax markers cannot be hidden in a Rune text field (a `Span` can restyle but not remove
//! bytes), so a marker that is concealed on every other line draws in `text_faint` while the caret
//! is on its line, and in `text_faint` always. That is the documented gap against Obsidian.
//!
//! The frontmatter is not editable: the reading view's Properties block draws above the field and
//! the raw YAML bytes are kept aside and written back untouched.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::Duration;

use core_editor::{Buffer, Command, Decorator, EditSpan, Editor, Selection, Selections, Syntax};
use core_markdown::{char_count, parse, word_count};
use rune::{Color, El, Key, KeyEvent, LineFill, Mods, Span, TextEdit, Tx, col, text_input};

use crate::reading;
use crate::save::{self, SaveJob, SaveMessage, SaveResult};
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::{State, Tab, pane_key, pane_viewport};

/// How long after the last edit the note is written.
pub const SAVE_DEBOUNCE: f64 = 0.3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Editable live preview. The default, as in Obsidian.
    Live,
    /// The rendered reading view.
    Reading,
}

/// Per-tab editor state. Created empty with the tab and loaded when a note arrives.
pub struct EditorTab {
    pub path: String,
    pub mode: Mode,
    pub text: TextEdit,
    pub dirty: bool,
    pub conflict: bool,
    pub words: usize,
    pub chars: usize,
    /// Hash of the content last read from or written to disk.
    disk_hash: u64,
    /// Monotonic edit counter, so a save result knows whether newer edits exist.
    revision: u64,
    /// Request id of the save in flight, or 0.
    in_flight: u64,
    save_due: Option<f64>,
    /// The last save failed. Autosave waits for the next edit instead of retrying every poll.
    save_failed: bool,
    prefix: String,
    buffer: Buffer,
    decorator: RefCell<Decorator>,
    pending_edit: Cell<Option<EditSpan>>,
}

impl EditorTab {
    pub fn empty() -> Self {
        Self {
            path: String::new(),
            mode: Mode::Live,
            text: TextEdit::new(""),
            dirty: false,
            conflict: false,
            words: 0,
            chars: 0,
            disk_hash: save::content_hash(""),
            revision: 0,
            in_flight: 0,
            save_due: None,
            save_failed: false,
            prefix: String::new(),
            buffer: Buffer::new(""),
            decorator: RefCell::new(Decorator::new()),
            pending_edit: Cell::new(None),
        }
    }

    /// Loads `note` into the editor: the frontmatter bytes are kept aside and only the body is
    /// editable.
    pub fn load(&mut self, note: &LoadedNote) {
        let start = note
            .document
            .frontmatter
            .as_ref()
            .map_or(0, |span| span.end.min(note.source.len()));
        self.prefix = note.source[..start].to_owned();
        let body = &note.source[start..];
        self.path = note.path.clone();
        self.text = TextEdit::new(body);
        self.text.set_caret(0);
        self.buffer = Buffer::new(body);
        *self.decorator.get_mut() = Decorator::new();
        self.pending_edit.set(None);
        self.disk_hash = save::content_hash(&note.source);
        self.dirty = false;
        self.conflict = false;
        self.revision = 0;
        self.in_flight = 0;
        self.save_due = None;
        self.save_failed = false;
        self.words = word_count(body);
        self.chars = char_count(body);
    }

    pub fn body(&self) -> &str {
        &self.text.text
    }

    /// The whole file: untouched frontmatter bytes followed by the edited body.
    pub fn source(&self) -> String {
        let mut source = String::with_capacity(self.prefix.len() + self.body().len());
        source.push_str(&self.prefix);
        source.push_str(self.body());
        source
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.words, self.chars)
    }

    /// Mirrors a change the text field already applied into the decoration buffer.
    fn on_change(&mut self, now: f64) {
        let EditorTab {
            text,
            buffer,
            pending_edit,
            revision,
            dirty,
            words,
            chars,
            save_due,
            save_failed,
            ..
        } = self;
        let new = &text.text;
        if buffer.text() == *new {
            return;
        }
        let old = buffer.text();
        let Some((start, old_end, new_end)) = changed_range(&old, new) else {
            return;
        };
        let inserted = new[start..new_end].to_owned();
        let old_lines = buffer.line_count();
        let first_line = buffer.byte_to_line(start);
        buffer.replace(start..old_end, &inserted);
        let last_line = buffer.byte_to_line(start + inserted.len());
        let span = EditSpan {
            first_line,
            last_line,
            line_delta: buffer.line_count() as isize - old_lines as isize,
        };
        let span = match pending_edit.get() {
            None => span,
            // Several edits before one render: the cache cannot describe them at once.
            Some(_) => EditSpan::whole(buffer.line_count()),
        };
        pending_edit.set(Some(span));
        *revision += 1;
        *dirty = true;
        *words = word_count(new);
        *chars = char_count(new);
        *save_due = Some(now + SAVE_DEBOUNCE);
        *save_failed = false;
    }

    /// Runs a Markdown command from `core_editor` and applies the result as one undo step.
    fn apply(&mut self, command: Command, now_ms: u64) -> bool {
        let old = self.text.text.clone();
        let mut editor = Editor::new(&old);
        let (anchor, head) = self.text.range();
        let selections = if anchor == head {
            Selections::caret(head)
        } else {
            Selections::new(vec![Selection::new(anchor, head)])
        };
        editor.set_selections(selections);
        if !editor.apply(command, now_ms) {
            return false;
        }
        let new = editor.text();
        let (anchor, head) = {
            let selection = editor.selections().primary();
            (selection.anchor, selection.head)
        };
        let Some((start, old_end, new_end)) = changed_range(&old, &new) else {
            return false;
        };
        let inserted = new[start..new_end].to_owned();
        let removed = old_end - start;
        self.text.undo_group(|text| {
            text.set_selection(start, start + removed);
            text.insert(&inserted);
            text.set_selection(anchor, head);
        });
        true
    }

    fn caret_on_heading(&mut self, needle: &str) {
        let body = self.text.text.clone();
        if let Some(at) = body.find(needle) {
            let line = body[..at].matches('\n').count();
            let start = body[..at].rfind('\n').map_or(0, |index| index + 1);
            let _ = line;
            self.text.set_caret(start);
        }
        self.text.focused = true;
    }
}

fn changed_range(old: &str, new: &str) -> Option<(usize, usize, usize)> {
    if old == new {
        return None;
    }
    let max = old.len().min(new.len());
    let mut start = 0;
    while start < max && old.as_bytes()[start] == new.as_bytes()[start] {
        start += 1;
    }
    while start > 0 && (!old.is_char_boundary(start) || !new.is_char_boundary(start)) {
        start -= 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - start
        && suffix < new.len() - start
        && old.as_bytes()[old.len() - 1 - suffix] == new.as_bytes()[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix))
    {
        suffix -= 1;
    }
    Some((start, old.len() - suffix, new.len() - suffix))
}

fn active_lines(range: (usize, usize), buffer: &Buffer) -> BTreeSet<usize> {
    BTreeSet::from([buffer.byte_to_line(range.1.max(range.0))])
}

impl State {
    fn tab_position(&self, id: u64) -> Option<(usize, usize)> {
        for (pane, pane_state) in self.panes.iter().enumerate() {
            if let Some(tab) = pane_state.tabs.iter().position(|tab| tab.id == id) {
                return Some((pane, tab));
            }
        }
        None
    }

    pub fn tab_with_id(&self, id: u64) -> Option<&Tab> {
        let (pane, tab) = self.tab_position(id)?;
        self.panes[pane].tabs.get(tab)
    }

    pub fn tab_with_id_mut(&mut self, id: u64) -> Option<&mut Tab> {
        let (pane, tab) = self.tab_position(id)?;
        self.panes[pane].tabs.get_mut(tab)
    }

    /// The active tab's editor, when it holds a note.
    pub fn active_editor(&self) -> Option<&EditorTab> {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .map(|tab| &tab.editor)
            .filter(|editor| !editor.path.is_empty())
    }

    pub fn active_mode(&self) -> Mode {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .map_or(Mode::Live, |tab| tab.editor.mode)
    }

    fn editor_text_mut(&mut self, id: u64) -> &mut TextEdit {
        match self.tab_position(id) {
            Some((pane, tab)) => &mut self.panes[pane].tabs[tab].editor.text,
            None => &mut self.scratch,
        }
    }

    /// Reloads editors whose note changed (a tab that opened another note, or a test fixture).
    pub fn sync_editors(&mut self) -> bool {
        let mut changed = false;
        for pane in &mut self.panes {
            for tab in &mut pane.tabs {
                let path = tab.note.as_ref().map(|note| note.path.as_str());
                let matches = match path {
                    Some(path) => tab.editor.path == path,
                    None => tab.editor.path.is_empty(),
                };
                if matches {
                    continue;
                }
                match &tab.note {
                    Some(note) => tab.editor.load(note),
                    None => tab.editor = EditorTab::empty(),
                }
                changed = true;
            }
        }
        changed
    }

    pub fn set_editor_mode(&mut self, pane: usize, mode: Mode) {
        let Some(tab) = self
            .panes
            .get_mut(pane)
            .and_then(|pane| pane.tabs.get_mut(pane.active))
        else {
            return;
        };
        if tab.editor.mode == mode {
            return;
        }
        if mode == Mode::Reading
            && let Some(note) = &mut tab.note
            && !tab.editor.path.is_empty()
        {
            let source = tab.editor.source();
            note.source = source;
            note.document = parse(&note.source);
        }
        tab.editor.mode = mode;
    }

    pub fn toggle_editor_mode(&mut self, pane: usize, tx: &mut Tx) {
        let mode = match self
            .panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
        {
            Some(tab) => tab.editor.mode,
            None => return,
        };
        let next = if mode == Mode::Live {
            Mode::Reading
        } else {
            Mode::Live
        };
        self.set_editor_mode(pane, next);
        if next == Mode::Reading {
            tx.focus(pane_viewport(pane), true);
        }
    }

    /// The caret moved or the field was edited through Rune's own input path.
    pub fn editor_changed(&mut self, id: u64, tx: &mut Tx) {
        let now = tx.clock();
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.on_change(now);
            if let Some(due) = tab.editor.save_due {
                tx.wake_after(Duration::from_secs_f64((due - now).max(0.001)));
            }
        }
    }

    /// Captures the tab's buffer and starts an off-thread atomic save, or writes it inline in a
    /// synchronous (headless or test) state.
    pub fn save_tab(&mut self, id: u64) -> bool {
        let Some(tab) = self.tab_with_id(id) else {
            return false;
        };
        if !tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight != 0 {
            return false;
        }
        let Some(note) = &tab.note else {
            return false;
        };
        let content = tab.editor.source();
        let revision = tab.editor.revision;
        let expected = tab.editor.disk_hash;
        let path = note.path.clone();
        let request = self.allocate_save_request();
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.in_flight = request;
            tab.editor.save_due = None;
        }
        let job = SaveJob {
            tab_id: id,
            request,
            revision,
            path: path.clone(),
            content,
            expected,
        };
        if self.is_sync() {
            let result = save::save_blocking(self.vault_root(), &job);
            let content = job.content;
            apply_save_message(
                self,
                SaveMessage {
                    tab_id: id,
                    request,
                    revision,
                    path,
                    result: match result {
                        SaveResult::Saved { hash, .. } => SaveResult::Saved { hash, content },
                        other => other,
                    },
                },
                None,
            );
        } else {
            self.saver().start(self.vault_root().to_path_buf(), job);
        }
        true
    }

    /// Starts a save for every dirty tab: on tab close, note switch and quit.
    pub fn flush_tabs(&mut self) {
        let ids: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .filter(|tab| tab.editor.dirty && !tab.editor.conflict)
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            if self.save_tab(id) {
                // The index follows the buffer even if the tab is about to disappear.
                if let Some(tab) = self.tab_with_id(id)
                    && let Some(note) = &tab.note
                {
                    let source = tab.editor.source();
                    let path = note.path.clone();
                    let _ = (source, path);
                }
            }
        }
    }

    /// Writes every dirty buffer from the UI thread. Runs only while closing, when no frame can
    /// wait on a task.
    pub fn flush_tabs_blocking(&mut self) {
        let ids: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .filter(|tab| tab.editor.dirty && !tab.editor.conflict)
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            let Some(tab) = self.tab_with_id(id) else {
                continue;
            };
            let Some(note) = &tab.note else {
                continue;
            };
            let job = SaveJob {
                tab_id: id,
                request: 0,
                revision: tab.editor.revision,
                path: note.path.clone(),
                content: tab.editor.source(),
                expected: tab.editor.disk_hash,
            };
            let result = save::save_blocking(self.vault_root(), &job);
            apply_save_message(
                self,
                SaveMessage {
                    tab_id: id,
                    request: 0,
                    revision: job.revision,
                    path: job.path,
                    result,
                },
                None,
            );
        }
    }

    pub fn editor_due_saves(&self, now: f64) -> (Vec<u64>, Option<f64>) {
        let mut due = Vec::new();
        let mut soon = f64::INFINITY;
        for pane in &self.panes {
            for tab in &pane.tabs {
                let editor = &tab.editor;
                if !editor.dirty
                    || editor.conflict
                    || editor.save_failed
                    || editor.in_flight != 0
                {
                    continue;
                }
                match editor.save_due {
                    Some(at) if at <= now => due.push(tab.id),
                    Some(at) => soon = soon.min(at),
                    None => due.push(tab.id),
                }
            }
        }
        (due, soon.is_finite().then_some(soon))
    }
}

fn apply_save_message(state: &mut State, message: SaveMessage, tx: Option<&mut Tx>) -> bool {
    let SaveMessage {
        tab_id,
        request,
        revision,
        path,
        result,
    } = message;
    let Some(tab) = state.tab_with_id_mut(tab_id) else {
        return false;
    };
    if tab.editor.in_flight != request && request != 0 {
        return false;
    }
    tab.editor.in_flight = 0;
    match result {
        SaveResult::Saved { hash, content } => {
            tab.editor.disk_hash = hash;
            if tab.editor.revision == revision {
                tab.editor.dirty = false;
                tab.editor.save_due = None;
            }
            state.upsert_index(&path, &content);
            true
        }
        SaveResult::Conflict => {
            tab.editor.conflict = true;
            tab.editor.save_due = None;
            state.show_notice(crate::i18n::fill(crate::i18n::Msg::SaveConflict, &path));
            true
        }
        SaveResult::Failed(error) => {
            tab.editor.save_due = None;
            tab.editor.save_failed = true;
            let _ = tx;
            state.show_notice(format!(
                "{}: {error}",
                crate::i18n::fill(crate::i18n::Msg::CouldNotSave, &path)
            ));
            true
        }
    }
}

fn heading_size(level: u8) -> f32 {
    match level {
        1 => theme::h1().size,
        2 => theme::h2().size,
        3 => theme::h3().size,
        4 => theme::h4().size,
        5 => theme::h5().size,
        _ => theme::h6().size,
    }
}

/// Styled spans, strike ranges and line fills for one editor.
type Decorations = (Vec<Span>, Vec<(usize, usize, Option<Color>)>, Vec<LineFill>);

/// The spans, strike ranges and line fills for one editor: `core_editor` decorations mapped
/// onto Rune's byte offsets, with concealed markers drawn faint instead of hidden.
fn decorate(theme: &Theme, state: &State, note: &LoadedNote, editor: &EditorTab) -> Decorations {
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    let mut fills = Vec::new();
    let active = active_lines(editor.text.range(), &editor.buffer);
    let mut decorator = editor.decorator.borrow_mut();
    let lines = match editor.pending_edit.take() {
        Some(edit) => decorator.decorate_after_edit(&editor.buffer, &active, edit),
        None => decorator.decorate_active(&editor.buffer, &active),
    };
    for line in lines {
        let base = editor.buffer.line_start(line.line);
        let end = editor.buffer.line_end(line.line);
        if line.in_code {
            if end > base {
                fills.push(LineFill::new(base, end).bg(theme.code_bg).radius(0.0));
            }
            spans.push(
                Span::new(base, end)
                    .mono()
                    .size(14.0)
                    .color(theme.text_normal),
            );
        } else if line
            .spans
            .iter()
            .any(|styled| matches!(styled.syntax, Syntax::Quote))
            && end > base
        {
            fills.push(LineFill::new(base, end).left_bar(2.0, theme.text_faint));
        }
        for styled in &line.spans {
            let start = base + styled.range.start;
            let stop = base + styled.range.end;
            if start >= stop {
                continue;
            }
            let span = match styled.syntax {
                Syntax::Heading(level) => Span::new(start, stop)
                    .size(heading_size(level))
                    .weight(600.0),
                Syntax::Bold => Span::new(start, stop).weight(600.0),
                Syntax::Italic => Span::new(start, stop).italic(),
                Syntax::Strike => {
                    strikes.push((start, stop, Some(theme.text_muted)));
                    continue;
                }
                Syntax::InlineCode => Span::new(start, stop)
                    .mono()
                    .size(14.0)
                    .color(theme.text_normal)
                    .bg(theme.code_bg, 2.0),
                Syntax::Highlight => Span::new(start, stop).bg(theme.accent.alpha(0.18), 2.0),
                Syntax::Link => Span::new(start, stop)
                    .color(theme.link)
                    .underline(theme.link),
                Syntax::Tag => Span::new(start, stop)
                    .color(theme.accent)
                    .bg(theme.accent.alpha(0.10), 3.0),
                Syntax::WikiLink => {
                    let target = editor.buffer.slice(start..stop);
                    let resolved = state.resolve_link(&note.path, &target).is_some();
                    let color = if resolved {
                        theme.link
                    } else {
                        theme.text_muted
                    };
                    Span::new(start, stop).color(color).underline(color)
                }
                Syntax::ListMarker => Span::new(start, stop).color(theme.text_muted),
                Syntax::Quote => Span::new(start, stop).color(theme.text_faint),
                Syntax::Task { .. } => Span::new(start, stop).color(theme.text_faint),
            };
            spans.push(span);
        }
        for range in &line.conceal {
            let start = base + range.start;
            let stop = base + range.end;
            if start < stop {
                // Rune cannot remove bytes from an editable field, so a hidden marker keeps its
                // space and turns faint; the active line reveals it at normal weight.
                spans.push(Span::new(start, stop).color(theme.text_faint));
            }
        }
    }
    (spans, strikes, fills)
}

/// The live preview: the inline title, the Properties block and the editable body.
pub fn view(theme: &Theme, state: &State, pane: usize, note: &LoadedNote, tab: &Tab) -> El {
    let editor = &tab.editor;
    let (spans, strikes, fills) = decorate(theme, state, note, editor);
    let links = reading::LinkSeq::default();
    let mut content = col()
        .key(pane_key(pane, "note-content"))
        .w_full()
        .pb(96.0)
        .gap(12.0);
    if theme.readable_line_length {
        content = content.max_w(theme.readable_width);
    }
    content = content.child(reading::title(theme, pane, note));
    if !note.document.properties.is_empty() {
        content = content.child(reading::properties(theme, state, pane, note, &links));
    }
    let key = pane_key(pane, "editor");
    let tab_id = tab.id;
    let press_key = key.clone();
    let field = text_input(&editor.text, theme.note(400.0))
        .key(key)
        .role("textbox")
        .label(format!("{} editor", vault::note_title(&note.path)))
        .w_full()
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.25))
        .spans(spans)
        .strikes(strikes)
        .line_fills(fills)
        .on_edit(move |state: &mut State| state.editor_text_mut(tab_id))
        .on_input_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            input_key(state, tab_id, event, tx)
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| state.editor_changed(tab_id, tx))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            let _ = press(state, tab_id, &press_key, tx);
        });
    content.child(field)
}

fn primary(mods: Mods) -> bool {
    mods.cmd || mods.ctrl
}

/// Obsidian's Markdown commands, in the order the field sees the key.
fn command_for(event: &KeyEvent) -> Option<Command> {
    let mods = event.mods;
    let primary = primary(mods);
    match &event.key {
        Key::Enter if primary && !mods.alt => Some(Command::ToggleTask),
        Key::Enter if !primary && !mods.alt => Some(Command::Enter),
        Key::Tab if !primary && !mods.alt => Some(if mods.shift {
            Command::Outdent
        } else {
            Command::Indent
        }),
        Key::Up if mods.alt && !primary => Some(Command::MoveLineUp),
        Key::Down if mods.alt && !primary => Some(Command::MoveLineDown),
        Key::Command(character) if primary => match character.to_ascii_lowercase() {
            'b' => Some(Command::ToggleBold),
            'i' => Some(Command::ToggleItalic),
            'k' if mods.shift => Some(Command::ToggleInlineCode),
            'k' => Some(Command::InsertLink),
            _ => None,
        },
        _ => None,
    }
}

fn input_key(state: &mut State, tab_id: u64, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(command) = command_for(event) else {
        return false;
    };
    let Some(tab) = state.tab_with_id_mut(tab_id) else {
        return false;
    };
    if tab.editor.mode != Mode::Live {
        return false;
    }
    let now_ms = (tx.clock() * 1000.0) as u64;
    // A mapped key is consumed even when the command is a no-op, so Rune never moves focus or
    // submits the field instead.
    let _ = tab.editor.apply(command, now_ms);
    true
}

/// Mod+click on a `[[wikilink]]` follows it; a plain press falls through to caret placement.
fn press(_state: &mut State, tab_id: u64, key: &str, tx: &mut Tx) -> bool {
    if !primary(tx.mods()) {
        return false;
    }
    let Some(point) = tx.press_point() else {
        return false;
    };
    let (x, y) = (point.window_x, point.window_y);
    tx.text_offset_at(key, x, y, move |state: &mut State, at, tx| {
        if let Some(at) = at {
            follow_wikilink(state, tab_id, at, tx);
        }
    });
    true
}

fn follow_wikilink(state: &mut State, tab_id: u64, at: usize, tx: &mut Tx) {
    let Some(tab) = state.tab_with_id(tab_id) else {
        return;
    };
    let Some(note) = &tab.note else {
        return;
    };
    let source = note.path.clone();
    let pane = state
        .panes
        .iter()
        .position(|pane| pane.tabs.iter().any(|tab| tab.id == tab_id))
        .unwrap_or(state.active_pane);
    let line = tab.editor.buffer.byte_to_line(at);
    let start = tab.editor.buffer.line_start(line);
    let text = tab.editor.buffer.line(line);
    let offset = at.saturating_sub(start).min(text.len());
    let Some(open) = text[..offset].rfind("[[") else {
        return;
    };
    let Some(close) = text[open + 2..].find("]]").map(|index| open + 2 + index) else {
        return;
    };
    let inner = &text[open + 2..close];
    let (before_alias, _alias) = inner
        .split_once('|')
        .map_or((inner, None), |(target, alias)| (target, Some(alias)));
    let (target, heading) = before_alias
        .split_once('#')
        .map_or((before_alias, None), |(target, heading)| {
            (target.trim(), Some(heading.trim().to_owned()))
        });
    let target = target.trim();
    if target.is_empty() && heading.is_none() {
        return;
    }
    let _ = source;
    state.open_wikilink(pane, target, heading.as_deref(), tx, true);
}

/// Autosave, save results and editor loading, called from the app's poll hook.
pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    for message in state.saver().take() {
        changed |= apply_save_message(state, message, None);
    }
    changed |= state.sync_editors();
    let (due, soon) = state.editor_due_saves(now);
    for id in due {
        changed |= state.save_tab(id);
    }
    if let Some(soon) = soon {
        tx.wake_after(Duration::from_secs_f64((soon - now).max(0.001)));
    }
    changed
}

/// `--scene edit`: the Pitches note in live preview. `--scene edit-heading` puts the caret on a
/// heading so the revealed markers are visible.
pub fn scene(state: &mut State, needle: &str) {
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            if tab.note.is_some() && !tab.editor.path.is_empty() {
                tab.editor.mode = Mode::Live;
                if needle.is_empty() || tab.editor.body().contains(needle) {
                    tab.editor.caret_on_heading(needle);
                }
            }
        }
    }
    let _ = state.sync_editors();
}

/// The commands the editor registers: `Mod+E` and the palette toggle the same mode per tab.
pub fn commands() -> Vec<crate::commands::Command> {
    vec![crate::commands::Command::new(
        core_config::commands::TOGGLE_READING_VIEW,
        "Toggle reading view",
        |state, tx| {
            let pane = state.active_pane;
            state.toggle_editor_mode(pane, tx);
        },
    )]
}
