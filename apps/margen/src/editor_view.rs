//! Live preview: one editable Markdown surface over the note source.
//!
//! Rune's `TextEdit` owns the text, the caret and the undo history: typing, IME, selection and
//! clipboard stay native, and Markdown commands are applied as a single `TextEdit::undo_group`,
//! so there is exactly one undo history. `core_editor` mirrors the text to decorate it: the
//! `Decorator` reports per-line style spans and the markers to conceal, and `Command` implements
//! list continuation, indentation, inline toggles and line moves.
//!
//! Syntax markers cannot be removed from a Rune text field, so a marker concealed off the caret's
//! line shapes at a size too small to take room or draw ink, and its bytes stay editable. A task's
//! box draws as a checkbox pill that ticks on a press, and a quote's `>` gives way to its rail.
//!
//! The field cannot elide lines, which limits folding: `core_editor::fold` reports the foldable
//! blocks and `FoldState` remembers the ones the user collapsed, but a collapsed body keeps its
//! lines. They fade, the start line takes a tint, and a chevron pill on the block's marker folds
//! and unfolds it; an open block's chevron shows only while the pointer is on its line. A jump
//! or a caret move into a collapsed block opens it first, so the caret never edits text the fold
//! claims to hide.
//!
//! The frontmatter is not editable: the reading view's Properties block draws above the field and
//! the raw YAML bytes are kept aside and written back untouched. A frontmatter-only file without a
//! final newline gets one on its first save, so typing never lands on the closing fence.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use core_editor::{
    Buffer, Command, Decorator, EditSpan, Editor, FoldRange, FoldState, Selection, Selections,
    Syntax, compute_fold_ranges,
};
use core_markdown::{char_count, parse, word_count};
use rune::{
    Block, Caret, Color, El, Key, KeyEvent, LineFill, Mark, MarkRange, Mods, PillStyle,
    PointerEvent, PointerPress, RichStyle, Span, TextEdit, Tx, col, el, icon, text_input,
};

use crate::i18n::{self, Msg};
use crate::icons;
use crate::reading;
use crate::save::{self, SaveJob, SaveMessage, SaveResult};
use crate::theme::Theme;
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
/// The command ids of the fold actions, as the palette and the hotkey table name them.
pub const FOLD_SECTION: &str = "editor:fold";
pub const UNFOLD_SECTION: &str = "editor:unfold";
pub const FOLD_ALL: &str = "editor:fold-all";
pub const UNFOLD_ALL: &str = "editor:unfold-all";
/// The id prefix of a fold chevron's pill: `fold:<line>`.
const FOLD_PILL: &str = "fold:";
/// The id prefix of a task box's pill: `task:<line>`.
const TASK_PILL: &str = "task:";
/// The id prefix of a bullet's dot: `bullet:<line>`.
const BULLET_PILL: &str = "bullet:";
/// The point size a concealed Markdown marker shapes at: below Rune's hidden-run threshold, so
/// the bytes stay in the field for editing and copy but take no width and draw nothing.
const CONCEALED_SIZE: f32 = 0.0005;
/// The corner radius of a quote or callout wash, so the block reads as one card in the field.
const QUOTE_RADIUS: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Editable live preview. The default, as in Obsidian.
    Live,
    /// Plain editable Markdown source without live preview styling or fold chevrons.
    Source,
    /// The rendered reading view.
    Reading,
}

