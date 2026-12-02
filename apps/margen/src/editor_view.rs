//! Live preview: one editable Markdown surface over the note source.
//!
//! Rune's `TextEdit` owns the text, the caret and the undo history: typing, IME, selection and
//! clipboard stay native, and Markdown commands are applied as a single `TextEdit::undo_group`,
//! so there is exactly one undo history. `core_editor` mirrors the text to decorate it: the
//! `Decorator` reports per-line style spans and the markers to conceal, and `Command` implements
//! list continuation, indentation, inline toggles and line moves.
//!
//! Syntax markers cannot be hidden in a Rune text field (a `Span` can restyle but not remove
//! bytes), so a marker that is concealed on every other line draws in `text_faint`.
//!
//! The frontmatter is not editable: the reading view's Properties block draws above the field and
//! the raw YAML bytes are kept aside and written back untouched. A frontmatter-only file without a
//! final newline gets one on its first save, so typing never lands on the closing fence.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use core_editor::{Buffer, Command, Decorator, EditSpan, Editor, Selection, Selections, Syntax};
use core_markdown::{char_count, parse, word_count};
use rune::{Caret, Color, El, Key, KeyEvent, LineFill, Mods, Span, TextEdit, Tx, col, text_input};

use crate::i18n::{self, Msg};
use crate::reading;
use crate::save::{self, SaveJob, SaveMessage, SaveResult};
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::{PendingAction, State, Tab, pane_key, pane_viewport};

