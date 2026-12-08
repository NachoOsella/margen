//! Modal editor state, with text edits and platform effects returned to the caller.

use std::{borrow::Cow, collections::BTreeMap, ops::Range};

use core_config::Vim;
use core_editor::is_word_char;

use crate::{
    bindings::{self, MAX_COUNT},
    key::{VimKey, VimKeyEvent, VimMods, parse_sequence},
    motion::{
        self, Find, Kind, advance_lines, boundary, char_at, first_nonblank, inclusive_end,
        line_break, line_end, line_span, line_start, next, next_line, normal_cursor, prev,
    },
    objects::object,
};

mod change;
use change::{Frame, Op, Repeat};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
    Replace,
}

impl VimMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::VisualLine => "V-LINE",
            Self::Replace => "REPLACE",
        }
    }

    fn visual(self) -> bool {
        matches!(self, Self::Visual | Self::VisualLine)
    }

    fn inserting(self) -> bool {
        matches!(self, Self::Insert | Self::Replace)
    }
}

/// Byte offsets into the body immediately before applying this patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextPatch {
    pub range: Range<usize>,
    pub replacement: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    pub linewise: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VimEditorAction {
    Undo,
    Redo,
    YankToClipboard(String),
    RequestPasteFromClipboard {
        before: bool,
        count: usize,
    },
    OpenFind {
        backward: bool,
    },
    FindNext,
    FindPrev,
    SearchWordUnderCursor {
        word: String,
        backward: bool,
    },
    ScrollHalfPageDown,
    ScrollHalfPageUp,
    ScrollPageDown,
    ScrollPageUp,
    CenterCursorLine,
    /// `zt`: scroll so the caret's line is at the top of the viewport.
    TopCursorLine,
    /// `zb`: scroll so the caret's line is at the bottom of the viewport.
    BottomCursorLine,
    /// `gj`: one wrapped (visual) line down, which only the host's layout knows.
    MoveVisualLineDown,
    /// `gk`: one wrapped (visual) line up.
    MoveVisualLineUp,
    FoldToggle,
    FoldOpen,
    FoldClose,
    FoldAll,
    UnfoldAll,
    JumpHeadingNext,
    JumpHeadingPrev,
    SwitchToReading,
    FocusExplorer,
    FocusPaneLeft,
    FocusPaneRight,
    CyclePane,
    NextTab,
    PrevTab,
    GoBack,
    GoForward,
    FollowLink,
    Save,
}

/// Canonical action IDs and their primary default sequences. Empty means unbound.
pub const EDITOR_ACTIONS: &[(&str, &str)] = &[
    ("undo", "u"),
    ("redo", "<C-r>"),
    ("open_find", "/"),
    ("open_find_backward", "?"),
    ("find_next", "n"),
    ("find_prev", "N"),
    ("half_page_down", "<C-d>"),
    ("half_page_up", "<C-u>"),
    ("page_down", "<C-f>"),
    ("page_up", "<C-b>"),
    ("center_cursor_line", "zz"),
    ("top_cursor_line", "zt"),
    ("bottom_cursor_line", "zb"),
    ("visual_line_down", "gj"),
    ("visual_line_up", "gk"),
    ("fold_toggle", "za"),
    ("fold_open", "zo"),
    ("fold_close", "zc"),
    ("fold_all", "zM"),
    ("unfold_all", "zR"),
    ("next_heading", "]]"),
    ("prev_heading", "[["),
    ("switch_to_reading", ""),
    ("focus_explorer", ""),
    ("focus_pane_left", "<C-w>h"),
    ("focus_pane_right", "<C-w>l"),
    ("cycle_pane", "<C-w>w"),
    ("next_tab", "gt"),
    ("prev_tab", "gT"),
    ("go_back", "<C-o>"),
    ("go_forward", "<C-i>"),
    ("follow_link", "gd"),
    ("save", ""),
];