impl Mode {
    /// Whether this mode renders the editable Markdown buffer instead of Reading view.
    pub fn is_editable(self) -> bool {
        matches!(self, Self::Live | Self::Source)
    }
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
    /// The blocks the user collapsed, and the ranges that place their chevrons.
    folds: FoldState,
    fold_ranges: Vec<FoldRange>,
    /// The body changed since `fold_ranges` was computed. Folding is lazy: a note without
    /// collapsed blocks never pays for the scan while typing.
    fold_ranges_dirty: bool,
    /// The line under the pointer, whose fold chevron shows while it is open.
    pub(crate) hover_line: Option<usize>,
    /// The caret line the task pills were placed around: that line shows its box as source.
    task_line: Option<usize>,
    /// The top and bottom of the visual line under the pointer in the field's own points, so
    /// moves along one line skip the hit test.
    hover_band: Option<(f32, f32)>,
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
            folds: FoldState::new(),
            fold_ranges: Vec::new(),
            fold_ranges_dirty: false,
            hover_line: None,
            hover_band: None,
            task_line: None,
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
        self.folds = FoldState::new();
        self.fold_ranges.clear();
        self.fold_ranges_dirty = true;
        self.refresh_fold_marks();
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
        self.hover_band = None;
        let changed = self.mirror();
        if changed {
            self.revision += 1;
            self.words = word_count(self.body());
            self.chars = char_count(self.body());
        }
        // A command or an undo may have left the caret inside a block the user folded earlier.
        self.sync_folds_to_caret();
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
        let at_line_start = start == self.buffer.line_start(first_line);
        let removed_newlines = old[start..old_end].matches('\n').count();
        let added_newlines = inserted.matches('\n').count();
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
        // An edit that starts at a line boundary moves the lines themselves, so a fold on that
        // line moves too; one inside a line leaves the line where it is, so only the boundaries
        // it removed take their start lines with them and the folds below move with the lines.
        let from = if at_line_start {
            first_line
        } else {
            first_line + 1
        };
        self.folds
            .adjust_for_edit(from, removed_newlines, added_newlines);
        // Without collapsed blocks nothing reads the ranges, so a keystroke only marks them
        // stale. Folding, the gutter and a note that already has folds recompute on demand.
        self.fold_ranges_dirty = true;
        if !self.folds.is_empty() {
            self.ensure_fold_ranges();
            self.prune_folds();
        }
        self.refresh_fold_marks();
        true
    }

    /// Recomputes the foldable blocks if an edit invalidated them. Pruning the folded starts is
    /// the editing path's job, so a read such as a hover never drops a fold by itself.
    fn ensure_fold_ranges(&mut self) {
        if !self.fold_ranges_dirty {
            return;
        }
        self.fold_ranges = compute_fold_ranges(&self.buffer);
        self.fold_ranges_dirty = false;
    }

    /// Recomputes the foldable blocks if needed, for callers that only hold `&mut self`.
    fn current_fold_ranges(&mut self) -> &[FoldRange] {
        self.ensure_fold_ranges();
        &self.fold_ranges
    }

    /// The foldable blocks in the current body, ordered by start line.
    pub fn fold_ranges(&mut self) -> &[FoldRange] {
        self.current_fold_ranges()
    }

    /// Start lines of the collapsed blocks, ascending.
    pub fn folded_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.folds.folded_lines()
    }

    /// How many collapsed blocks the note has.
    pub fn folded_count(&self) -> usize {
        self.folds.folded_lines().count()
    }

    /// Whether the block that starts at `line` is collapsed.
    pub fn is_folded(&self, line: usize) -> bool {
        self.folds.is_folded(line)
    }

    /// Every line a collapsed block keeps visible, ascending.
    pub fn visible_lines(&mut self) -> Vec<usize> {
        self.ensure_fold_ranges();
        self.folds
            .visible_lines(self.buffer.line_count(), &self.fold_ranges)
    }

    /// How many lines the collapsed blocks hide.
    pub fn hidden_line_count(&mut self) -> usize {
        self.buffer.line_count() - self.visible_lines().len()
    }

    /// Folds or unfolds the block that starts at `line`. Returns whether it is folded after.
    ///
    /// A fold never leaves the caret inside the block it just hid: the caret moves to the end of
    /// the start line, where the chevron sits.
    pub fn toggle_fold(&mut self, line: usize) -> bool {
        self.ensure_fold_ranges();
        let folded = self.folds.toggle(line, &self.fold_ranges);
        if folded {
            self.rescue_caret_from_folds();
        }
        self.refresh_fold_marks();
        folded
    }

    /// Unfolds every collapsed block the caret or the selection touches.
    pub fn sync_folds_to_caret(&mut self) -> bool {
        if self.folds.is_empty() {
            return false;
        }
        self.ensure_fold_ranges();
        if self.fold_ranges.is_empty() {
            return false;
        }
        let (first, last) = self.caret_lines();
        let mut changed = false;
        for line in first..=last {
            changed |= self.folds.unfold_containing(line, &self.fold_ranges);
        }
        if changed {
            self.refresh_fold_marks();
        }
        changed
    }

    /// Folds the innermost block around the caret, its heading or list item. Returns whether a
    /// block folded.
    pub fn fold_section_at_caret(&mut self) -> bool {
        self.ensure_fold_ranges();
        let (_, line) = self.caret_lines();
        let Some(range) = self.fold_around(line) else {
            return false;
        };
        if !self.folds.fold(range.start_line, &self.fold_ranges) {
            return false;
        }
        self.rescue_caret_from_folds();
        self.refresh_fold_marks();
        true
    }

    /// Unfolds the block the caret is in, and the one that starts on its line.
    pub fn unfold_section_at_caret(&mut self) -> bool {
        self.ensure_fold_ranges();
        let (first, last) = self.caret_lines();
        let mut changed = false;
        for line in first..=last {
            changed |= self.folds.unfold(line);
            changed |= self.folds.unfold_containing(line, &self.fold_ranges);
        }
        if changed {
            self.refresh_fold_marks();
        }
        changed
    }

    /// Collapses every foldable block.
    pub fn fold_all_sections(&mut self) {
        self.ensure_fold_ranges();
        if self.fold_ranges.is_empty() {
            return;
        }
        self.folds.fold_all(&self.fold_ranges);
        self.rescue_caret_from_folds();
        self.refresh_fold_marks();
    }

    /// Opens every collapsed block.
    pub fn unfold_all_sections(&mut self) {
        self.folds.unfold_all();
        self.refresh_fold_marks();
    }

    /// The first and last line a caret or a selection touches, extra carets included.
    fn caret_lines(&self) -> (usize, usize) {
        let anchor = self.buffer.byte_to_line(self.text.anchor);
        let focus = self.buffer.byte_to_line(self.text.focus);
        let mut first = anchor.min(focus);
        let mut last = anchor.max(focus);
        for (anchor, focus, _) in self.text.secondary_carets() {
            first = first.min(self.buffer.byte_to_line(anchor.min(focus)));
            last = last.max(self.buffer.byte_to_line(anchor.max(focus)));
        }
        (first, last)
    }

    /// The innermost foldable block that holds `line`: the latest start, then the shortest one.
    fn fold_around(&self, line: usize) -> Option<FoldRange> {
        self.fold_ranges
            .iter()
            .filter(|range| range.start_line <= line && line <= range.end_line)
            .max_by_key(|range| (range.start_line, std::cmp::Reverse(range.end_line)))
            .copied()
    }

    /// Moves a caret that a fold hides to the end of the outermost block hiding it, so the caret
    /// never sits in text that reads as collapsed.
    fn rescue_caret_from_folds(&mut self) {
        let (_, last) = self.caret_lines();
        if !self.folds.is_hidden(last, &self.fold_ranges) {
            return;
        }
        let start = self
            .fold_ranges
            .iter()
            .filter(|range| {
                self.folds.is_folded(range.start_line)
                    && range.start_line < last
                    && last <= range.end_line
            })
            .map(|range| range.start_line)
            .min();
        let Some(start) = start else {
            return;
        };
        let at = self.buffer.line_end(start);
        self.text.set_caret(at);
    }

    /// Drops collapsed starts whose block no longer exists, so an edit that removed a heading
    /// never leaves a chevron pointing at a line that is not foldable.
    fn prune_folds(&mut self) {
        let starts: BTreeSet<usize> = self
            .fold_ranges
            .iter()
            .map(|range| range.start_line)
            .collect();
        let stale: Vec<usize> = self
            .folds
            .folded_lines()
            .filter(|line| !starts.contains(line))
            .collect();
        for line in stale {
            self.folds.unfold(line);
        }
    }

    /// Places the fold chevrons and the task and bullet pills. The decorator already knows
    /// which lines hold a task or list marker, so this reads its cache instead of parsing every
    /// line of the note on each keystroke.
    ///
    /// The marks live in the field's model, so the runtime draws them and routes presses back
    /// through the pill id. An open block takes no room in the line: its chevron shows in the
    /// gutter on hover ([`fold_gutter`]), so headings and list markers keep their own alignment.
    fn refresh_fold_marks(&mut self) {
        let active = active_lines((self.text.anchor, self.text.focus), &self.buffer);
        let caret_line = self.buffer.byte_to_line(self.text.focus);
        self.task_line = Some(caret_line);
        let mut marks = Vec::new();
        // Quote and callout lines are paragraphs with a left indent and a rail, so their text
        // wraps inside the block instead of running under its edge. Empty means every line is
        // a plain paragraph, the field's default.
        let mut blocks = Vec::new();
        // Source mode draws no chips at all: a fold kept from Live Preview waits there, and its
        // chevron comes back with the other marks when the tab returns to Live.
        let live = self.mode == Mode::Live;
        for line in self.folds.folded_lines().filter(|_| live) {
            if let Some(marker) = self.fold_marker(line) {
                marks.push(MarkRange::new(
                    marker,
                    Mark::Pill(format!("{FOLD_PILL}{line}")),
                ));
            }
        }
        if self.mode == Mode::Live {
            let mut decorator = self.decorator.borrow_mut();
            let lines = match self.pending_edit.take() {
                Some(edit) => decorator.decorate_after_edit(&self.buffer, &active, edit),
                None => decorator.decorate_active(&self.buffer, &active),
            };
            for line in lines {
                if !line.in_code
                    && line
                        .spans
                        .iter()
                        .any(|span| matches!(span.syntax, Syntax::Quote))
                {
                    if blocks.is_empty() {
                        blocks = vec![Block::Paragraph; self.buffer.line_count()];
                    }
                    if let Some(slot) = blocks.get_mut(line.line) {
                        *slot = Block::Quote;
                    }
                }
                // A task's box draws as a checkbox pill on every line but the caret's, which
                // keeps its `[ ]` source editable. Only the character inside the brackets is
                // the pill, and a bullet draws as a dot unless it is a task.
                if line.in_code || line.in_frontmatter || line.line == caret_line {
                    continue;
                }
                let base = self.buffer.line_start(line.line);
                if let Some(task) = line
                    .spans
                    .iter()
                    .find(|span| matches!(span.syntax, Syntax::Task { .. }))
                {
                    let inner = base + task.range.start + 1;
                    marks.push(MarkRange::new(
                        inner..inner + 1,
                        Mark::Pill(format!("{TASK_PILL}{}", line.line)),
                    ));
                    continue;
                }
                if self.folds.is_folded(line.line) {
                    // A collapsed item keeps its chevron; the dot would collide with it.
                    continue;
                }
                let Some(marker) = line
                    .spans
                    .iter()
                    .find(|span| matches!(span.syntax, Syntax::ListMarker))
                else {
                    continue;
                };
                let text = self
                    .buffer
                    .slice(base + marker.range.start..self.buffer.line_end(line.line));
                if let Some(at) = bullet_marker(&text) {
                    let at = base + marker.range.start + at;
                    marks.push(MarkRange::new(
                        at..at + 1,
                        Mark::Pill(format!("{BULLET_PILL}{}", line.line)),
                    ));
                }
            }
        }
        self.text.set_marks(marks);
        let current = self.text.blocks();
        let stale = if blocks.is_empty() {
            current != [Block::Paragraph]
        } else {
            current != blocks.as_slice()
        };
        if stale {
            self.text.set_blocks(blocks);
        }
    }

    /// Moves the task boxes' source line along with the caret.
    fn sync_task_marks(&mut self) -> bool {
        if self.path.is_empty() || self.task_line == Some(self.buffer.byte_to_line(self.text.focus))
        {
            return false;
        }
        self.refresh_fold_marks();
        true
    }

    /// Ticks or clears the task on `line`. The caret stays where it was.
    pub fn toggle_task_line(&mut self, line: usize) -> bool {
        if line >= self.buffer.line_count() {
            return false;
        }
        let text = self.buffer.line(line);
        let Some(task) = task_box(&text) else {
            return false;
        };
        let inner = self.buffer.line_start(line) + task.start + 1;
        let checked = matches!(text.as_bytes().get(task.start + 1), Some(b'x' | b'X'));
        let (anchor, focus) = (self.text.anchor, self.text.focus);
        self.text.undo_group(|text| {
            text.set_selection(inner, inner + 1);
            text.insert(if checked { " " } else { "x" });
            text.set_selection(anchor, focus);
        });
        true
    }

    /// The marker a fold chevron sits on: the `#` run of a heading, the digits and delimiter of
    /// an ordered item, or the single character that opens a bullet or a quote.
    fn fold_marker(&self, line: usize) -> Option<std::ops::Range<usize>> {
        let start = self.buffer.line_start(line);
        let text = self.buffer.slice(start..self.buffer.line_end(line));
        let mut chars = text.char_indices();
        let (offset, first) = chars.find(|(_, c)| !c.is_whitespace())?;
        let mut len = first.len_utf8();
        match first {
            '#' => {
                for (at, c) in chars {
                    if c != '#' {
                        break;
                    }
                    len = at + 1 - offset;
                }
            }
            c if c.is_ascii_digit() => {
                for (at, c) in chars {
                    len = at + c.len_utf8() - offset;
                    if !c.is_ascii_digit() {
                        break;
                    }
                }
            }
            _ => {}
        }
        Some(start + offset..start + offset + len)
    }

    /// Opens every fold that hides `line`, so a jump lands on text the fold does not hide.
    fn reveal_line(&mut self, line: usize) {
        if self.folds.unfold_containing(line, &self.fold_ranges) {
            self.refresh_fold_marks();
        }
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
        let shift = |at: usize| at.saturating_sub(self.prefix.len());
        let (start, end) = (shift(range.start), shift(range.end));
        self.select_body_range(start..end);
    }

    /// Selects `range`, bytes of the body, after opening every fold it touches, as a search hit
    /// or a find step does.
    pub(crate) fn select_body_range(&mut self, range: std::ops::Range<usize>) {
        let start = range.start.min(self.text.text.len());
        let end = range.end.min(self.text.text.len()).max(start);
        self.reveal_line(self.buffer.byte_to_line(start));
        self.reveal_line(self.buffer.byte_to_line(end));
        self.text.set_selection(start, end);
    }

    /// Puts the caret at `offset` of the whole file, as the outline does. Offsets inside the
    /// frontmatter land at the start of the body, and a collapsed block around the target opens.
    pub fn reveal_source_offset(&mut self, offset: usize) {
        let skipped = self.prefix.len() + usize::from(self.needs_fence_newline());
        let at = offset.saturating_sub(skipped).min(self.text.text.len());
        self.reveal_line(self.buffer.byte_to_line(at));
        self.text.set_caret(at);
    }

    fn caret_on_heading(&mut self, needle: &str) {
        let body = self.text.text.clone();
        if let Some(at) = body.find(needle) {
            let start = body[..at].rfind('\n').map_or(0, |index| index + 1);
            self.reveal_line(self.buffer.byte_to_line(start));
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

/// The line a fold chevron's pill id names, or `None` for a pill this editor does not own.
fn fold_pill_line(id: &str) -> Option<usize> {
    id.strip_prefix(FOLD_PILL)?.parse().ok()
}

impl State {
    /// The active tab's id when it shows a note in the live editor.
    pub fn active_editor_tab_id(&self) -> Option<u64> {
        let pane = self.panes.get(self.active_pane)?;
        let tab = pane.tabs.get(pane.active)?;
        (!tab.graph && !tab.editor.path.is_empty()).then_some(tab.id)
    }

    /// Folds or unfolds the block that starts at `line` in tab `id`. Returns whether the press
    /// was taken, so a chevron never falls through to caret placement.
    pub fn toggle_editor_fold(&mut self, id: u64, line: usize, _tx: &mut Tx) -> bool {
        let Some(tab) = self.tab_with_id_mut(id) else {
            return false;
        };
        if tab.editor.mode != Mode::Live || tab.editor.path.is_empty() {
            return false;
        }
        tab.editor.toggle_fold(line);
        true
    }

    /// Ticks or clears the task on `line` of tab `id`. Returns whether the press was taken.
    pub fn toggle_editor_task(&mut self, id: u64, line: usize, tx: &mut Tx) -> bool {
        let Some(tab) = self.tab_with_id_mut(id) else {
            return false;
        };
        if tab.editor.mode != Mode::Live || !tab.editor.toggle_task_line(line) {
            return false;
        }
        self.editor_changed(id, tx);
        true
    }

    /// Opens every fold the caret moved into, after a click, an arrow key or a command.
    pub fn editor_caret_changed(&mut self, id: u64) {
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.sync_task_marks();
            tab.editor.sync_folds_to_caret();
        }
    }

    /// Runs a fold action on the active tab's editor. Returns whether it changed the folds.
    fn edit_folds(&mut self, action: impl FnOnce(&mut EditorTab) -> bool) -> bool {
        let Some(id) = self.active_editor_tab_id() else {
            return false;
        };
        let Some(tab) = self.tab_with_id_mut(id) else {
            return false;
        };
        action(&mut tab.editor)
    }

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
        // Task checkboxes exist only in Live Preview; Source shows every box as text.
        tab.editor.refresh_fold_marks();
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
        let next = if mode.is_editable() {
            Mode::Reading
        } else {
            Mode::Live
        };
        self.set_editor_mode(pane, next);
        if next == Mode::Reading {
            tx.focus(pane_viewport(pane), true);
            if self.settings.config.vim.enabled {
                self.vim.context = crate::vim::Context::Reading;
            }
        } else if self.settings.config.vim.enabled {
            crate::vim::focus_note(self, pane, tx);
        }
    }

    pub fn toggle_source_mode(&mut self, pane: usize, tx: &mut Tx) {
        let mode = match self
            .panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
        {
            Some(tab) => tab.editor.mode,
            None => return,
        };
        let next = if mode == Mode::Source {
            Mode::Live
        } else {
            Mode::Source
        };
        self.set_editor_mode(pane, next);
        if next.is_editable() {
            tx.focus(pane_key(pane, "editor"), true);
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
                state.note_vault_written();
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
            state.note_vault_written();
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

/// Rune's rich palette for the editor field. Its quote bar is hidden because Margen's line
/// fills paint the callout's tone or the quote's accent instead.
#[allow(clippy::field_reassign_with_default)] // `RichStyle` is non-exhaustive.
fn rich_palette() -> RichStyle {
    let mut style = RichStyle::default();
    style.quote_bar = Color::TRANSPARENT;
    style
}

/// The ranges of `<u>...</u>` pairs on one line, outside inline code: the two tags and the
/// text between them. Only the bare tags count, with no attributes and not escaped, the same
/// bounded form the reading view underlines; anything else stays text.
fn underline_runs(
    text: &str,
    code: &[std::ops::Range<usize>],
) -> Vec<(
    std::ops::Range<usize>,
    std::ops::Range<usize>,
    std::ops::Range<usize>,
)> {
    let lower = text.to_ascii_lowercase();
    let free = |at: usize, len: usize| {
        !text[..at].ends_with('\\')
            && !code
                .iter()
                .any(|range| range.start < at + len && at < range.end)
    };
    let mut runs = Vec::new();
    let mut open = None;
    for (at, _) in lower.match_indices('<') {
        if lower[at..].starts_with("<u>") && free(at, 3) {
            open = Some(at);
        } else if lower[at..].starts_with("</u>")
            && free(at, 4)
            && let Some(start) = open.take()
            && at > start + 3
        {
            runs.push((start..start + 3, start + 3..at, at..at + 4));
        }
    }
    runs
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
    // Every line is drawn, so the hidden set is a mask once per frame instead of a fold scan
    // per line: a note with thousands of collapsed blocks would otherwise be quadratic.
    let visible: Option<Vec<bool>> = (!editor.folds.is_empty()).then(|| {
        let line_count = editor.buffer.line_count();
        let mut visible = vec![false; line_count];
        for line in editor.folds.visible_lines(line_count, &editor.fold_ranges) {
            visible[line] = true;
        }
        visible
    });
    let mut decorator = editor.decorator.borrow_mut();
    let lines = match editor.pending_edit.take() {
        Some(edit) => decorator.decorate_after_edit(&editor.buffer, &active, edit),
        None => decorator.decorate_active(&editor.buffer, &active),
    };
    // The table the caret is in shows its pipes as source; every other table's rules fade.
    let active_table = table_lines_around(&editor.buffer, active.first().copied());
    // The open fence's language and the byte its body starts at, while walking a code block.
    let mut fence: Option<(Option<String>, usize)> = None;
    // The tone of the callout the walk is inside, from its `[!type]` line to the quote's end.
    let mut callout_tone: Option<Color> = None;
    // Where the last quote fill ends, so the next quote line can extend it.
    let mut quote_run_end: Option<usize> = None;
    let highlight = |spans: &mut Vec<Span>, lang: Option<String>, start: usize, stop: usize| {
        if stop <= start {
            return;
        }
        let body = editor.buffer.slice(start..stop);
        spans.extend(
            reading::code_spans(theme, lang.as_deref(), &body, start)
                .into_iter()
                .filter(|span| {
                    let line = editor.buffer.byte_to_line(span.start as usize);
                    visible
                        .as_ref()
                        .is_none_or(|visible| visible.get(line).copied().unwrap_or(true))
                }),
        );
    };
    for line in lines {
        let base = editor.buffer.line_start(line.line);
        let end = editor.buffer.line_end(line.line);
        if line.is_fence {
            match fence.take() {
                Some((lang, start)) => highlight(&mut spans, lang, start, base),
                None => {
                    let lang = fence_lang(&editor.buffer.slice(base..end));
                    fence = Some((lang, next_line_start(&editor.buffer, line.line)));
                }
            }
        }
        if !line.in_code && !active_table.contains(&line.line) {
            table_spans(theme, &editor.buffer.slice(base..end), base, &mut spans);
        }
        let folded = editor.folds.is_folded(line.line);
        let hidden = visible
            .as_ref()
            .and_then(|visible| visible.get(line.line))
            .is_some_and(|visible| !visible);
        if folded && end > base {
            fills.push(
                LineFill::new(base, end)
                    .bg(theme.accent.alpha(0.07))
                    .radius(3.0),
            );
        } else if active.contains(&line.line)
            && !line.in_code
            && theme.cursor_line.a > 0.0
            && end > base
        {
            fills.push(LineFill::new(base, end).bg(theme.cursor_line).radius(0.0));
        }
        if let Some(opener) = callout_opener(&editor.buffer.slice(base..end)) {
            let (tone, _) = reading::callout_style(theme, &opener.kind.to_ascii_lowercase());
            callout_tone = Some(tone);
            if !active.contains(&line.line) {
                // Off the caret's line the `[!type]` reads as a small badge in the callout's
                // tone and the title in its ink; the brackets and fold sign take no room. The
                // bytes stay in place, so the caret's line shows the source.
                let at = |range: &std::ops::Range<usize>| base + range.start..base + range.end;
                for hidden in [&opener.open, &opener.close] {
                    let hidden = at(hidden);
                    spans.push(Span::new(hidden.start, hidden.end).size(CONCEALED_SIZE));
                }
                let kind = at(&opener.kind_range);
                spans.push(
                    Span::new(kind.start, kind.end)
                        .size(theme.note_size * 0.8)
                        .weight(650.0)
                        .color(tone)
                        .bg(tone.alpha(if theme.dark { 0.16 } else { 0.12 }), 4.0),
                );
                let title = at(&opener.title);
                if title.start < title.end {
                    spans.push(Span::new(title.start, title.end).weight(600.0).color(tone));
                }
            }
        } else if !line
            .spans
            .iter()
            .any(|styled| matches!(styled.syntax, Syntax::Quote))
        {
            callout_tone = None;
        }
        let in_quote = line
            .spans
            .iter()
            .any(|styled| matches!(styled.syntax, Syntax::Quote));
        if line.in_code {
            if end > base {
                fills.push(LineFill::new(base, end).bg(theme.code_bg).radius(0.0));
            }
            spans.push(
                Span::new(base, end)
                    .mono()
                    .size(theme.note_code().size)
                    .color(theme.text_normal),
            );
        } else if line
            .spans
            .iter()
            .any(|styled| matches!(styled.syntax, Syntax::Quote))
            && end > base
        {
            // A soft tint carries the block; the quote indent keeps wrapped lines inside it.
            // A callout's lines take its tone; a plain quote keeps the neutral wash. The block
            // indent leaves the rail its own column, clear of the text.
            let (wash, bar) = match callout_tone {
                Some(tone) => (
                    tone.alpha(if theme.dark { 0.075 } else { 0.065 }),
                    Some((3.0, tone)),
                ),
                None => (theme.md.quote_bg, Some((2.0, theme.md.quote))),
            };
            // Consecutive quote lines share one fill, so the wash runs unbroken through the
            // gaps between lines.
            let extend = quote_run_end == Some(base.saturating_sub(1));
            let start = match fills.last() {
                Some(last) if extend => last.range().start,
                _ => base,
            };
            let mut fill = LineFill::new(start, end).bg(wash).radius(QUOTE_RADIUS);
            if let Some((width, color)) = bar {
                fill = fill.left_bar(width, color);
            }
            match fills.last_mut() {
                Some(last) if extend => *last = fill,
                _ => fills.push(fill),
            }
            quote_run_end = Some(end);
        }
        if editor.mode == Mode::Live && editor.task_line != Some(line.line) {
            let text = editor.buffer.slice(base..end);
            if let (Some(task), Some(at)) = (task_box(&text), bullet_marker(&text)) {
                // A task's checkbox stands in for its bullet, as in Obsidian: the `- ` before
                // the box takes no room off the caret's line.
                spans.push(Span::new(base + at, base + task.start).size(CONCEALED_SIZE));
            }
        }
        for styled in &line.spans {
            let start = base + styled.range.start;
            let stop = base + styled.range.end;
            if start >= stop {
                continue;
            }
            let span = match styled.syntax {
                Syntax::Heading(level) => {
                    let index = usize::from(level.clamp(1, 6)) - 1;
                    Span::new(start, stop)
                        .size(theme.heading(level).size)
                        .weight(600.0)
                        .color(theme.md.headings[index])
                }
                Syntax::Bold => Span::new(start, stop).weight(600.0).color(theme.md.bold),
                Syntax::Italic => Span::new(start, stop).italic().color(theme.md.italic),
                Syntax::Strike => {
                    strikes.push((start, stop, Some(theme.text_muted)));
                    Span::new(start, stop).color(theme.md.strike)
                }
                Syntax::InlineCode => Span::new(start, stop)
                    .mono()
                    .size(theme.note_code().size)
                    .color(theme.md.code)
                    .bg(inline_code_bg(theme, in_quote), 2.0),
                Syntax::Highlight => Span::new(start, stop)
                    .color(theme.md.highlight_fg)
                    .bg(theme.md.highlight_bg, 2.0),
                Syntax::Link => {
                    let mut span = Span::new(start, stop).color(theme.link);
                    if theme.md.link_underline.a > 0.0 {
                        span = span.underline(theme.md.link_underline);
                    }
                    span
                }
                Syntax::Tag => Span::new(start, stop)
                    .color(theme.md.tag)
                    .bg(theme.md.tag_bg, 3.0),
                Syntax::WikiLink => {
                    let target = editor.buffer.slice(start..stop);
                    let resolved = state.resolve_link(&note.path, &target).is_some();
                    if resolved {
                        let mut span = Span::new(start, stop).color(theme.link);
                        if theme.md.link_underline.a > 0.0 {
                            span = span.underline(theme.md.link_underline);
                        }
                        span
                    } else {
                        Span::new(start, stop)
                            .color(theme.text_muted)
                            .underline(theme.text_muted)
                    }
                }
                Syntax::ListMarker => Span::new(start, stop).color(theme.md.list_marker),
                // Off the caret's line the rail stands for the `>` markers. The quote block's
                // indent is the rail's gutter, so the markers take no room: a kept `> ` would
                // push the first line right of the lines that wrap under it.
                Syntax::Quote if !active.contains(&line.line) => {
                    Span::new(start, stop).size(CONCEALED_SIZE)
                }
                Syntax::Quote => Span::new(start, stop).color(theme.text_faint),
                Syntax::Task { .. }
                    if stop == start + 3
                        && editor.mode == Mode::Live
                        && editor.task_line != Some(line.line) =>
                {
                    // The box draws as a square checkbox image in place of its inner character
                    // (`checkbox`); the brackets take no room.
                    spans.push(Span::new(start, start + 1).size(CONCEALED_SIZE));
                    spans.push(Span::new(stop - 1, stop).size(CONCEALED_SIZE));
                    continue;
                }
                Syntax::Task { .. } => Span::new(start, stop).color(theme.text_faint),
            };
            spans.push(span);
        }
        if !line.in_code && editor.mode == Mode::Live {
            let text = editor.buffer.slice(base..end);
            if text.contains('<') {
                let code: Vec<_> = line
                    .spans
                    .iter()
                    .filter(|styled| matches!(styled.syntax, Syntax::InlineCode))
                    .map(|styled| styled.range.clone())
                    .collect();
                let revealed = active.contains(&line.line);
                for (open, body, close) in underline_runs(&text, &code) {
                    spans.push(
                        Span::new(base + body.start, base + body.end)
                            .color(theme.md.underline)
                            .underline(theme.md.underline),
                    );
                    for tag in [open, close] {
                        let tag = Span::new(base + tag.start, base + tag.end);
                        spans.push(if revealed {
                            tag.color(theme.text_faint)
                        } else {
                            tag.size(CONCEALED_SIZE)
                        });
                    }
                }
            }
        }
        for range in &line.conceal {
            let start = base + range.start;
            let stop = base + range.end;
            if start < stop {
                // Rune cannot remove bytes from an editable field, so a concealed marker shapes
                // at a size too small to take room or draw ink; the caret's line reveals it.
                spans.push(Span::new(start, stop).size(CONCEALED_SIZE));
            }
        }
        if hidden && end > base {
            // A collapsed body stays in the field, because Rune cannot elide its lines, so it
            // reads as inactive text until the chevron opens it.
            spans.push(Span::new(base, end).color(theme.text_faint));
        }
    }
    if let Some((lang, start)) = fence.take() {
        // An unclosed fence runs to the end of the note, as Markdown reads it.
        highlight(&mut spans, lang, start, editor.buffer.len_bytes());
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

/// The surface behind inline code. Inside a quote or callout wash the plain code surface
/// nearly vanishes, so it steps toward the text there to keep its edge.
pub(crate) fn inline_code_bg(theme: &Theme, in_quote: bool) -> Color {
    if in_quote {
        theme
            .code_bg
            .mix(theme.text_normal, if theme.dark { 0.07 } else { 0.05 })
    } else {
        theme.code_bg
    }
}

/// Whether `line` is a row of a pipe table.
fn is_table_row(line: &str) -> bool {
    let line = line.trim();
    line.len() > 1 && line.starts_with('|')
}

/// Every line of the pipe table that holds `line`, or none when it is not in one.
fn table_lines_around(buffer: &Buffer, line: Option<usize>) -> BTreeSet<usize> {
    let mut lines = BTreeSet::new();
    let Some(line) = line.filter(|&line| is_table_row(&buffer.line(line))) else {
        return lines;
    };
    let mut first = line;
    while first > 0 && is_table_row(&buffer.line(first - 1)) {
        first -= 1;
    }
    let mut last = line;
    while last + 1 < buffer.line_count() && is_table_row(&buffer.line(last + 1)) {
        last += 1;
    }
    lines.extend(first..=last);
    lines
}

/// A table row's pipes, and its whole delimiter row, in the hairline color: the cells lead and
/// the rules recede, while every byte stays editable source.
fn table_spans(theme: &Theme, text: &str, base: usize, spans: &mut Vec<Span>) {
    if !is_table_row(text) {
        return;
    }
    let rule = theme.text_faint.alpha(0.45);
    let delimiter = text
        .trim()
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
    if delimiter {
        spans.push(Span::new(base, base + text.len()).color(rule));
        return;
    }
    for (at, c) in text.char_indices() {
        if c == '|' && !text[..at].ends_with('\\') {
            spans.push(Span::new(base + at, base + at + 1).color(rule));
        }
    }
}

/// The language a fence's opening marker names, such as `rust` in "```rust".
fn fence_lang(marker: &str) -> Option<String> {
    marker
        .trim_start()
        .trim_start_matches(['`', '~'])
        .split_whitespace()
        .next()
        .map(str::to_owned)
}

/// The byte the line after `line` starts at, or the end of the buffer on the last line.
fn next_line_start(buffer: &Buffer, line: usize) -> usize {
    if line + 1 < buffer.line_count() {
        buffer.line_start(line + 1)
    } else {
        buffer.len_bytes()
    }
}

/// Source mode keeps every byte in one monospace size and weight. Markdown markers turn faint,
/// headings keep the body ink at a heavier weight and fenced code takes the reading view's
/// highlighting, so structure reads without changing the layout of the raw text.
fn source_spans(theme: &Theme, tab: &Tab) -> Vec<Span> {
    let editor = &tab.editor;
    let mut spans = Vec::new();
    let active = active_lines((editor.text.anchor, editor.text.focus), &editor.buffer);
    let mut decorator = editor.decorator.borrow_mut();
    let lines = match editor.pending_edit.take() {
        Some(edit) => decorator.decorate_after_edit(&editor.buffer, &active, edit),
        None => decorator.decorate_active(&editor.buffer, &active),
    };
    let mut fence: Option<(Option<String>, usize)> = None;
    for line in lines {
        let base = editor.buffer.line_start(line.line);
        let end = editor.buffer.line_end(line.line);
        if line.in_frontmatter && end > base {
            spans.push(Span::new(base, end).color(theme.text_muted));
            continue;
        }
        if line.is_fence {
            spans.push(Span::new(base, end).color(theme.text_faint));
            match fence.take() {
                Some((lang, start)) if base > start => {
                    let body = editor.buffer.slice(start..base);
                    spans.extend(reading::code_spans(theme, lang.as_deref(), &body, start));
                }
                Some(_) => {}
                None => {
                    let lang = fence_lang(&editor.buffer.slice(base..end));
                    fence = Some((lang, next_line_start(&editor.buffer, line.line)));
                }
            }
            continue;
        }
        if line.in_code {
            continue;
        }
        for styled in &line.spans {
            let (start, stop) = (base + styled.range.start, base + styled.range.end);
            if start >= stop {
                continue;
            }
            spans.push(match styled.syntax {
                Syntax::Heading(_) | Syntax::Bold => Span::new(start, stop).weight(600.0),
                Syntax::Italic => Span::new(start, stop).italic(),
                Syntax::Link | Syntax::WikiLink => Span::new(start, stop).color(theme.link),
                Syntax::Tag => Span::new(start, stop).color(theme.accent),
                Syntax::InlineCode => Span::new(start, stop).color(theme.text_muted),
                Syntax::Strike | Syntax::Highlight => continue,
                Syntax::ListMarker | Syntax::Quote | Syntax::Task { .. } => {
                    Span::new(start, stop).color(theme.text_faint)
                }
            });
        }
    }
    if let Some((lang, start)) = fence
        && editor.buffer.len_bytes() > start
    {
        let body = editor.buffer.slice(start..editor.buffer.len_bytes());
        spans.extend(reading::code_spans(theme, lang.as_deref(), &body, start));
    }
    spans
}

/// The live preview or raw source editor: the inline title, the Properties block and the
/// editable body.
pub fn view(theme: &Theme, state: &State, pane: usize, note: &LoadedNote, tab: &Tab) -> El {
    let editor = &tab.editor;
    let source_mode = editor.mode == Mode::Source;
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
    if !source_mode && let Some(block) = crate::properties::block(theme, state, pane, note, &links)
    {
        content = content.child(block);
    }
    let key = pane_key(pane, "editor");
    let tab_id = tab.id;
    // Vim's Normal and Replace modes draw a block over the character in place of the bar, so
    // they never read as Insert.
    let (caret, block) = crate::vim::cursor_look(state, tab, theme);
    let press_key = key.clone();
    let hover_key = key.clone();
    if source_mode {
        let mut spans = source_spans(theme, tab);
        spans.extend(block);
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
        // Source mode is the note's own text, so it grows with the note text like the
        // other two views instead of falling back to the code size.
        let source_font = theme.note_code();
        let field = text_input(
            &editor.text,
            source_font.lh((source_font.size * 1.55).round()),
        )
        .key(key)
        .role("textbox")
        .label(format!("{} source editor", vault::note_title(&note.path)))
        .w_full()
        .color(theme.text_normal)
        .caret(caret, theme.selection_bg)
        .reveal_caret_on_focus(true)
        .spans(spans)
        .on_edit(move |state: &mut State| state.editor_text_mut(tab_id))
        .on_input_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            input_key(state, tab_id, event, tx)
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            state.editor_changed(tab_id, tx);
            state.link_complete_changed(tab_id, true);
        })
        .on_input_selection(move |state: &mut State, _: &mut Tx| {
            state.editor_caret_changed(tab_id);
            state.link_complete_changed(tab_id, false);
            crate::vim::editor_selection_changed(state, tab_id);
        })
        .on_focus_change(move |state: &mut State, focused, _: &mut Tx| {
            if focused {
                crate::vim::editor_focused(state);
            } else {
                state.link_complete_blur(tab_id);
            }
        })
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            let _ = press(state, tab_id, &press_key, tx);
        });
        return content.child(with_ai_menu(state, field, pane, tab_id));
    }
    let (mut spans, strikes, fills) = decorate(theme, state, note, tab);
    spans.extend(block);
    let gutter = fold_gutter(theme, editor, tab_id);
    let (accent, soft, on_accent) = (theme.accent, theme.accent_soft, theme.on_accent);
    // A task pill's id names its line; whether it is ticked is read from the text it covers.
    let checked_lines: BTreeSet<usize> = editor
        .text
        .pills()
        .filter_map(|(range, id)| {
            let line = task_pill_line(id)?;
            matches!(
                editor.text.text.as_bytes().get(range.start),
                Some(b'x' | b'X')
            )
            .then_some(line)
        })
        .collect();
    let task_checked =
        move |id: &str| task_pill_line(id).is_some_and(|line| checked_lines.contains(&line));
    let note_size = theme.note_size;
    let square = theme.md.square_checkbox;
    let box_edge = if square {
        theme.md.checkbox_color
    } else {
        theme.text_faint.mix(theme.text_muted, 0.4)
    };
    let box_fill = if square {
        theme.md.checkbox_color
    } else {
        accent
    };
    let box_ink = if square { theme.bg_primary } else { on_accent };
    let bullet_ink = theme.md.list_marker;
    let task_side = theme.task_marker();
    // The note face is monospace, so a dot as wide as one character keeps the item text where
    // the `- ` source would put it.
    let marker_advance = (theme.note_size * 0.6).round();
    let rich_style = rich_palette();
    let field = text_input(&editor.text, theme.note(400.0))
        .key(key)
        .role("textbox")
        .label(format!("{} editor", vault::note_title(&note.path)))
        .rich_style(rich_style)
        .w_full()
        .color(theme.text_normal)
        .caret(caret, theme.selection_bg)
        .reveal_caret_on_focus(true)
        .spans(spans)
        .strikes(strikes)
        .line_fills(fills)
        .pill_icon(move |id| fold_pill_line(id).map(|_| &icons::CHEVRON_RIGHT))
        .pill_inline_image(move |id| {
            if id.starts_with(BULLET_PILL) {
                return Some(crate::list_marks::bullet(
                    note_size,
                    marker_advance,
                    bullet_ink,
                ));
            }
            task_pill_line(id)?;
            Some(crate::list_marks::image(
                note_size,
                crate::list_marks::Look {
                    side: task_side,
                    checked: task_checked(id),
                    square,
                    edge: box_edge,
                    fill: box_fill,
                    ink: box_ink,
                },
            ))
        })
        .pill_style(move |_| {
            // Only a collapsed block keeps a chip: a soft accent tag on its marker.
            PillStyle::new()
                .bg(soft)
                .fg(accent)
                .radius(5.0)
                .pad_x(3.0)
                .margin_x(2.0)
        })
        .on_pill_press(
            move |state: &mut State, id, _press: PointerPress, tx: &mut Tx| {
                if let Some(line) = task_pill_line(id) {
                    return state.toggle_editor_task(tab_id, line, tx);
                }
                let Some(line) = fold_pill_line(id) else {
                    return false;
                };
                state.toggle_editor_fold(tab_id, line, tx)
            },
        )
        .on_edit(move |state: &mut State| state.editor_text_mut(tab_id))
        .on_input_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            input_key(state, tab_id, event, tx)
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            state.editor_changed(tab_id, tx);
            state.link_complete_changed(tab_id, true);
        })
        .on_input_selection(move |state: &mut State, _: &mut Tx| {
            state.editor_caret_changed(tab_id);
            state.link_complete_changed(tab_id, false);
            crate::vim::editor_selection_changed(state, tab_id);
        })
        .on_focus_change(move |state: &mut State, focused, _: &mut Tx| {
            if focused {
                crate::vim::editor_focused(state);
            } else {
                state.link_complete_blur(tab_id);
            }
        })
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            let _ = press(state, tab_id, &press_key, tx);
        });
    let field = with_ai_menu(state, field, pane, tab_id);
    // The field sits inside a band that reaches into the left gutter, so the pointer can leave
    // the text for the chevron without the hovered line clearing under it.
    let mut body = el()
        .w_full()
        .ml(-FOLD_GUTTER)
        .pl(FOLD_GUTTER)
        .on_pointer_move_local(move |state: &mut State, event: PointerEvent, tx: &mut Tx| {
            hover_fold_line(state, tab_id, &hover_key, event, tx);
        })
        .on_hover_change(move |state: &mut State, inside, _: &mut Tx| {
            if !inside {
                set_hover_line(state, tab_id, None);
            }
        })
        .child(field);
    if let Some(chevron) = gutter {
        body = body.child(chevron);
    }
    content.child(body)
}