/// How long after the last edit the note is written.
pub const SAVE_DEBOUNCE: f64 = 0.3;
/// The longest a continuous typing run may stay unsaved, matching the PRD's one-second budget.
pub const MAX_SAVE_AGE: f64 = 1.0;
/// Backoff between retries after a failed save, capped at 30 s.
const RETRY_BASE: f64 = 0.5;
const RETRY_CAP: f64 = 30.0;
/// How long a queued close or navigation waits for a save before the tab is left open.
const PENDING_TIMEOUT: f64 = 5.0;
/// How long closing the window or replacing a note waits for a save already running.
const FLUSH_WAIT: Duration = Duration::from_secs(2);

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
    /// The content last read from or written to disk: the exact bytes the next `replace_if` is
    /// based on, which is what keeps a stale draft from overwriting a renamed or replaced note.
    pub(crate) saved: String,
    /// Bumped by `load`, so a save result for a previous note cannot touch this editor.
    pub(crate) epoch: u64,
    /// Monotonic edit counter, so a save result knows whether newer edits exist.
    pub(crate) revision: u64,
    /// Request id of the save in flight, or 0.
    pub(crate) in_flight: u64,
    /// A newer edit arrived while a save was in flight; save again when it finishes.
    pub(crate) queued: bool,
    /// What to do once the buffer is clean: a close or a note switch waiting for the save.
    pub(crate) pending: Option<PendingAction>,
    /// When the queued action gives up on a save that never answers.
    pub(crate) pending_deadline: Option<f64>,
    /// The edit revision a recovery copy was last written for, so repeated flushes (a close
    /// request, then the close itself) do not leave one copy each.
    pub(crate) kept_revision: Option<u64>,
    save_due: Option<f64>,
    /// When the current unsaved run began, for the one-second maximum age.
    dirty_since: Option<f64>,
    /// Earliest retry after a failed save.
    retry_at: Option<f64>,
    failures: u32,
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
            saved: String::new(),
            epoch: 0,
            revision: 0,
            in_flight: 0,
            queued: false,
            pending: None,
            pending_deadline: None,
            kept_revision: None,
            save_due: None,
            dirty_since: None,
            retry_at: None,
            failures: 0,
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
        self.saved = note.source.clone();
        self.epoch += 1;
        self.dirty = false;
        self.conflict = false;
        self.revision = 0;
        self.in_flight = 0;
        self.queued = false;
        self.pending = None;
        self.pending_deadline = None;
        self.kept_revision = None;
        self.save_due = None;
        self.dirty_since = None;
        self.retry_at = None;
        self.failures = 0;
        self.words = word_count(body);
        self.chars = char_count(body);
    }

    /// Takes the frontmatter of `note`, edited elsewhere (the properties panel), and schedules a
    /// save. The body, including unsaved edits, is left alone.
    pub fn set_frontmatter(&mut self, note: &LoadedNote, now: f64) {
        let start = note
            .document
            .frontmatter
            .as_ref()
            .map_or(0, |span| span.end.min(note.source.len()));
        let had_bom = self.prefix.starts_with('\u{feff}');
        self.prefix = note.source[..start].to_owned();
        // A BOM that the edit moved into the new prefix is still at the start of the old body.
        // One the prefix already had is left alone: a body may start with a BOM of its own.
        if !had_bom && self.prefix.starts_with('\u{feff}') && self.text.text.starts_with('\u{feff}')
        {
            let body = self.text.text['\u{feff}'.len_utf8()..].to_owned();
            self.text.replace_text(body);
            self.text.set_caret(0);
            self.mirror();
        }
        self.revision += 1;
        self.dirty = true;
        self.dirty_since.get_or_insert(now);
        self.save_due = Some(now);
    }

    pub fn body(&self) -> &str {
        &self.text.text
    }

    /// The whole file: the untouched frontmatter bytes followed by the edited body. A frontmatter
    /// block without a final newline gets one before the body, so it stays parseable.
    pub fn source(&self) -> String {
        let mut source = String::with_capacity(self.prefix.len() + self.body().len() + 1);
        source.push_str(&self.prefix);
        if self.needs_fence_newline() {
            source.push_str(self.fence_newline());
        }
        source.push_str(self.body());
        source
    }

    /// The line ending the file already uses, so a CRLF note does not gain a bare LF.
    fn fence_newline(&self) -> &'static str {
        if self.prefix.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    fn needs_fence_newline(&self) -> bool {
        !self.prefix.is_empty() && !self.prefix.ends_with('\n')
    }

    /// Whether the buffer differs from the bytes last read from or written to disk. Comparing
    /// against disk rather than against the decoration mirror means a command, an undo or any
    /// other divergence marks the tab dirty.
    fn dirty_now(&self) -> bool {
        // The whole file, so a frontmatter replaced by the properties panel counts too.
        self.source() != self.saved
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.words, self.chars)
    }

    /// Mirrors the field's text into the decoration buffer and marks the tab dirty when it
    /// diverged from the saved bytes. Runs for native edits, commands and undo alike.
    fn on_change(&mut self, now: f64) {
        let changed = self.mirror();
        if changed {
            self.revision += 1;
            self.words = word_count(self.body());
            self.chars = char_count(self.body());
        }
        self.dirty = self.dirty_now();
        if !self.dirty {
            self.save_due = None;
            self.dirty_since = None;
            return;
        }
        if self.dirty_since.is_none() {
            self.dirty_since = Some(now);
        }
        let debounce = (now + SAVE_DEBOUNCE).max(self.retry_at.unwrap_or(0.0));
        self.save_due = Some(debounce);
    }

    /// Copies `TextEdit.text` into the rope when it changed, with a bounded `EditSpan` for the
    /// decorator. Returns whether the text differed.
    fn mirror(&mut self) -> bool {
        if self.buffer.text() == self.text.text {
            return false;
        }
        let old = self.buffer.text();
        let new = self.text.text.clone();
        let Some((start, old_end, new_end)) = changed_range(&old, &new) else {
            return false;
        };
        let inserted = new[start..new_end].to_owned();
        let old_lines = self.buffer.line_count();
        let first_line = self.buffer.byte_to_line(start);
        self.buffer.replace(start..old_end, &inserted);
        let last_line = self.buffer.byte_to_line(start + inserted.len());
        let span = EditSpan {
            first_line,
            last_line,
            line_delta: self.buffer.line_count() as isize - old_lines as isize,
        };
        let span = match self.pending_edit.get() {
            None => span,
            // Several edits before one render: the cache cannot describe them at once.
            Some(_) => EditSpan::whole(self.buffer.line_count()),
        };
        self.pending_edit.set(Some(span));
        true
    }

    /// Runs a Markdown command from `core_editor` and applies the result as one undo step,
    /// keeping every caret and each selection's direction.
    fn apply(&mut self, command: Command, now_ms: u64) -> bool {
        self.apply_editor(|editor| editor.apply(command, now_ms))
    }

    /// Runs `edit` on a `core_editor::Editor` over the field's text and carets, then applies the
    /// difference to the field as one `TextEdit` undo step, so undo, dirty tracking and autosave
    /// see it as they see typing. Returns whether the text changed.
    pub(crate) fn apply_editor(&mut self, edit: impl FnOnce(&mut Editor) -> bool) -> bool {
        let old = self.text.text.clone();
        let carets = self.text.carets();
        let Some(primary) = carets.first().copied() else {
            return false;
        };
        let mut selections = Vec::with_capacity(carets.len());
        selections.push(Selection::new(primary.anchor, primary.focus));
        for caret in carets.iter().skip(1) {
            selections.push(Selection::new(caret.anchor, caret.focus));
        }
        let mut editor = Editor::new(&old);
        editor.set_selections(Selections::with_primary(selections, 0));
        if !edit(&mut editor) {
            return false;
        }
        let new = editor.text();
        let after = editor.selections().to_vec();
        let primary_index = editor.selections().primary_index();
        let Some((start, old_end, new_end)) = changed_range(&old, &new) else {
            return false;
        };
        let inserted = new[start..new_end].to_owned();
        let removed = old_end - start;
        self.text.undo_group(|text| {
            text.set_selection(start, start + removed);
            text.insert(&inserted);
            let Some(primary) = after.get(primary_index).copied() else {
                return;
            };
            let secondary: Vec<Caret> = after
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != primary_index)
                .map(|(_, selection)| Caret {
                    anchor: selection.anchor,
                    focus: selection.head,
                })
                .collect();
            text.set_carets(
                Caret {
                    anchor: primary.anchor,
                    focus: primary.head,
                },
                secondary,
            );
        });
        true
    }

    /// Select `range`, bytes of the whole file, so the caret sits on a search match. Frontmatter
    /// is not part of the editable body, so a range inside it lands at the top.
    pub(crate) fn select_source_range(&mut self, range: std::ops::Range<usize>) {
        let shift = |at: usize| {
            at.saturating_sub(self.prefix.len())
                .min(self.text.text.len())
        };
        self.text
            .set_selection(shift(range.start), shift(range.end));
    }

    /// Puts the caret at `offset` of the whole file, as the outline does. Offsets inside the
    /// frontmatter land at the start of the body.
    pub fn reveal_source_offset(&mut self, offset: usize) {
        let skipped = self.prefix.len() + usize::from(self.needs_fence_newline());
        self.text.set_caret(offset.saturating_sub(skipped));
    }

    fn caret_on_heading(&mut self, needle: &str) {
        let body = self.text.text.clone();
        if let Some(at) = body.find(needle) {
            let start = body[..at].rfind('\n').map_or(0, |index| index + 1);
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
    pub(crate) fn tab_position(&self, id: u64) -> Option<(usize, usize)> {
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
                    None => {
                        let mode = tab.editor.mode;
                        tab.editor = EditorTab::empty();
                        tab.editor.mode = mode;
                    }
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

    /// A native edit, caret move or command changed the field.
    pub fn editor_changed(&mut self, id: u64, tx: &mut Tx) {
        let now = tx.clock();
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.on_change(now);
            if let Some(due) = tab.editor.save_due {
                tx.wake_after(Duration::from_secs_f64((due - now).max(0.001)));
            }
        }
    }

    /// Asks to close or replace a tab. Saves first when needed; returns whether the caller may
    /// proceed now. A save in flight defers the action until it finishes, and a failed or
    /// conflicted save keeps the tab open with a notice.
    pub(crate) fn prepare_tab_change(
        &mut self,
        id: u64,
        action: PendingAction,
        tx: &mut Tx,
    ) -> bool {
        let Some(tab) = self.tab_with_id(id) else {
            return true;
        };
        let path = tab.editor.path.clone();
        if tab.editor.conflict {
            let notice = i18n::fill(Msg::UnsavedChangesKept, &path);
            self.show_notice(notice);
            return false;
        }
        if !tab.editor.dirty && tab.editor.in_flight == 0 {
            return true;
        }
        let now = tx.clock();
        let defer = !self.is_sync() || tab.editor.in_flight != 0;
        if !defer {
            // A synchronous state writes inline, so the caller can proceed immediately.
            let _ = self.save_tab(id, now);
            return self.tab_with_id(id).is_some_and(|tab| {
                !tab.editor.dirty && tab.editor.in_flight == 0 && !tab.editor.conflict
            });
        }
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.pending = Some(action);
            tab.editor.pending_deadline = Some(now + PENDING_TIMEOUT);
        }
        let _ = self.save_tab(id, now);
        false
    }

    /// Starts an off-thread atomic save, or writes it inline in a synchronous (headless or test)
    /// state. Never starts a second job while one is in flight; it queues the next instead, so
    /// every save is based on the bytes the previous one wrote.
    pub fn save_tab(&mut self, id: u64, now: f64) -> bool {
        let Some(tab) = self.tab_with_id(id) else {
            return false;
        };
        if tab.editor.conflict || self.notes.holds(id) {
            return false;
        }
        if tab.editor.in_flight != 0 {
            if tab.editor.dirty
                && let Some(tab) = self.tab_with_id_mut(id)
            {
                tab.editor.queued = true;
            }
            return false;
        }
        if !tab.editor.dirty {
            return false;
        }
        if tab.editor.retry_at.is_some_and(|retry| now < retry) {
            return false;
        }
        let Some(note) = &tab.note else {
            return false;
        };
        // A draft is tied to the note it was loaded from; never write it to another path.
        if tab.editor.path != note.path {
            return false;
        }
        // A worker from an earlier request (an editor that was reloaded since, or another tab)
        // may still be writing this note. Its answer wakes the poll, which retries then.
        if self.saver().busy(&note.path) {
            return false;
        }
        let content = tab.editor.source();
        let epoch = tab.editor.epoch;
        let expected = tab.editor.saved.clone();
        let path = note.path.clone();
        let request = self.allocate_save_request();
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.in_flight = request;
            tab.editor.queued = false;
            tab.editor.save_due = None;
        }
        let job = SaveJob {
            tab_id: id,
            request,
            epoch,
            path: path.clone(),
            content,
            expected,
        };
        if self.is_sync() {
            let result = save::save_blocking(self.vault_root(), &job);
            let content = job.content;
            let result = match result {
                SaveResult::Saved { .. } => SaveResult::Saved { content },
                other => other,
            };
            apply_save_message(
                self,
                SaveMessage {
                    tab_id: id,
                    request,
                    epoch,
                    path,
                    result,
                },
                now,
                None,
            );
        } else {
            let epoch = self.disk_epoch();
            self.saver()
                .start(self.vault_root().to_path_buf(), job, epoch);
        }
        true
    }

    /// Writes every dirty buffer from the UI thread. Runs while closing the window or replacing
    /// the vault, when no frame can wait on a task. Returns the notes whose edits are neither on
    /// disk nor in a recovery copy.
    pub fn flush_tabs_blocking(&mut self) -> Vec<String> {
        let ids: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .map(|tab| tab.id)
            .collect();
        self.flush_ids_blocking(&ids)
    }

    /// [`Self::flush_tabs_blocking`] for the tabs in `ids` only. Other tabs, their queued actions
    /// and their save results are left alone, even when they show the same note: applying their
    /// results here could run their queued closes and move the caller's tab.
    ///
    /// Workers already running for these notes get [`FLUSH_WAIT`] to land first. One that is
    /// still running is left running and tracked: writing over it would race it, so the buffer
    /// goes to a recovery copy instead.
    pub(crate) fn flush_ids_blocking(&mut self, ids: &[u64]) -> Vec<String> {
        // Their queued closes and navigations are dropped: a save landing here must not close
        // or replace a tab the caller is working on.
        for &id in ids {
            if let Some(tab) = self.tab_with_id_mut(id) {
                tab.editor.pending = None;
                tab.editor.pending_deadline = None;
            }
        }
        let deadline = Instant::now() + FLUSH_WAIT;
        let paths: Vec<String> = ids
            .iter()
            .filter_map(|id| self.tab_with_id(*id))
            .map(|tab| tab.editor.path.clone())
            .filter(|path| !path.is_empty())
            .collect();
        loop {
            // Any worker still writing one of these notes, including one an editor reload
            // stopped listening to: a write from here must not race it. Checked before taking
            // the answers, since a worker delivers and stops running in one step.
            let settled = !self.saver().running_any(&paths);
            let messages = self
                .saver()
                .take_where(|message| ids.contains(&message.tab_id));
            for message in messages {
                apply_save_message(self, message, 0.0, None);
            }
            if settled || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        let mut lost = Vec::new();
        for &id in ids {
            let Some(tab) = self.tab_with_id(id) else {
                continue;
            };
            let running = self.saver().busy(&tab.editor.path);
            let unsaved = tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight != 0;
            if !unsaved || tab.editor.kept_revision == Some(tab.editor.revision) {
                continue;
            }
            let Some(note) = &tab.note else {
                continue;
            };
            if tab.editor.path != note.path {
                continue;
            }
            let path = note.path.clone();
            let content = tab.editor.source();
            let revision = tab.editor.revision;
            let reason = if tab.editor.conflict {
                Some(String::new())
            } else if tab.editor.in_flight != 0 || running {
                Some("the save did not finish".to_owned())
            } else {
                let job = SaveJob {
                    tab_id: id,
                    request: 0,
                    epoch: tab.editor.epoch,
                    path: path.clone(),
                    content: content.clone(),
                    expected: tab.editor.saved.clone(),
                };
                match save::save_blocking(self.vault_root(), &job) {
                    SaveResult::Saved { content } => {
                        if let Some(tab) = self.tab_with_id_mut(id) {
                            if tab.editor.needs_fence_newline() {
                                let newline = tab.editor.fence_newline();
                                tab.editor.prefix.push_str(newline);
                            }
                            tab.editor.saved = content;
                            tab.editor.dirty = tab.editor.dirty_now();
                        }
                        None
                    }
                    SaveResult::Conflict => {
                        if let Some(tab) = self.tab_with_id_mut(id) {
                            tab.editor.conflict = true;
                        }
                        Some(String::new())
                    }
                    SaveResult::Failed(error) => Some(error),
                }
            };
            let Some(reason) = reason else {
                continue;
            };
            // Not written in place: keep the draft as a copy instead of dropping it.
            match save::save_draft_copy(self.vault_root(), &path, &content, self.draft_dirs()) {
                Ok(copy) => {
                    if let Some(tab) = self.tab_with_id_mut(id) {
                        tab.editor.kept_revision = Some(revision);
                    }
                    if reason.is_empty() {
                        eprintln!("margen: kept {path} as {copy}");
                    } else {
                        eprintln!("margen: could not save {path} ({reason}); kept it as {copy}");
                    }
                }
                Err(error) => {
                    eprintln!("margen: could not save {path} or keep a copy ({error})");
                    lost.push(path);
                }
            }
        }
        lost
    }

    /// Writes or keeps every draft before the window closes. Returns false, with a notice, when a
    /// draft could be neither saved nor kept as a recovery copy; the window then stays open.
    pub fn drafts_secured(&mut self) -> bool {
        let lost = self.flush_tabs_blocking();
        let Some(path) = lost.first() else {
            return true;
        };
        self.show_notice(i18n::fill(Msg::DraftNotKept, path));
        false
    }

    /// Gives up on queued actions whose save never answered: the action is dropped and the tab
    /// stays open with its buffer. The save itself stays tracked: no second write starts while
    /// it runs, and its late answer is applied as usual. Returns whether anything expired and
    /// the earliest deadline still waiting.
    pub(crate) fn expire_pending(&mut self, now: f64) -> (bool, Option<f64>) {
        let mut expired = Vec::new();
        let mut next: Option<f64> = None;
        for tab in self.panes.iter_mut().flat_map(|pane| pane.tabs.iter_mut()) {
            let Some(deadline) = tab.editor.pending_deadline else {
                continue;
            };
            if tab.editor.pending.is_none() {
                tab.editor.pending_deadline = None;
            } else if deadline <= now {
                tab.editor.pending = None;
                tab.editor.pending_deadline = None;
                expired.push(tab.editor.path.clone());
            } else {
                next = Some(next.map_or(deadline, |n| n.min(deadline)));
            }
        }
        for path in &expired {
            self.show_notice(format!(
                "{}: {}",
                i18n::fill(Msg::CouldNotSave, path),
                i18n::t(Msg::BufferKept)
            ));
        }
        (!expired.is_empty(), next)
    }

    /// What the poll should save now, and when the next timer is due.
    pub fn editor_due_saves(&self, now: f64) -> (Vec<u64>, Option<f64>) {
        let mut due = Vec::new();
        let mut soon = f64::INFINITY;
        for pane in &self.panes {
            for tab in &pane.tabs {
                let editor = &tab.editor;
                if !editor.dirty
                    || editor.conflict
                    || editor.in_flight != 0
                    || self.notes.holds(tab.id)
                {
                    continue;
                }
                if let Some(retry) = editor.retry_at {
                    soon = soon.min(retry);
                    if now < retry {
                        continue;
                    }
                }
                let debounce = editor.save_due.unwrap_or(now);
                let oldest = editor.dirty_since.map_or(now, |since| since + MAX_SAVE_AGE);
                if debounce <= now || oldest <= now {
                    due.push(tab.id);
                } else {
                    soon = soon.min(debounce.min(oldest));
                }
            }
        }
        (due, soon.is_finite().then_some(soon))
    }
}