/// Whether the ID is accepted as a named editor mapping target.
pub fn is_editor_action(id: &str) -> bool {
    named_action(id).is_some()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VimEditorOutcome {
    /// Whether the caller should suppress its default handling of this key.
    pub consumed: bool,
    /// Apply in order in one undo group. Each range refers to the result of preceding edits.
    pub edits: Vec<TextPatch>,
    /// Anchor and focus in the final text. Visual boundaries cover both endpoint characters.
    pub selection: Option<(usize, usize)>,
    pub mode: VimMode,
    pub actions: Vec<VimEditorAction>,
    pub pending_display: String,
    /// Call `tick` at or after this monotonic time, in milliseconds, with the current body.
    pub sequence_deadline_ms: Option<u64>,
}

#[derive(Debug)]
struct Insertion {
    setup: Option<Repeat>,
    keys: Vec<VimKeyEvent>,
    changed: bool,
    count: usize,
    open_line: bool,
}

impl Insertion {
    /// An insertion begun without a command, which `.` repeats as `i`.
    fn fresh() -> Self {
        Self {
            setup: None,
            keys: Vec::new(),
            changed: false,
            count: 1,
            open_line: false,
        }
    }
}

/// Modal state for one editor. Activation and timer scheduling belong to the adapter.
/// Dot repeats engine-handled edits; text changes made directly by the adapter are not recorded.
#[derive(Debug, Default)]
pub struct VimEditorEngine {
    mode: VimMode,
    pending: Vec<VimKeyEvent>,
    count: usize,
    operator_count: usize,
    desired_col: Option<usize>,
    visual: Option<(usize, usize)>,
    register: Register,
    find: Option<Find>,
    remap: Vec<VimKeyEvent>,
    remap_deadline: Option<u64>,
    escape: Option<(char, u64)>,
    last_change: Option<Repeat>,
    insertion: Option<Insertion>,
    replaying: bool,
    /// The last Visual selection (mode, origin, cursor), which `gv` restores.
    last_visual: Option<(VimMode, usize, usize)>,
    /// The key being dispatched is the physical key just pressed, not one replayed from a
    /// mapping buffer: in Insert mode the host may type it natively.
    live: bool,
}

impl VimEditorEngine {
    pub fn new(start_in_insert: bool) -> Self {
        Self {
            mode: if start_in_insert {
                VimMode::Insert
            } else {
                VimMode::Normal
            },
            ..Self::default()
        }
    }

    pub fn mode(&self) -> VimMode {
        self.mode
    }

    /// Switches mode and clears unfinished input. Flush a buffered insert key with `tick` first
    /// if it belongs in the old note.
    pub fn set_mode(&mut self, mode: VimMode) {
        self.remember_visual();
        self.mode = mode;
        self.clear_command();
        self.desired_col = None;
        self.visual = None;
        self.remap.clear();
        self.remap_deadline = None;
        self.escape = None;
        self.insertion = None;
    }

    /// Enters Visual mode over a selection the host made (a mouse drag), from `anchor` to the
    /// character before `focus`, as if `v` had been pressed and the cursor moved there.
    /// Returns the inclusive selection the host should show.
    pub fn begin_visual(&mut self, text: &str, anchor: usize, focus: usize) -> (usize, usize) {
        self.set_mode(VimMode::Visual);
        let (origin, cursor) = match anchor.cmp(&focus) {
            std::cmp::Ordering::Less => (anchor, prev(text, boundary(text, focus))),
            std::cmp::Ordering::Greater => (prev(text, boundary(text, anchor)), focus),
            std::cmp::Ordering::Equal => (anchor, focus),
        };
        let origin = normal_cursor(text, origin);
        let cursor = normal_cursor(text, cursor);
        self.visual = Some((origin, cursor));
        self.visual_selection(text, origin, cursor)
    }

    fn remember_visual(&mut self) {
        if self.mode.visual()
            && let Some((origin, cursor)) = self.visual
        {
            self.last_visual = Some((self.mode, origin, cursor));
        }
    }

    /// Extends the Visual selection after a host-handled cursor move.
    /// Returns the inclusive selection as UTF-8 byte offsets for anchor and focus.
    pub fn sync_visual_cursor(&mut self, text: &str, cursor: usize) -> Option<(usize, usize)> {
        if !self.mode.visual() {
            return None;
        }
        let cursor = normal_cursor(text, cursor);
        let origin = self
            .visual
            .map_or(cursor, |(origin, _)| normal_cursor(text, origin));
        self.visual = Some((origin, cursor));
        Some(self.visual_selection(text, origin, cursor))
    }

    /// Resets note-local state, preserving the unnamed register across notes.
    pub fn reset_for_note(&mut self, start_in_insert: bool) {
        let register = std::mem::take(&mut self.register);
        *self = Self::new(start_in_insert);
        self.register = register;
    }

    pub fn register(&self) -> &Register {
        &self.register
    }

    pub fn pending_display(&self) -> String {
        let mut display = bindings::display(self.operator_count, &[]);
        if self
            .pending
            .first()
            .and_then(|key| key.plain_char())
            .and_then(Op::from_key)
            .is_some()
        {
            display.push_str(&self.pending[0].to_string());
            display.push_str(&bindings::display(self.count, &self.pending[1..]));
        } else {
            display.push_str(&bindings::display(self.count, &self.pending));
        }
        if let Some((first, _)) = self.escape {
            display.push(first);
        }
        display.push_str(&bindings::display(0, &self.remap));
        display
    }

    /// Processes one physical key. In Insert mode a typing key the engine does not need (no
    /// buffered escape sequence or mapping) comes back unconsumed with no patches, so the host
    /// field types it natively; the engine still records it for `.`. Replace mode and keys
    /// replayed from a buffer produce patches. Unhandled keys (including platform shortcuts)
    /// may be processed by the host editor.
    pub fn handle_key(
        &mut self,
        text: &str,
        anchor: usize,
        focus: usize,
        event: VimKeyEvent,
        config: &Vim,
        now_ms: u64,
    ) -> VimEditorOutcome {
        let mut frame = Frame::new(text, anchor, focus);
        let mut input = Input {
            config,
            now_ms,
            remap_budget: MAX_REMAP_KEYS,
        };
        self.flush_expired(&mut frame, &mut input);
        self.live = true;
        let consumed = self.dispatch(&mut frame, event.normalized(), &mut input, 0);
        self.live = false;
        self.finish(frame, consumed)
    }

    /// Resolves timed-out mappings and inserts a buffered escape prefix if it expired.
    pub fn tick(
        &mut self,
        text: &str,
        anchor: usize,
        focus: usize,
        config: &Vim,
        now_ms: u64,
    ) -> Option<VimEditorOutcome> {
        if !self.deadline().is_some_and(|deadline| now_ms >= deadline) {
            return None;
        }
        let mut frame = Frame::new(text, anchor, focus);
        let mut input = Input {
            config,
            now_ms,
            remap_budget: MAX_REMAP_KEYS,
        };
        self.flush_expired(&mut frame, &mut input);
        Some(self.finish(frame, true))
    }

    /// Applies a clipboard put. A final newline signals linewise data, except when the text
    /// matches the unnamed register, whose precise metadata takes precedence.
    pub fn apply_pasted_text(
        &mut self,
        text: &str,
        anchor: usize,
        focus: usize,
        pasted: &str,
        before: bool,
        count: usize,
    ) -> VimEditorOutcome {
        let mut frame = Frame::new(text, anchor, focus);
        let linewise = if pasted == self.register.text {
            self.register.linewise
        } else {
            pasted.ends_with('\n')
        };
        self.put(
            &mut frame,
            &Register {
                text: pasted.to_owned(),
                linewise,
            },
            before,
            count,
        );
        self.finish(frame, true)
    }

    /// Falls back to the unnamed register after the clipboard is unavailable.
    pub fn paste_register(
        &mut self,
        text: &str,
        anchor: usize,
        focus: usize,
        before: bool,
        count: usize,
    ) -> VimEditorOutcome {
        let mut frame = Frame::new(text, anchor, focus);
        self.put(&mut frame, &self.register.clone(), before, count);
        self.finish(frame, true)
    }

    fn deadline(&self) -> Option<u64> {
        self.remap_deadline
            .into_iter()
            .chain(self.escape.map(|(_, time)| time))
            .min()
    }

    fn visual_selection(&self, text: &str, origin: usize, cursor: usize) -> (usize, usize) {
        if self.mode == VimMode::VisualLine {
            let range = line_span(text, origin, cursor);
            if cursor < origin {
                (range.end, range.start)
            } else {
                (range.start, range.end)
            }
        } else if cursor < origin {
            (inclusive_end(text, origin), cursor)
        } else {
            (origin, inclusive_end(text, cursor))
        }
    }

    fn finish(&self, frame: Frame<'_>, consumed: bool) -> VimEditorOutcome {
        let selection = if let Some((origin, cursor)) = self.visual.filter(|_| self.mode.visual()) {
            let origin = normal_cursor(&frame.text, origin);
            let cursor = normal_cursor(&frame.text, cursor);
            Some(self.visual_selection(&frame.text, origin, cursor))
        } else if self.mode == VimMode::Normal && (consumed || frame.selection_changed) {
            let at = normal_cursor(&frame.text, frame.focus);
            Some((at, at))
        } else {
            frame
                .selection_changed
                .then_some((frame.anchor, frame.focus))
        };
        VimEditorOutcome {
            consumed,
            edits: frame.edits,
            selection,
            mode: self.mode,
            actions: frame.actions,
            pending_display: self.pending_display(),
            sequence_deadline_ms: self.deadline(),
        }
    }

    fn flush_expired(&mut self, frame: &mut Frame<'_>, input: &mut Input<'_>) {
        if let Some((first, deadline)) = self.escape
            && input.now_ms >= deadline
        {
            self.escape = None;
            self.apply_insert(frame, VimKeyEvent::character(first), true);
        }
        if self
            .remap_deadline
            .is_some_and(|deadline| input.now_ms >= deadline)
        {
            self.resolve_remap(frame, input, 0, true);
        }
    }

    fn mappings<'a>(&self, config: &'a Vim) -> &'a BTreeMap<String, String> {
        match self.mode {
            VimMode::Normal => &config.normal,
            VimMode::Visual | VimMode::VisualLine => &config.visual,
            VimMode::Insert | VimMode::Replace => &config.insert,
        }
    }

    fn dispatch(
        &mut self,
        frame: &mut Frame<'_>,
        key: VimKeyEvent,
        input: &mut Input<'_>,
        depth: usize,
    ) -> bool {
        if depth >= MAX_REMAP_DEPTH || input.remap_budget == 0 {
            return true;
        }
        if key.escape() {
            if self.mode.inserting() && !self.remap.is_empty() {
                self.resolve_remap(frame, input, depth, true);
            } else {
                self.remap.clear();
                self.remap_deadline = None;
            }
            return self.builtin(frame, key, input);
        }
        if self.remap.is_empty()
            && (self.mappings(input.config).is_empty()
                || self
                    .pending
                    .last()
                    .and_then(|key| key.plain_char())
                    .is_some_and(|c| matches!(c, 'f' | 'F' | 't' | 'T' | 'r')))
        {
            return self.builtin(frame, key, input);
        }
        self.remap.push(key);
        self.resolve_remap(frame, input, depth, false)
    }

    fn resolve_remap(
        &mut self,
        frame: &mut Frame<'_>,
        input: &mut Input<'_>,
        depth: usize,
        expired: bool,
    ) -> bool {
        let bindings = self.mappings(input.config);
        let found = bindings::custom(bindings, &self.remap);
        if found.longer && !expired {
            self.remap_deadline = Some(input.now_ms.saturating_add(input.config.escape_timeout_ms));
            return true;
        }
        let keys = std::mem::take(&mut self.remap);
        self.remap_deadline = None;
        let Some(&first) = keys.first() else {
            return false;
        };
        // Only the key that just arrived may be typed by the host; buffered keys and mapping
        // expansions are the engine's to insert.
        let live = self.live && !expired;
        self.live = false;
        let matched = found.exact.map(|target| (keys.len(), target)).or_else(|| {
            (1..keys.len()).rev().find_map(|len| {
                bindings::custom(bindings, &keys[..len])
                    .exact
                    .map(|target| (len, target))
            })
        });
        let (used, mut consumed) = if let Some((len, target)) = matched {
            if let Some(action) = named_action(target) {
                self.clear_command();
                frame.actions.push(action);
            } else if let Ok(sequence) = parse_sequence(target) {
                let identity = sequence == keys[..len];
                for key in sequence {
                    if input.remap_budget == 0 {
                        break;
                    }
                    input.remap_budget -= 1;
                    if identity {
                        self.builtin(frame, key, input);
                    } else {
                        self.dispatch(frame, key, input, depth + 1);
                    }
                }
            }
            (len, true)
        } else {
            self.live = live && keys.len() == 1;
            let consumed = self.builtin(frame, first, input);
            self.live = false;
            if expired && let Some((literal, _)) = self.escape.take() {
                self.apply_insert(frame, VimKeyEvent::character(literal), true);
            }
            (1, consumed)
        };
        for (index, &key) in keys.iter().enumerate().skip(used) {
            self.live = live && index + 1 == keys.len();
            consumed = if expired {
                self.builtin(frame, key, input)
            } else {
                self.dispatch(frame, key, input, depth)
            };
            self.live = false;
        }
        self.live = live;
        consumed
    }

    fn builtin(&mut self, frame: &mut Frame<'_>, event: VimKeyEvent, input: &Input<'_>) -> bool {
        if self.mode.inserting() {
            return self.insert_key(frame, event, input);
        }
        if event.escape() {
            self.remember_visual();
            let cursor = self.visual.take().map_or(frame.focus, |(_, cursor)| cursor);
            self.mode = VimMode::Normal;
            self.clear_command();
            self.desired_col = None;
            frame.caret(cursor);
            return true;
        }
        if self.mode.visual() && self.visual.is_none() {
            let (anchor, focus) = (frame.anchor, frame.focus);
            let (origin, cursor) = match anchor.cmp(&focus) {
                std::cmp::Ordering::Less => (anchor, prev(&frame.text, focus)),
                std::cmp::Ordering::Greater => (prev(&frame.text, anchor), focus),
                std::cmp::Ordering::Equal => (anchor, focus),
            };
            self.visual = Some((
                normal_cursor(&frame.text, origin),
                normal_cursor(&frame.text, cursor),
            ));
        }
        let at = self.visual.map_or(frame.focus, |(_, focus)| focus);
        let at = normal_cursor(&frame.text, at);
        if !self.mode.visual() {
            frame.normal_position(at);
        }
        let operator = self
            .pending
            .first()
            .and_then(|key| key.plain_char())
            .and_then(Op::from_key);
        let motion_keys = &self.pending[usize::from(operator.is_some())..];
        if motion_keys.is_empty() && bindings::push_digit(&mut self.count, event) {
            return true;
        }
        let c = event.plain_char();
        if self.pending.is_empty() {
            if !self.mode.visual() && c.and_then(Op::from_key).is_some() {
                self.operator_count = std::mem::take(&mut self.count);
                self.pending.push(event);
                return true;
            }
            if matches!(c, Some('g' | 'z' | '[' | ']' | 'f' | 'F' | 't' | 'T' | 'r'))
                || (self.mode.visual() && matches!(c, Some('i' | 'a')))
                || event.ctrl('w')
            {
                self.pending.push(event);
                return true;
            }
        } else if operator.is_some()
            && motion_keys.is_empty()
            && matches!(c, Some('g' | 'i' | 'a' | 'f' | 'F' | 't' | 'T'))
        {
            self.pending.push(event);
            return true;
        }

        let waiting = !self.pending.is_empty() || self.count > 0;
        let explicit_count = self.count > 0 || self.operator_count > 0;
        let count = self
            .count
            .max(1)
            .saturating_mul(self.operator_count.max(1))
            .min(MAX_COUNT);
        let mut keys = std::mem::take(&mut self.pending);
        let mut replay = command_keys(
            operator.is_some(),
            self.operator_count,
            self.count,
            &keys,
            event,
        );
        keys.push(event);
        self.clear_command();
        let motion_keys = &keys[usize::from(operator.is_some())..];
        let origin = self
            .visual
            .map_or(at, |(origin, _)| normal_cursor(&frame.text, origin));
        let mut motion = None;
        if let [prefix, argument] = motion_keys
            && let (Some(prefix), Some(arg)) = (prefix.plain_char(), argument.plain_char())
        {
            if matches!(prefix, 'f' | 'F' | 't' | 'T') {
                let find = Find {
                    key: prefix,
                    target: arg,
                };
                self.find = Some(find);
                motion = find.run(&frame.text, at, count, false, false);
            } else if matches!(prefix, 'i' | 'a') && (operator.is_some() || self.mode.visual()) {
                if let Some((range, linewise)) = object(&frame.text, at, arg, prefix == 'a', count)
                {
                    if let Some(op) = operator {
                        self.operate(
                            frame,
                            op,
                            range,
                            linewise,
                            Repeat::keys(replay),
                            input.config,
                        );
                    } else {
                        self.mode = if linewise {
                            VimMode::VisualLine
                        } else {
                            VimMode::Visual
                        };
                        let end = if range.is_empty() {
                            range.start
                        } else {
                            prev(&frame.text, range.end)
                        };
                        self.visual = Some((range.start, end));
                    }
                }
                self.desired_col = None;
                return true;
            }
        }
        if let Some(op) = operator {
            self.desired_col = None;
            if motion_keys.len() == 1 && c.and_then(Op::from_key) == Some(op) {
                let range = line_span(
                    &frame.text,
                    at,
                    advance_lines(&frame.text, at, count - 1, true),
                );
                self.operate(frame, op, range, true, Repeat::keys(replay), input.config);
                return true;
            }
            let mut found = motion.or_else(|| {
                motion::motion(
                    &frame.text,
                    at,
                    motion_keys,
                    count,
                    explicit_count,
                    &mut self.desired_col,
                    self.find,
                )
            });
            if motion_keys.len() == 1 && matches!(c, Some('w' | 'W')) {
                if op == Op::Change
                    && char_at(&frame.text, at).is_some_and(|chr| !chr.is_whitespace())
                {
                    let mut end = motion::word_end(&frame.text, at, c == Some('W'), false);
                    for _ in 1..count {
                        end = motion::word_end(&frame.text, end, c == Some('W'), true);
                    }
                    found = Some(motion::Motion {
                        to: end,
                        kind: Kind::Inclusive,
                    });
                } else if count == 1
                    && let Some(m) = &mut found
                {
                    m.to = m.to.min(line_end(&frame.text, line_start(&frame.text, at)));
                }
            }
            if let Some(found) = found {
                let linewise = found.kind == Kind::Linewise;
                let range = found.range(&frame.text, at);
                self.operate(
                    frame,
                    op,
                    range,
                    linewise,
                    Repeat::keys(replay),
                    input.config,
                );
            }
            self.desired_col = None;
            return true;
        }
        if let [prefix, key] = motion_keys
            && prefix.plain_char() == Some('g')
            && key.plain_char() == Some('v')
        {
            if let Some((mode, origin, cursor)) = self.last_visual {
                self.remember_visual();
                self.mode = mode;
                self.visual = Some((
                    normal_cursor(&frame.text, origin),
                    normal_cursor(&frame.text, cursor),
                ));
            }
            self.desired_col = None;
            return true;
        }
        if !motion_keys
            .first()
            .is_some_and(|key| motion::vertical(*key))
        {
            self.desired_col = None;
        }
        if let Some(found) = motion.or_else(|| {
            motion::motion(
                &frame.text,
                at,
                motion_keys,
                count,
                explicit_count,
                &mut self.desired_col,
                self.find,
            )
        }) {
            let target = normal_cursor(&frame.text, found.to);
            if self.mode.visual() {
                self.visual = Some((origin, target));
            } else {
                frame.caret(target);
            }
            return true;
        }
        if !self.mode.visual()
            && let [first, arg] = &keys[..]
            && first.plain_char() == Some('r')
            && let Some(replacement) = arg.plain_char()
        {
            let end = line_end(&frame.text, line_start(&frame.text, at));
            let len = frame.text[at..end].chars().take(count).count();
            if len == count {
                let stop = byte_after(&frame.text, at, end, count);
                frame.patch(at..stop, replacement.to_string().repeat(count));
                frame.caret(at + replacement.len_utf8() * (count - 1));
                self.remember(Repeat::keys(replay));
            }
            return true;
        }
        if let Some(action) = editor_action(&keys) {
            let repetitions = match action {
                VimEditorAction::Undo
                | VimEditorAction::Redo
                | VimEditorAction::FindNext
                | VimEditorAction::FindPrev
                | VimEditorAction::JumpHeadingNext
                | VimEditorAction::JumpHeadingPrev
                | VimEditorAction::MoveVisualLineDown
                | VimEditorAction::MoveVisualLineUp => count,
                _ => 1,
            };
            frame
                .actions
                .extend(std::iter::repeat_n(action, repetitions));
            return true;
        }
        if keys.len() != 1 {
            return true;
        }
        if self.mode.visual() {
            if self.visual_key(frame, at, origin, event, input.config) {
                return true;
            }
            return waiting || c.is_some();
        }
        let Some(c) = c.or_else(|| {
            (event.key == VimKey::Delete && event.mods == VimMods::default()).then_some('x')
        }) else {
            return waiting;
        };
        match c {
            'v' | 'V' => {
                self.mode = if c == 'v' {
                    VimMode::Visual
                } else {
                    VimMode::VisualLine
                };
                self.visual = Some((at, at));
            }
            'i' | 'I' | 'a' | 'A' | 'o' | 'O' | 'R' => {
                let end = line_end(&frame.text, line_start(&frame.text, at));
                let insert_at = match c {
                    'I' => first_nonblank(&frame.text, at),
                    'a' => next(&frame.text, at).min(end),
                    'A' => end,
                    'o' | 'O' => open_line(frame, at, c == 'O'),
                    _ => at,
                };
                self.mode = if c == 'R' {
                    VimMode::Replace
                } else {
                    VimMode::Insert
                };
                frame.caret(insert_at);
                self.insertion = Some(Insertion {
                    setup: Some(Repeat::keys(std::mem::take(&mut replay))),
                    keys: Vec::new(),
                    changed: matches!(c, 'o' | 'O'),
                    count,
                    open_line: matches!(c, 'o' | 'O'),
                });
            }
            'x' | 'X' | 's' | 'S' | 'D' | 'C' | 'Y' => {
                let op = match c {
                    's' | 'S' | 'C' => Op::Change,
                    'Y' => Op::Yank,
                    _ => Op::Delete,
                };
                let linewise = matches!(c, 'S' | 'Y');
                let end = line_end(&frame.text, advance_lines(&frame.text, at, count - 1, true));
                let range = match c {
                    'S' | 'Y' => line_span(
                        &frame.text,
                        at,
                        advance_lines(&frame.text, at, count - 1, true),
                    ),
                    'C' | 'D' => at..end,
                    'X' => {
                        let start = line_start(&frame.text, at);
                        let left = frame.text[start..at]
                            .char_indices()
                            .rev()
                            .nth(count - 1)
                            .map_or(start, |(i, _)| start + i);
                        left..at
                    }
                    _ => {
                        at..byte_after(
                            &frame.text,
                            at,
                            line_end(&frame.text, line_start(&frame.text, at)),
                            count,
                        )
                    }
                };
                self.operate(
                    frame,
                    op,
                    range,
                    linewise,
                    Repeat::keys(replay),
                    input.config,
                );
            }
            'J' => {
                if let Some(at) = change::join_lines(frame, at, count.max(2) - 1) {
                    frame.caret(at);
                    self.remember(Repeat::keys(replay));
                }
            }
            '~' => {
                let end = byte_after(
                    &frame.text,
                    at,
                    line_end(&frame.text, line_start(&frame.text, at)),
                    count,
                );
                if let Some(after) = change::toggle_case(frame, at..end) {
                    frame.caret(after);
                    self.remember(Repeat::keys(replay));
                }
            }
            'p' | 'P' => {
                let before = c == 'P';
                if input.config.use_system_clipboard && !self.replaying {
                    frame
                        .actions
                        .push(VimEditorAction::RequestPasteFromClipboard { before, count });
                } else {
                    self.put(frame, &self.register.clone(), before, count);
                }
            }
            '*' | '#' => {
                if let Some(word) = word_under_cursor(&frame.text, at) {
                    frame.actions.push(VimEditorAction::SearchWordUnderCursor {
                        word: word.to_owned(),
                        backward: c == '#',
                    });
                }
            }
            '.' => self.repeat(frame, input, explicit_count.then_some(count)),
            _ => return waiting || !c.is_control(),
        }
        true
    }

    fn clear_command(&mut self) {
        self.pending.clear();
        self.count = 0;
        self.operator_count = 0;
    }
}