/// Points left of the text the fold chevron sits in.
const FOLD_GUTTER: f32 = 24.0;

/// The chevron of the open block under the pointer, in the gutter beside its first line, as
/// Obsidian draws it. A collapsed block shows its own chip in the line instead.
fn fold_gutter(theme: &Theme, editor: &EditorTab, tab_id: u64) -> Option<El> {
    let line = editor.hover_line?;
    let (top, bottom) = editor.hover_band?;
    if editor.folds.is_folded(line)
        || !editor
            .fold_ranges
            .iter()
            .any(|range| range.start_line == line)
    {
        return None;
    }
    const SIZE: f32 = 18.0;
    Some(
        el().key(format!("fold-gutter:{tab_id}"))
            .role("button")
            .label(i18n::t(Msg::FoldSection))
            .help(i18n::t(Msg::FoldSection))
            .absolute(
                (FOLD_GUTTER - SIZE) / 2.0 - 1.0,
                top + (bottom - top - SIZE) / 2.0,
            )
            .size(SIZE, SIZE)
            .radius(4.0)
            .center()
            .hover_group_pointer()
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.toggle_editor_fold(tab_id, line, tx);
            })
            .child(
                icon(&icons::CHEVRON_DOWN, 14.0)
                    .color(theme.text_faint)
                    .group_color(theme.text_normal),
            ),
    )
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
    // The link popup belongs to typing: Vim's Normal and Visual mode never see it.
    if crate::vim::editor_inserting(state, tab_id)
        && crate::link_complete::input_key(state, tab_id, event, tx)
    {
        return true;
    }
    // Vim sees the key before the editor's Markdown commands and the shell's hotkeys; a key it
    // leaves alone (a platform shortcut, Enter in Insert mode) goes on to them.
    if crate::vim::editor_active(state, tab_id) && crate::vim::editor_key(state, tab_id, event, tx)
    {
        return true;
    }
    // The field sees the key before the shell's hotkeys, and `Mod+K` is its insert-link
    // command, so the AI bar's chord is taken here while the assistant is on.
    if ai_inline_chord(state, event) {
        state.ai_inline_open(tx);
        return true;
    }
    let Some(command) = command_for(event) else {
        return false;
    };
    let now_ms = (tx.clock() * 1000.0) as u64;
    match state.tab_with_id_mut(tab_id) {
        Some(tab) if tab.editor.mode.is_editable() => {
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

/// Whether `event` is the vault's single-chord binding for the inline AI bar, with AI on.
fn ai_inline_chord(state: &State, event: &KeyEvent) -> bool {
    if !state.settings.config.ai.enabled {
        return false;
    }
    let Some(pressed) =
        crate::binding_chord(event).and_then(|chord| core_config::KeySequence::new(vec![chord]))
    else {
        return false;
    };
    let platform = state.hotkeys.platform();
    state
        .hotkeys
        .bindings()
        .bindings_for(core_config::commands::AI_INLINE)
        .iter()
        .any(|sequence| sequence.matches(&pressed, platform))
}

/// The editor's AI context menu: where it opened and on which tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorAiMenu {
    pub pane: usize,
    pub tab_id: u64,
    pub x: f32,
    pub y: f32,
}

/// A secondary press on the field opens the AI menu while the assistant is on.
fn with_ai_menu(state: &State, field: El, pane: usize, tab_id: u64) -> El {
    if !state.settings.config.ai.enabled {
        return field;
    }
    field.on_secondary_press(move |state: &mut State, press: PointerPress, tx: &mut Tx| {
        state.open_editor_ai_menu(pane, tab_id, press, tx);
    })
}

impl State {
    pub fn open_editor_ai_menu(
        &mut self,
        pane: usize,
        tab_id: u64,
        press: PointerPress,
        tx: &mut Tx,
    ) {
        self.set_active_pane(pane);
        self.editor_ai_menu = Some(EditorAiMenu {
            pane,
            tab_id,
            x: press.x,
            y: press.y,
        });
        tx.focus_when_shown("editor-ai-menu:inline", true);
    }

    /// Closes the editor's AI menu. Returns whether it was open.
    pub(crate) fn close_editor_ai_menu(&mut self) -> bool {
        self.editor_ai_menu.take().is_some()
    }
}

/// The right-click AI actions on the editor: the inline bar, and panel actions on the
/// selection or the note.
pub fn ai_menu(theme: &Theme, state: &State) -> Option<El> {
    let menu = state.editor_ai_menu?;
    if !state.settings.config.ai.enabled {
        return None;
    }
    use crate::ai::strings::Label;
    let es = i18n::active() == i18n::Lang::Es;
    let edit_label = if es { "Editar con IA" } else { "Edit with AI" };
    let caps = crate::commands::hotkey(state, core_config::commands::AI_INLINE);
    let inline_keys = (!caps.is_empty()).then(|| caps.join("+"));
    let rows: [(&str, &str, &'static rune::Icon, Option<&str>); 4] = [
        (
            "editor-ai-menu:inline",
            edit_label,
            &icons::WAND,
            inline_keys.as_deref(),
        ),
        (
            "editor-ai-menu:explain",
            Label::ContextMenuExplain.text(),
            &icons::SPARKLE,
            None,
        ),
        (
            "editor-ai-menu:improve",
            Label::ContextMenuImprove.text(),
            &icons::PENCIL,
            None,
        ),
        (
            "editor-ai-menu:flashcards",
            Label::SuggestCards.text(),
            &icons::SPARKLE,
            None,
        ),
    ];
    const PADDING: f32 = 4.0;
    const WIDTH: f32 = 240.0;
    let height = rows.len() as f32 * theme.menu_row_height() + 2.0 * PADDING + 2.0;
    let x = if state.window_width > 0.0 {
        menu.x.min((state.window_width - WIDTH - 4.0).max(0.0))
    } else {
        menu.x
    };
    let y = if state.window_height > 0.0 {
        menu.y.min((state.window_height - height).max(0.0))
    } else {
        menu.y
    };
    let mut list = rune::col()
        .key("editor-ai-menu")
        .role("menu")
        .label(Label::Title.text())
        .absolute(x, y)
        .w(WIDTH)
        .padding(PADDING)
        .radius(8.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.menu_shadow())
        .modal_tx(true, |state: &mut State, _: &mut Tx| {
            state.editor_ai_menu = None;
        });
    for (index, (key, label, glyph, keys)) in rows.into_iter().enumerate() {
        let mut item = rune::row()
            .key(key)
            .role("menuitem")
            .label(label)
            .focusable(true)
            .press_on_return()
            .hover_group_pointer()
            .w_full()
            .h(theme.menu_row_height())
            .px(8.0)
            .gap(10.0)
            .radius(crate::theme::CONTROL_RADIUS)
            .items_center()
            .hover_fill(theme.menu_hover())
            .focus_fill(theme.menu_hover())
            .no_focus_ring()
            .press_fill(theme.item_active)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                run_ai_menu_item(state, index, tx);
            })
            .child(
                icon(glyph, 15.0)
                    .color(theme.text_faint)
                    .group_color(theme.text_normal),
            )
            .child(
                rune::text(label.to_owned())
                    .font(theme.ui(400.0))
                    .color(theme.text_normal)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate(),
            );
        if let Some(keys) = keys {
            item = item.child(
                rune::text(keys)
                    .font(theme.ui_small(400.0))
                    .color(theme.text_faint)
                    .nowrap(),
            );
        }
        list = list.child(item);
    }
    Some(crate::motion::popover(list, state))
}