pub(crate) fn apply_save_message(
    state: &mut State,
    message: SaveMessage,
    now: f64,
    tx: Option<&mut Tx>,
) -> bool {
    let SaveMessage {
        tab_id,
        request,
        epoch,
        path,
        result,
    } = message;
    let matches = state.tab_with_id(tab_id).is_some_and(|tab| {
        (request == 0 || tab.editor.in_flight == request)
            && tab.editor.epoch == epoch
            && tab.editor.path == path
    });
    if !matches {
        // The editor was reset or removed while the job ran. The write is already done; keep the
        // index and the user informed instead of discarding the result silently.
        return match result {
            SaveResult::Saved { content } => {
                state.index_after_save(&path, &content);
                true
            }
            SaveResult::Conflict => {
                state.show_notice(i18n::fill(Msg::SaveConflict, &path));
                true
            }
            SaveResult::Failed(error) => {
                state.show_notice(format!("{}: {error}", i18n::fill(Msg::CouldNotSave, &path)));
                true
            }
        };
    }
    let Some(tab) = state.tab_with_id_mut(tab_id) else {
        return false;
    };
    tab.editor.in_flight = 0;
    match result {
        SaveResult::Saved { content } => {
            if tab.editor.needs_fence_newline() {
                let newline = tab.editor.fence_newline();
                tab.editor.prefix.push_str(newline);
            }
            tab.editor.saved = content.clone();
            tab.editor.failures = 0;
            tab.editor.retry_at = None;
            tab.editor.dirty = tab.editor.dirty_now();
            tab.editor.dirty_since = tab.editor.dirty.then_some(now);
            tab.editor.save_due = if tab.editor.dirty { Some(now) } else { None };
            state.index_after_save(&path, &content);
            state.finish_pending_action(tab_id, tx);
            true
        }
        SaveResult::Conflict => {
            tab.editor.conflict = true;
            tab.editor.save_due = None;
            tab.editor.pending = None;
            tab.editor.pending_deadline = None;
            state.show_notice(i18n::fill(Msg::SaveConflict, &path));
            true
        }
        SaveResult::Failed(error) => {
            // The buffer stays in the open tab and keeps retrying; the queued action is dropped.
            tab.editor.pending = None;
            tab.editor.pending_deadline = None;
            tab.editor.failures = tab.editor.failures.saturating_add(1);
            let backoff = (RETRY_BASE * 2f64.powi(tab.editor.failures as i32 - 1)).min(RETRY_CAP);
            tab.editor.retry_at = Some(now + backoff);
            tab.editor.save_due = Some(now + backoff);
            state.show_notice(format!("{}: {error}", i18n::fill(Msg::CouldNotSave, &path)));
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
fn decorate(theme: &Theme, state: &State, note: &LoadedNote, tab: &Tab) -> Decorations {
    let editor = &tab.editor;
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    let mut fills = Vec::new();
    let active = active_lines((editor.text.anchor, editor.text.focus), &editor.buffer);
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
                    .size(theme.code_size)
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
                    .size(theme.code_size)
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
    if let Some((found, current)) = crate::find::highlights(state, tab.id) {
        for (index, range) in found.into_iter().enumerate() {
            let fill = if Some(index) == current {
                theme.search_match.alpha(0.75)
            } else {
                theme.search_match
            };
            spans.push(Span::new(range.start, range.end).bg(fill, 2.0));
        }
    }
    (spans, strikes, fills)
}

/// The live preview: the inline title, the Properties block and the editable body.
pub fn view(theme: &Theme, state: &State, pane: usize, note: &LoadedNote, tab: &Tab) -> El {
    let editor = &tab.editor;
    let (spans, strikes, fills) = decorate(theme, state, note, tab);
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
    if let Some(block) = crate::properties::block(theme, state, pane, note, &links) {
        content = content.child(block);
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
        .reveal_caret_on_focus(true)
        .spans(spans)
        .strikes(strikes)
        .line_fills(fills)
        .on_edit(move |state: &mut State| state.editor_text_mut(tab_id))
        .on_input_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            input_key(state, tab_id, event, tx)
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            state.editor_changed(tab_id, tx);
            state.link_complete_changed(tab_id, true);
        })
        .on_input_selection(move |state: &mut State, _: &mut Tx| {
            state.link_complete_changed(tab_id, false);
        })
        .on_focus_change(move |state: &mut State, focused, _: &mut Tx| {
            if !focused {
                state.link_complete_blur(tab_id);
            }
        })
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
            'b' if !mods.shift => Some(Command::ToggleBold),
            'i' => Some(Command::ToggleItalic),
            'k' if mods.shift => Some(Command::ToggleInlineCode),
            'k' => Some(Command::InsertLink),
            _ => None,
        },
        _ => None,
    }
}