const MAX_REMAP_DEPTH: usize = 16;
const MAX_REMAP_KEYS: usize = 256;

struct Input<'a> {
    config: &'a Vim,
    now_ms: u64,
    remap_budget: usize,
}

fn command_keys(
    operator: bool,
    op_count: usize,
    count: usize,
    pending: &[VimKeyEvent],
    key: VimKeyEvent,
) -> Vec<VimKeyEvent> {
    let mut result = Vec::new();
    let digits = |count: usize| {
        if count > 0 {
            count
                .to_string()
                .chars()
                .map(VimKeyEvent::character)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    };
    if operator {
        result.extend(digits(op_count));
        result.push(pending[0]);
        result.extend(digits(count));
        result.extend_from_slice(&pending[1..]);
    } else {
        result.extend(digits(count));
        result.extend_from_slice(pending);
    }
    result.push(key);
    result
}

fn byte_after(text: &str, start: usize, end: usize, count: usize) -> usize {
    text[start..end]
        .char_indices()
        .nth(count)
        .map_or(end, |(i, _)| start + i)
}

fn word_under_cursor(text: &str, at: usize) -> Option<&str> {
    if !char_at(text, at).is_some_and(is_word_char) {
        return None;
    }
    let mut start = at;
    while start > 0 && char_at(text, prev(text, start)).is_some_and(is_word_char) {
        start = prev(text, start);
    }
    let mut end = at;
    while char_at(text, end).is_some_and(is_word_char) {
        end = next(text, end);
    }
    Some(&text[start..end])
}

fn open_line(frame: &mut Frame<'_>, at: usize, above: bool) -> usize {
    let start = line_start(&frame.text, at);
    let end = line_end(&frame.text, start);
    let newline = line_break(&frame.text);
    let indent = &frame.text[start..first_nonblank(&frame.text, at)];
    let indent_len = indent.len();
    if above {
        frame.patch(start..start, format!("{indent}{newline}"));
        start + indent_len
    } else {
        let newline_len = newline.len();
        frame.patch(end..end, format!("{newline}{indent}"));
        end + newline_len + indent_len
    }
}

fn editor_action(keys: &[VimKeyEvent]) -> Option<VimEditorAction> {
    use VimEditorAction::*;
    match keys {
        [key] => Some(match key.plain_char() {
            Some('u') => Undo,
            Some('/') => OpenFind { backward: false },
            Some('?') => OpenFind { backward: true },
            Some('n') => FindNext,
            Some('N') => FindPrev,
            _ if key.ctrl('r') => Redo,
            _ if key.ctrl('d') => ScrollHalfPageDown,
            _ if key.ctrl('u') => ScrollHalfPageUp,
            _ if key.ctrl('f')
                || (key.key == VimKey::PageDown && key.mods == VimMods::default()) =>
            {
                ScrollPageDown
            }
            _ if key.ctrl('b') || (key.key == VimKey::PageUp && key.mods == VimMods::default()) => {
                ScrollPageUp
            }
            _ if key.ctrl('o') => GoBack,
            _ if key.ctrl('i') => GoForward,
            _ if key.ctrl('h') => FocusPaneLeft,
            _ if key.ctrl('l') => FocusPaneRight,
            _ => return None,
        }),
        [first, next] => Some(match (first.plain_char(), next.plain_char()) {
            (Some('z'), Some('z')) => CenterCursorLine,
            (Some('z'), Some('t')) => TopCursorLine,
            (Some('z'), Some('b')) => BottomCursorLine,
            (Some('g'), Some('j')) => MoveVisualLineDown,
            (Some('g'), Some('k')) => MoveVisualLineUp,
            (Some('z'), Some('a')) => FoldToggle,
            (Some('z'), Some('o')) => FoldOpen,
            (Some('z'), Some('c')) => FoldClose,
            (Some('z'), Some('M')) => FoldAll,
            (Some('z'), Some('R')) => UnfoldAll,
            (Some(']'), Some(']')) => JumpHeadingNext,
            (Some('['), Some('[')) => JumpHeadingPrev,
            (Some('g'), Some('t')) => NextTab,
            (Some('g'), Some('T')) => PrevTab,
            (Some('g'), Some('d' | 'f')) => FollowLink,
            (_, Some('h')) if first.ctrl('w') => FocusPaneLeft,
            (_, Some('l')) if first.ctrl('w') => FocusPaneRight,
            (_, Some('w')) if first.ctrl('w') => CyclePane,
            _ => return None,
        }),
        _ => None,
    }
}

fn named_action(id: &str) -> Option<VimEditorAction> {
    use VimEditorAction::*;
    Some(match id {
        "undo" | "editor:undo" => Undo,
        "redo" | "editor:redo" => Redo,
        "open_find" => OpenFind { backward: false },
        "open_find_backward" => OpenFind { backward: true },
        "find_next" => FindNext,
        "find_prev" => FindPrev,
        "half_page_down" | "scroll_half_page_down" => ScrollHalfPageDown,
        "half_page_up" | "scroll_half_page_up" => ScrollHalfPageUp,
        "page_down" | "scroll_page_down" => ScrollPageDown,
        "page_up" | "scroll_page_up" => ScrollPageUp,
        "center_cursor_line" => CenterCursorLine,
        "top_cursor_line" => TopCursorLine,
        "bottom_cursor_line" => BottomCursorLine,
        "visual_line_down" => MoveVisualLineDown,
        "visual_line_up" => MoveVisualLineUp,
        "fold_toggle" => FoldToggle,
        "fold_open" => FoldOpen,
        "fold_close" => FoldClose,
        "fold_all" => FoldAll,
        "unfold_all" => UnfoldAll,
        "next_heading" | "jump_heading_next" => JumpHeadingNext,
        "prev_heading" | "jump_heading_prev" => JumpHeadingPrev,
        "switch_to_reading" => SwitchToReading,
        "focus_explorer" => FocusExplorer,
        "focus_pane_left" => FocusPaneLeft,
        "focus_pane_right" => FocusPaneRight,
        "cycle_pane" => CyclePane,
        "next_tab" | "workspace:next-tab" => NextTab,
        "prev_tab" | "workspace:prev-tab" => PrevTab,
        "go_back" => GoBack,
        "go_forward" => GoForward,
        "follow_link" => FollowLink,
        "save" | "editor:save" => Save,
        _ => return None,
    })
}