/// Runs the editor AI menu's `index`th action on the menu's tab.
fn run_ai_menu_item(state: &mut State, index: usize, tx: &mut Tx) {
    let Some(menu) = state.editor_ai_menu.take() else {
        return;
    };
    if state.active_editor_tab_id() != Some(menu.tab_id) {
        return;
    }
    match index {
        0 => state.ai_inline_open(tx),
        1 | 2 => {
            state.open_ai_panel(tx);
            state.ai_quick_action(if index == 1 {
                core_ai::QuickAction::Explain
            } else {
                core_ai::QuickAction::ImproveWriting
            });
        }
        _ => {
            state.open_ai_panel(tx);
            if state.ai_ready() {
                state.ai_suggest_flashcards();
            }
        }
    }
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

/// The `[ ]` or `[x]` box of a task item, brackets included, after any quote markers, the
/// indentation and the list marker.
fn task_box(line: &str) -> Option<std::ops::Range<usize>> {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at < bytes.len() && matches!(bytes[at], b' ' | b'\t' | b'>') {
        at += 1;
    }
    match bytes.get(at)? {
        b'-' | b'*' | b'+' => at += 1,
        b'0'..=b'9' => {
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            if !matches!(bytes.get(at)?, b'.' | b')') {
                return None;
            }
            at += 1;
        }
        _ => return None,
    }
    if !matches!(bytes.get(at)?, b' ' | b'\t') {
        return None;
    }
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    let inner = *bytes.get(at + 1)?;
    (bytes.get(at) == Some(&b'[')
        && matches!(inner, b' ' | b'x' | b'X')
        && bytes.get(at + 2) == Some(&b']')
        && bytes
            .get(at + 3)
            .is_none_or(|next| matches!(next, b' ' | b'\t')))
    .then_some(at..at + 3)
}

/// The parts of a callout's first line, as byte ranges in that line: `[!` and `]` with any
/// `-` or `+` fold sign, the type between them and the title after them.
struct CalloutOpener {
    kind: String,
    open: std::ops::Range<usize>,
    kind_range: std::ops::Range<usize>,
    close: std::ops::Range<usize>,
    title: std::ops::Range<usize>,
}

fn callout_opener(line: &str) -> Option<CalloutOpener> {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at < bytes.len() && matches!(bytes[at], b' ' | b'\t') {
        at += 1;
    }
    if bytes.get(at) != Some(&b'>') {
        return None;
    }
    at += 1;
    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    let rest = line.get(at..)?;
    if !rest.starts_with("[!") {
        return None;
    }
    let close = rest.find(']')?;
    if close < 3 || rest[2..close].contains(char::is_whitespace) {
        return None;
    }
    let mut stop = at + close + 1;
    if matches!(bytes.get(stop), Some(b'-' | b'+')) {
        stop += 1;
    }
    let mut title = stop;
    while matches!(bytes.get(title), Some(b' ' | b'\t')) {
        title += 1;
    }
    Some(CalloutOpener {
        kind: rest[2..close].to_owned(),
        open: at..at + 2,
        kind_range: at + 2..at + close,
        close: at + close..stop,
        title: title..line.trim_end().len().max(title),
    })
}

/// Where a bullet item's `-`, `*` or `+` sits in `line`, after any indentation and quote
/// markers, when a space follows it.
fn bullet_marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at < bytes.len() && matches!(bytes[at], b' ' | b'\t' | b'>') {
        at += 1;
    }
    (matches!(bytes.get(at)?, b'-' | b'*' | b'+')
        && matches!(bytes.get(at + 1), Some(b' ' | b'\t')))
    .then_some(at)
}