fn input_key(state: &mut State, tab_id: u64, event: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::link_complete::input_key(state, tab_id, event, tx) {
        return true;
    }
    let Some(command) = command_for(event) else {
        return false;
    };
    let now_ms = (tx.clock() * 1000.0) as u64;
    match state.tab_with_id_mut(tab_id) {
        Some(tab) if tab.editor.mode == Mode::Live => {
            // A mapped key is consumed even when the command is a no-op, so Rune never moves
            // focus or submits the field instead.
            let _ = tab.editor.apply(command, now_ms);
        }
        Some(_) => return false,
        None => return false,
    }
    // Rune returns from a consumed key without running `on_input_change`, so the mirror, the
    // dirty flag and the autosave timer are refreshed here. Without this a command on a clean
    // note left it clean and the edit never reached disk.
    state.editor_changed(tab_id, tx);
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
    let Some((pane, target, heading)) = wikilink_at(state, tab_id, at) else {
        return;
    };
    state.open_wikilink(pane, &target, heading.as_deref(), tx, true);
}

/// The wikilink around a byte offset in the field's own text, and the pane that holds it.
fn wikilink_at(state: &State, tab_id: u64, at: usize) -> Option<(usize, String, Option<String>)> {
    let tab = state.tab_with_id(tab_id)?;
    tab.note.as_ref()?;
    let pane = state
        .panes
        .iter()
        .position(|pane| pane.tabs.iter().any(|tab| tab.id == tab_id))
        .unwrap_or(state.active_pane);
    // The field's own text is the authority: the decoration mirror may lag one edit behind, and
    // a byte offset reported for one version must never slice another.
    let body = &tab.editor.text.text;
    let mut at = at.min(body.len());
    while at > 0 && !body.is_char_boundary(at) {
        at -= 1;
    }
    let start = body[..at].rfind('\n').map_or(0, |index| index + 1);
    let end = body[at..].find('\n').map_or(body.len(), |index| at + index);
    let text = &body[start..end];
    let offset = at - start;
    let open = text[..offset].rfind("[[")?;
    let close = text[open + 2..].find("]]").map(|index| open + 2 + index)?;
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
        return None;
    }
    Some((pane, target.to_owned(), heading))
}

/// Autosave, save results and editor loading, called from the app's poll hook.
pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let messages = state.saver().take();
    for message in messages {
        changed |= apply_save_message(state, message, now, Some(tx));
    }
    changed |= state.sync_editors();
    for built in state.saver().take_notes() {
        changed |= state.install_built_note(built);
    }
    let (due, soon) = state.editor_due_saves(now);
    for id in due {
        changed |= state.save_tab(id, now);
    }
    let (expired, next) = state.expire_pending(now);
    changed |= expired;
    let soon = match (soon, next) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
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