/// The line a task box's pill id names.
fn task_pill_line(id: &str) -> Option<usize> {
    id.strip_prefix(TASK_PILL)?.parse().ok()
}

/// Tracks the line under the pointer so only its fold chevron shows. Moves along the same
/// visual line change nothing and skip both the hit test and the view.
fn hover_fold_line(state: &mut State, tab_id: u64, key: &str, event: PointerEvent, tx: &mut Tx) {
    let (x, y) = (event.window_x, event.window_y);
    // The band is kept in the field's own points, which scroll with it, so it stays valid when
    // the note scrolls under a still pointer.
    let local = event.y;
    let origin = y - local;
    let band = state
        .tab_with_id(tab_id)
        .and_then(|tab| tab.editor.hover_band);
    if band.is_some_and(|(top, bottom)| local >= top && local < bottom) {
        tx.live_only();
        return;
    }
    let key = key.to_owned();
    tx.text_offset_at(key.clone(), x, y, move |state: &mut State, at, tx| {
        let line = state.tab_with_id(tab_id).and_then(|tab| {
            let at = at?;
            let buffer = &tab.editor.buffer;
            (at <= buffer.len_bytes()).then(|| buffer.byte_to_line(at))
        });
        set_hover_line(state, tab_id, line);
        if let Some(at) = at {
            tx.text_line(key, at, move |state: &mut State, line, _| {
                if let Some(tab) = state.tab_with_id_mut(tab_id) {
                    tab.editor.hover_band = line.map(|line| {
                        let top = line.rect[1] - origin;
                        (top, top + line.rect[3])
                    });
                }
            });
        }
    });
}

/// Records the hovered line and forgets the cached band when the pointer leaves.
fn set_hover_line(state: &mut State, tab_id: u64, line: Option<usize>) {
    if let Some(tab) = state.tab_with_id_mut(tab_id) {
        if line.is_none() {
            tab.editor.hover_band = None;
        }
        // The chevron needs the blocks as they are now; an edit while the pointer rested on
        // the note left the lazy list stale.
        if line.is_some() {
            tab.editor.ensure_fold_ranges();
        }
        tab.editor.hover_line = line;
    }
}

pub(crate) fn follow_wikilink(state: &mut State, tab_id: u64, at: usize, tx: &mut Tx) {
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
    // A caret a command or a jump moved without a selection event still moves the task boxes'
    // source line with it.
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            changed |= tab.editor.sync_task_marks();
        }
    }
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

/// The commands the editor registers: `Mod+E` and the palette toggle the same mode per tab, and
/// the fold commands work on the blocks `core_editor::fold` reports for the open note.
pub fn commands() -> Vec<crate::commands::Command> {
    use crate::commands::Command;
    vec![
        Command::new(
            core_config::commands::TOGGLE_READING_VIEW,
            "Toggle reading view",
            |state, tx| {
                let pane = state.active_pane;
                state.toggle_editor_mode(pane, tx);
            },
        ),
        Command::new("markdown:source-mode", "Toggle source mode", |state, tx| {
            let pane = state.active_pane;
            state.toggle_source_mode(pane, tx);
        }),
        Command::new(FOLD_SECTION, "Fold section", |state, _tx| {
            state.edit_folds(EditorTab::fold_section_at_caret);
        })
        .when(|state| state.active_editor_tab_id().is_some()),
        Command::new(UNFOLD_SECTION, "Unfold section", |state, _tx| {
            state.edit_folds(EditorTab::unfold_section_at_caret);
        })
        .when(|state| state.active_editor_tab_id().is_some()),
        Command::new(FOLD_ALL, "Fold all sections", |state, _tx| {
            state.edit_folds(|editor| {
                if editor.fold_ranges().is_empty() {
                    return false;
                }
                editor.fold_all_sections();
                true
            });
        })
        .when(|state| state.active_editor_tab_id().is_some()),
        Command::new(UNFOLD_ALL, "Unfold all sections", |state, _tx| {
            state.edit_folds(|editor| {
                if editor.folded_count() == 0 {
                    return false;
                }
                editor.unfold_all_sections();
                true
            });
        })
        .when(|state| state.active_editor_tab_id().is_some()),
    ]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rune::Tx;

    use super::{EditorTab, FOLD_ALL, FOLD_SECTION, UNFOLD_ALL, UNFOLD_SECTION, fold_pill_line};
    use crate::State;

    /// A vault in the system temp directory, removed on drop. Never the repository's fixtures.
    struct Vault(PathBuf);

    impl Vault {
        fn new(files: &[(&str, &str)]) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after 1970")
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "margen-editor-fold-{}-{unique}",
                std::process::id()
            ));
            for (path, source) in files {
                let file = root.join(path);
                std::fs::create_dir_all(file.parent().expect("a parent")).expect("the folder");
                std::fs::write(file, source).expect("the note");
            }
            Self(root)
        }
    }

    impl Drop for Vault {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open(vault: &Vault, note: &str) -> State {
        let mut state = State::open(vec![vault.0.clone()], true);
        state.open_sync(note).expect("the note opens");
        state.sync_editors();
        state
    }

    fn editor(state: &State) -> &EditorTab {
        &state.panes[0].tabs[0].editor
    }

    fn editor_mut(state: &mut State) -> &mut EditorTab {
        &mut state.panes[0].tabs[0].editor
    }

    fn tab_id(state: &State) -> u64 {
        state.panes[0].tabs[0].id
    }

    fn line_of(editor: &EditorTab, needle: &str) -> usize {
        let at = editor.body().find(needle).expect("the needle");
        editor.buffer.byte_to_line(at)
    }

    #[test]
    fn a_folded_section_marks_its_body_and_keeps_the_rest() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\naquí\n\n# Dos\ntexto\n")]);
        let mut state = open(&vault, "Nota.md");
        let editor = editor_mut(&mut state);
        assert_eq!(editor.fold_ranges().len(), 2);
        assert_eq!(editor.visible_lines(), (0..8).collect::<Vec<usize>>());
        assert_eq!(editor.folded_count(), 0);

        assert!(editor.toggle_fold(0));
        assert!(editor.is_folded(0));
        assert_eq!(editor.visible_lines(), vec![0, 4, 5, 6, 7]);
        assert_eq!(editor.hidden_line_count(), 3);

        // The chevron pill sits on the heading marker, so the runtime draws it there.
        let pill = editor
            .text
            .pills()
            .find(|(_, id)| fold_pill_line(id) == Some(0))
            .expect("a chevron on the heading");
        assert_eq!(pill.0, 0..1);

        assert!(!editor.toggle_fold(0));
        assert_eq!(editor.visible_lines(), (0..8).collect::<Vec<usize>>());
        assert_eq!(editor.hidden_line_count(), 0);
    }

    #[test]
    fn a_chevron_press_folds_and_unfolds_its_section() {
        let vault = Vault::new(&[("Nota.md", "# Uno\ncuerpo\nmás\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();

        assert!(state.toggle_editor_fold(id, 0, &mut tx));
        assert!(editor(&state).is_folded(0));
        assert!(state.toggle_editor_fold(id, 0, &mut tx));
        assert!(!editor(&state).is_folded(0));

        // A tab that does not hold a note has no chevrons to press.
        assert!(!state.toggle_editor_fold(id + 1, 0, &mut tx));
        assert!(!editor(&state).is_folded(0));
    }

    #[test]
    fn a_jump_into_a_folded_section_opens_it() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\naquí\n\n# Dos\ntexto\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let offset = editor(&state).body().find("aquí").expect("the body line");
        let line = editor(&state).buffer.byte_to_line(offset);
        assert!(line > 0);

        // An outline click, a search hit or a `[[Note#heading]]` jump uses these two.
        editor_mut(&mut state).toggle_fold(0);
        editor_mut(&mut state).reveal_source_offset(offset);
        assert!(!editor(&state).is_folded(0));
        assert_eq!(editor(&state).text.focus, offset);

        editor_mut(&mut state).toggle_fold(0);
        let end = offset + "aquí".len();
        editor_mut(&mut state).select_source_range(offset..end);
        assert!(!editor(&state).is_folded(0));
        assert_eq!(editor(&state).text.range(), (offset, end));

        // A find step selects a body range, which also opens the fold around it.
        editor_mut(&mut state).toggle_fold(0);
        editor_mut(&mut state).select_body_range(offset..end);
        assert!(!editor(&state).is_folded(0));
        assert_eq!(editor(&state).text.range(), (offset, end));

        // A caret move by mouse or keyboard opens the fold it lands in.
        editor_mut(&mut state).toggle_fold(0);
        editor_mut(&mut state).text.set_caret(offset);
        state.editor_caret_changed(id);
        assert!(!editor(&state).is_folded(0));
    }

    #[test]
    fn a_callout_is_a_quote_block_so_its_text_wraps_inside_the_card() {
        let vault = Vault::new(&[(
            "Nota.md",
            "intro\n\n> [!note] Rule of thumb\n> Wrapped body text.\n>\n> More body.\n\nafter\n",
        )]);
        let mut state = open(&vault, "Nota.md");
        let editor = editor_mut(&mut state);
        // The callout's four lines indent as one quote, wrapped lines included.
        assert_eq!(editor.text.blocks()[2], rune::Block::Quote);
        assert_eq!(editor.text.blocks()[5], rune::Block::Quote);
        assert_eq!(editor.text.blocks()[6], rune::Block::Paragraph);

        // A line added above moves the callout's blocks down with it.
        editor.text.set_selection(0, 0);
        editor.text.insert("new line\n");
        editor.on_change(0.0);
        assert_eq!(editor.text.blocks()[3], rune::Block::Quote);
        assert_eq!(editor.text.blocks()[6], rune::Block::Quote);
        assert_eq!(editor.text.blocks()[7], rune::Block::Paragraph);
    }

    #[test]
    fn edits_move_folds_and_drop_the_ones_whose_start_is_gone() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\n\n# Dos\n\ntexto\notro\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();
        let dos = line_of(editor(&state), "# Dos");
        editor_mut(&mut state).toggle_fold(dos);
        assert!(editor(&state).is_folded(dos));

        // Two lines typed above everything move the section and its fold with it.
        let body = editor(&state).body().to_owned();
        editor_mut(&mut state)
            .text
            .replace_text(format!("nueva\nnueva\n{body}"));
        state.editor_changed(id, &mut tx);
        assert!(editor(&state).is_folded(dos + 2));
        assert!(
            editor(&state)
                .text
                .pills()
                .any(|(_, id)| fold_pill_line(id) == Some(dos + 2)),
            "the chevron follows the shifted heading"
        );
        assert!(editor(&state).source().starts_with("nueva\nnueva\n# Uno"));

        // Deleting a line above the fold moves it up instead of leaving it on the next line.
        editor_mut(&mut state)
            .text
            .set_selection(0, "nueva\n".len());
        editor_mut(&mut state).text.insert("");
        state.editor_changed(id, &mut tx);
        assert!(editor(&state).is_folded(dos + 1));

        // Removing the folded heading drops the fold instead of pointing at other text.
        let start = editor(&state).body().find("# Dos").expect("the heading");
        let end = start + editor(&state).body()[start..].find('\n').expect("its end") + 1;
        editor_mut(&mut state).text.set_selection(start, end);
        editor_mut(&mut state).text.insert("");
        state.editor_changed(id, &mut tx);
        assert_eq!(editor(&state).folded_count(), 0);
        assert!(editor(&state).body().contains("texto"));
        assert!(editor(&state).source().contains("texto"));
    }

    #[test]
    fn typing_inside_a_folded_body_opens_it_and_keeps_the_edit() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\nmás\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();
        editor_mut(&mut state).toggle_fold(0);
        assert_eq!(editor_mut(&mut state).hidden_line_count(), 3);

        // The caret lands in the collapsed body, which opens it before the text changes.
        let at = editor(&state).body().find("cuerpo").expect("the body") + "cuerpo".len();
        editor_mut(&mut state).text.set_caret(at);
        editor_mut(&mut state).text.insert(" nuevo");
        state.editor_changed(id, &mut tx);
        assert!(!editor(&state).is_folded(0));
        assert!(editor(&state).body().contains("cuerpo nuevo"));
        assert!(editor(&state).source().contains("cuerpo nuevo"));
    }

    #[test]
    fn the_palette_folds_and_unfolds_sections() {
        let vault = Vault::new(&[(
            "Nota.md",
            "# Uno\n\ncuerpo\n\n# Dos\ntexto\n\n- item\n  - hijo\n",
        )]);
        let mut state = open(&vault, "Nota.md");
        let mut tx = Tx::default();
        let ranges = editor_mut(&mut state).fold_ranges().len();
        assert!(ranges > 2);

        crate::commands::run(&mut state, FOLD_ALL, &mut tx);
        assert_eq!(editor(&state).folded_count(), ranges);
        assert!(editor_mut(&mut state).hidden_line_count() > 0);

        // A caret that a fold hides moves to the fold's start line instead of staying inside.
        let focus = editor(&state)
            .buffer
            .byte_to_line(editor(&state).text.focus);
        assert!(editor_mut(&mut state).visible_lines().contains(&focus));

        crate::commands::run(&mut state, UNFOLD_ALL, &mut tx);
        assert_eq!(editor(&state).folded_count(), 0);
        assert_eq!(editor_mut(&mut state).hidden_line_count(), 0);

        // Fold section takes the innermost block around the caret.
        let at = editor(&state).body().find("hijo").expect("the nested item");
        editor_mut(&mut state).text.set_caret(at);
        crate::commands::run(&mut state, FOLD_SECTION, &mut tx);
        assert_eq!(editor(&state).folded_count(), 1);

        crate::commands::run(&mut state, UNFOLD_SECTION, &mut tx);
        assert_eq!(editor(&state).folded_count(), 0);
    }

    #[test]
    fn typing_without_a_fold_keeps_the_blocks_available() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\n\n# Dos\ntexto\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();

        // No block is folded, so the ranges are only recomputed when something asks for them.
        editor_mut(&mut state)
            .text
            .set_selection(usize::MAX, usize::MAX);
        editor_mut(&mut state).text.insert("\n\nmas");
        state.editor_changed(id, &mut tx);
        assert!(editor_mut(&mut state).fold_ranges().iter().any(|range| {
            matches!(range.kind, core_editor::FoldKind::Heading(1)) && range.start_line == 0
        }));

        // A heading after the edited paragraph still folds the body it now owns.
        let dos = line_of(editor(&state), "# Dos");
        assert!(editor_mut(&mut state).toggle_fold(dos));
        assert!(editor(&state).is_folded(dos));
        assert!(editor_mut(&mut state).hidden_line_count() >= 1);
    }

    #[test]
    fn task_and_bullet_pills_follow_the_caret_line() {
        let vault = Vault::new(&[("Nota.md", "Intro\n\n- item\n- [ ] task\n")]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();
        let ids = |state: &State| {
            editor(state)
                .text
                .pills()
                .map(|(_, id)| id.to_owned())
                .collect::<Vec<_>>()
        };

        editor_mut(&mut state).text.set_caret(0);
        state.editor_caret_changed(id);
        let marks = ids(&state);
        assert!(marks.iter().any(|id| id == "bullet:2"));
        assert!(marks.iter().any(|id| id == "task:3"));

        // The caret's line shows its source, so its task pill gives way to `[ ]`.
        let at = editor(&state)
            .body()
            .find("- [ ] task")
            .expect("the task line");
        editor_mut(&mut state).text.set_caret(at);
        state.editor_caret_changed(id);
        let marks = ids(&state);
        assert!(!marks.iter().any(|id| id == "task:3"));
        assert!(marks.iter().any(|id| id == "bullet:2"));

        // Typing on another line keeps the task box on its own.
        editor_mut(&mut state).text.set_caret(0);
        editor_mut(&mut state).text.insert("Nueva ");
        state.editor_changed(id, &mut tx);
        let marks = ids(&state);
        assert!(marks.iter().any(|id| id == "task:3"));
    }

    #[test]
    fn a_folded_bullet_keeps_its_chevron_instead_of_a_dot() {
        let vault = Vault::new(&[("Nota.md", "Intro\n\n- item\n  - child\n")]);
        let mut state = open(&vault, "Nota.md");
        editor_mut(&mut state).toggle_fold(2);
        let marks = editor(&state)
            .text
            .pills()
            .map(|(_, id)| id.to_owned())
            .collect::<Vec<_>>();
        assert!(marks.iter().any(|id| id == "fold:2"));
        assert!(!marks.iter().any(|id| id == "bullet:2"));
    }

    #[test]
    fn another_note_opens_unfolded() {
        let vault = Vault::new(&[("Uno.md", "# Uno\ncuerpo\n"), ("Dos.md", "# Dos\ncuerpo\n")]);
        let mut state = open(&vault, "Uno.md");
        editor_mut(&mut state).toggle_fold(0);
        assert!(editor(&state).is_folded(0));

        state.open_sync("Dos.md").expect("the second note opens");
        state.sync_editors();
        assert_eq!(editor(&state).folded_count(), 0);
        assert_eq!(editor(&state).body(), "# Dos\ncuerpo\n");
        assert_eq!(editor_mut(&mut state).fold_ranges().len(), 1);
    }

    #[test]
    fn a_folded_note_renders_with_its_chevrons() {
        let vault = Vault::new(&[("Nota.md", "# Uno\n\ncuerpo\n\n# Dos\n\ntexto\n")]);
        let mut state = open(&vault, "Nota.md");
        editor_mut(&mut state).toggle_fold(0);
        let mut rt = rune::Runtime::new(
            state,
            crate::view,
            (1000.0, 700.0),
            rune::Env::new(true, 1.0),
        );
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.frame(0.0);
        assert!(rt.state.panes[0].tabs[0].editor.is_folded(0));
        assert_eq!(rt.state.panes[0].tabs[0].editor.folded_count(), 1);
    }

    #[test]
    fn only_fold_pill_ids_name_a_line() {
        assert_eq!(fold_pill_line("fold:12"), Some(12));
        assert_eq!(super::bullet_marker("  - item"), Some(2));
        assert_eq!(super::bullet_marker("> * quoted"), Some(2));
        assert_eq!(super::bullet_marker("-not a bullet"), None);
        assert_eq!(super::bullet_marker("--- rule"), None);
        let opener =
            super::callout_opener("> [!warning]- Collapsed by default").expect("a callout");
        let line = "> [!warning]- Collapsed by default";
        assert_eq!(&line[opener.open.clone()], "[!");
        assert_eq!(&line[opener.kind_range.clone()], "warning");
        assert_eq!(&line[opener.close.clone()], "]-");
        assert_eq!(&line[opener.title.clone()], "Collapsed by default");
        assert!(super::callout_opener("> [!not a type] text").is_none());
        assert!(super::callout_opener("plain [!note]").is_none());
        assert_eq!(fold_pill_line("url:12"), None);
        assert_eq!(fold_pill_line("fold:x"), None);
    }

    #[test]
    fn source_mode_draws_no_chips_and_live_rebuilds_them_without_touching_the_text() {
        let vault = Vault::new(&[(
            "Nota.md",
            "Intro\n\n- item\n  - child\n- [ ] task\n- [x] done\n",
        )]);
        let mut state = open(&vault, "Nota.md");
        let id = tab_id(&state);
        let mut tx = Tx::default();
        let pills = |state: &State| {
            let mut ids = editor(state)
                .text
                .pills()
                .map(|(_, id)| id.to_owned())
                .collect::<Vec<_>>();
            ids.sort();
            ids
        };
        editor_mut(&mut state).toggle_fold(2);
        editor_mut(&mut state).text.set_caret(0);
        state.editor_caret_changed(id);
        let live = pills(&state);
        assert!(live.iter().any(|id| id == "fold:2"));
        assert!(live.iter().any(|id| id.starts_with("task:")));

        // An edit made in Live Preview, then a selection, both survive the round trip.
        editor_mut(&mut state).text.insert("Hola ");
        state.editor_changed(id, &mut tx);
        editor_mut(&mut state).text.set_selection(1, 4);
        let text = editor(&state).text.text.clone();

        crate::commands::run(&mut state, "markdown:source-mode", &mut tx);
        assert_eq!(state.active_mode(), super::Mode::Source);
        assert!(
            pills(&state).is_empty(),
            "source mode draws every marker as text"
        );
        assert_eq!(editor(&state).text.text, text);
        assert_eq!(
            (editor(&state).text.anchor, editor(&state).text.focus),
            (1, 4)
        );

        crate::commands::run(&mut state, "markdown:source-mode", &mut tx);
        assert_eq!(state.active_mode(), super::Mode::Live);
        assert_eq!(pills(&state), live, "live preview rebuilds the same chips");
        assert_eq!(editor(&state).text.text, text);
        assert_eq!(
            (editor(&state).text.anchor, editor(&state).text.focus),
            (1, 4)
        );
        assert!(
            editor(&state).is_folded(2),
            "the fold waited through source mode"
        );

        // Undo still reaches the edit made before the round trip.
        editor_mut(&mut state).text.undo();
        state.editor_changed(id, &mut tx);
        assert!(!editor(&state).text.text.contains("Hola "));
    }

    #[test]
    fn source_mode_toggles_cleanly_and_remains_editable() {
        let vault = Vault::new(&[("Nota.md", "# Heading\n\nBody text\n")]);
        let mut state = open(&vault, "Nota.md");
        let mut tx = Tx::default();
        assert_eq!(state.active_mode(), super::Mode::Live);

        crate::commands::run(&mut state, "markdown:source-mode", &mut tx);
        assert_eq!(state.active_mode(), super::Mode::Source);
        assert!(state.active_mode().is_editable());

        crate::commands::run(
            &mut state,
            core_config::commands::TOGGLE_READING_VIEW,
            &mut tx,
        );
        assert_eq!(state.active_mode(), super::Mode::Reading);
        assert!(!state.active_mode().is_editable());

        crate::commands::run(&mut state, "markdown:source-mode", &mut tx);
        assert_eq!(state.active_mode(), super::Mode::Source);

        let mut rt = rune::Runtime::new(
            state,
            crate::view,
            (1000.0, 700.0),
            rune::Env::new(true, 1.0),
        );
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        assert!(
            rt.find("pane:0:editor").is_some(),
            "source mode still renders the editor field"
        );
    }
}
