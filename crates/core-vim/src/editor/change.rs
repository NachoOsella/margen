use super::*;

pub(super) struct Frame<'a> {
    pub text: Cow<'a, str>,
    pub anchor: usize,
    pub focus: usize,
    pub edits: Vec<TextPatch>,
    pub actions: Vec<VimEditorAction>,
    pub selection_changed: bool,
}

impl<'a> Frame<'a> {
    pub fn new(text: &'a str, anchor: usize, focus: usize) -> Self {
        Self {
            text: Cow::Borrowed(text),
            anchor: insertion_boundary(text, anchor),
            focus: insertion_boundary(text, focus),
            edits: Vec::new(),
            actions: Vec::new(),
            selection_changed: false,
        }
    }

    pub fn patch(&mut self, range: Range<usize>, replacement: String) -> bool {
        if self.text[range.clone()] == replacement {
            return false;
        }
        self.text
            .to_mut()
            .replace_range(range.clone(), &replacement);
        self.edits.push(TextPatch { range, replacement });
        true
    }

    pub fn caret(&mut self, pos: usize) {
        self.anchor = pos;
        self.focus = pos;
        self.selection_changed = true;
    }

    pub fn normal_position(&mut self, pos: usize) {
        self.anchor = pos;
        self.focus = pos;
    }
}

fn insertion_boundary(text: &str, at: usize) -> usize {
    let at = boundary(text, at);
    if at > 0 && text.as_bytes().get(at - 1..at + 1) == Some(b"\r\n") {
        at - 1
    } else {
        at
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
}

impl Op {
    pub fn from_key(c: char) -> Option<Self> {
        Some(match c {
            'd' => Self::Delete,
            'c' => Self::Change,
            'y' => Self::Yank,
            '>' => Self::Indent,
            '<' => Self::Outdent,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
enum ChangeKind {
    Keys(Vec<VimKeyEvent>),
    Visual {
        length: usize,
        linewise: bool,
        command: char,
    },
    Put {
        register: Register,
        before: bool,
        count: usize,
    },
}

#[derive(Clone, Debug)]
pub(super) struct Repeat {
    kind: ChangeKind,
    insert: Vec<VimKeyEvent>,
}

impl Repeat {
    pub fn keys(keys: Vec<VimKeyEvent>) -> Self {
        Self {
            kind: ChangeKind::Keys(keys),
            insert: Vec::new(),
        }
    }

    fn visual(length: usize, linewise: bool, command: char) -> Self {
        Self {
            kind: ChangeKind::Visual {
                length,
                linewise,
                command,
            },
            insert: Vec::new(),
        }
    }
}

impl VimEditorEngine {
    pub(super) fn remember(&mut self, change: Repeat) {
        if !self.replaying {
            self.last_change = Some(change);
        }
    }

    pub(super) fn repeat(
        &mut self,
        frame: &mut Frame<'_>,
        input: &Input<'_>,
        override_count: Option<usize>,
    ) {
        if self.replaying {
            return;
        }
        let Some(last) = self.last_change.clone() else {
            return;
        };
        self.replaying = true;
        match last.kind {
            ChangeKind::Keys(keys) => {
                let keys = if let Some(count) = override_count {
                    replace_count(keys, count)
                } else {
                    keys
                };
                for key in keys {
                    self.builtin(frame, key, input);
                }
            }
            ChangeKind::Visual {
                length,
                linewise,
                command,
            } => {
                let at = normal_cursor(&frame.text, frame.focus);
                let length = override_count.unwrap_or(length);
                let end = if linewise {
                    advance_lines(&frame.text, at, length.saturating_sub(1), true)
                } else {
                    byte_after(&frame.text, at, frame.text.len(), length.saturating_sub(1))
                };
                self.mode = if linewise {
                    VimMode::VisualLine
                } else {
                    VimMode::Visual
                };
                self.visual_key(
                    frame,
                    end,
                    at,
                    VimKeyEvent::character(command),
                    input.config,
                );
            }
            ChangeKind::Put {
                register,
                before,
                count,
            } => self.put(frame, &register, before, override_count.unwrap_or(count)),
        }
        if self.mode.inserting() {
            for key in last.insert {
                self.apply_insert(frame, key, true);
            }
            self.leave_insert(frame);
        }
        self.replaying = false;
    }

    pub(super) fn insert_key(
        &mut self,
        frame: &mut Frame<'_>,
        key: VimKeyEvent,
        input: &Input<'_>,
    ) -> bool {
        let mut sequence = input.config.escape_sequence.chars();
        let chord = match (sequence.next(), sequence.next(), sequence.next()) {
            (Some(a), Some(b), None) => Some((a, b)),
            _ => None,
        };
        if let Some((first, _)) = self.escape.take() {
            if chord == key.plain_char().map(|second| (first, second)) && chord.is_some() {
                self.leave_insert(frame);
                return true;
            }
            self.apply_insert(frame, VimKeyEvent::character(first), true);
        }
        if key.escape() {
            self.leave_insert(frame);
            return true;
        }
        if let Some((first, _)) = chord
            && Some(first) == key.plain_char()
        {
            self.escape = Some((
                first,
                input.now_ms.saturating_add(input.config.escape_timeout_ms),
            ));
            return true;
        }
        // Replace mode overwrites in place, which no host field does; a key replayed from a
        // mapping buffer was never seen by the host.
        if self.mode == VimMode::Replace || !self.live {
            return self.apply_insert(frame, key, true);
        }
        // Insert mode lets the host type the key itself, so its completion popups, list
        // continuation, IME, dead keys, AltGr and undo coalescing behave as without Vim. The
        // engine only records what was typed, so `.` and a count can repeat the insertion.
        self.record_typed(key);
        false
    }

    /// Notes a key the host typed in Insert mode for dot-repeat. A cursor move starts a fresh
    /// insertion, as it does in Vim.
    fn record_typed(&mut self, key: VimKeyEvent) {
        let mods = key.mods;
        let plain = mods == VimMods::default();
        // AltGr arrives as Ctrl+Alt on some platforms and types a character.
        let text_mods = !mods.meta && (mods.ctrl == mods.alt);
        let typed = match key.key {
            VimKey::Char(c) if !c.is_control() && text_mods => Some(VimKeyEvent::character(c)),
            VimKey::Enter | VimKey::Tab | VimKey::Backspace | VimKey::Delete if plain => Some(key),
            _ => None,
        };
        match typed {
            Some(typed) => {
                let insertion = self.insertion.get_or_insert_with(Insertion::fresh);
                insertion.keys.push(typed);
                insertion.changed = true;
            }
            None if plain
                && matches!(
                    key.key,
                    VimKey::Up
                        | VimKey::Down
                        | VimKey::Left
                        | VimKey::Right
                        | VimKey::Home
                        | VimKey::End
                        | VimKey::PageUp
                        | VimKey::PageDown
                ) =>
            {
                self.insertion = Some(Insertion::fresh());
            }
            None => {}
        }
    }

    pub(super) fn apply_insert(
        &mut self,
        frame: &mut Frame<'_>,
        key: VimKeyEvent,
        record: bool,
    ) -> bool {
        if !self.mode.inserting() || key.mods != VimMods::default() {
            return false;
        }
        let mut range = frame.anchor.min(frame.focus)..frame.anchor.max(frame.focus);
        let at = range.start;
        let newline = line_break(&frame.text);
        let chars = match key.key {
            VimKey::Char(c) if !c.is_control() => {
                if range.is_empty()
                    && self.mode == VimMode::Replace
                    && at < line_end(&frame.text, line_start(&frame.text, at))
                {
                    range.end = next(&frame.text, at);
                }
                c.to_string()
            }
            VimKey::Tab => "\t".to_owned(),
            VimKey::Enter => newline.to_owned(),
            VimKey::Backspace => {
                if range.is_empty() {
                    range.start = prev(&frame.text, at);
                    if at > 1 && frame.text.as_bytes()[at - 2..at] == *b"\r\n" {
                        range.start = at - 2;
                    }
                }
                String::new()
            }
            VimKey::Delete => {
                if range.is_empty() {
                    range.end = if frame.text[at..].starts_with("\r\n") {
                        at + 2
                    } else {
                        next(&frame.text, at)
                    };
                }
                String::new()
            }
            _ => return false,
        };
        let cursor = range.start + chars.len();
        if frame.patch(range, chars) && record {
            let insertion = self.insertion.get_or_insert_with(Insertion::fresh);
            insertion.keys.push(key);
            insertion.changed = true;
        }
        frame.caret(cursor);
        true
    }

    fn leave_insert(&mut self, frame: &mut Frame<'_>) {
        if let Some(insertion) = self.insertion.take() {
            for _ in 1..insertion.count {
                if insertion.open_line {
                    let at = open_line(frame, frame.focus, false);
                    frame.caret(at);
                }
                for &key in &insertion.keys {
                    self.apply_insert(frame, key, false);
                }
                if insertion.keys.is_empty() && !insertion.open_line {
                    break;
                }
            }
            if insertion.changed {
                let mut last = insertion
                    .setup
                    .unwrap_or_else(|| Repeat::keys(vec![VimKeyEvent::character('i')]));
                last.insert = insertion.keys;
                self.remember(last);
            }
        }
        let at = if frame.focus > line_start(&frame.text, frame.focus) {
            prev(&frame.text, frame.focus)
        } else {
            frame.focus
        };
        self.mode = VimMode::Normal;
        frame.caret(at);
        self.clear_command();
        self.desired_col = None;
    }

    pub(super) fn operate(
        &mut self,
        frame: &mut Frame<'_>,
        op: Op,
        mut range: Range<usize>,
        linewise: bool,
        replay: Repeat,
        config: &Vim,
    ) {
        if range.is_empty() && !linewise && op != Op::Change {
            return;
        }
        if matches!(op, Op::Indent | Op::Outdent) {
            if indent(frame, range, linewise, op == Op::Outdent) {
                self.remember(replay);
            }
            return;
        }
        let mut contents = frame.text[range.clone()].to_owned();
        if linewise && !contents.ends_with('\n') {
            contents.push_str(line_break(&frame.text));
        }
        if !contents.is_empty() {
            if config.use_system_clipboard {
                frame
                    .actions
                    .push(VimEditorAction::YankToClipboard(contents.clone()));
            }
            self.register = Register {
                text: contents,
                linewise,
            };
        }
        if op == Op::Yank {
            frame.caret(range.start);
            return;
        }
        if linewise && op == Op::Change {
            let first = first_nonblank(&frame.text, range.start).min(range.end);
            let separator = if frame.text[range.clone()].ends_with('\n') {
                line_break(&frame.text)
            } else {
                ""
            };
            let replacement = format!("{}{separator}", &frame.text[range.start..first]);
            let changed = frame.patch(range, replacement);
            frame.caret(first);
            self.insertion = Some(Insertion {
                setup: Some(replay),
                keys: Vec::new(),
                changed,
                count: 1,
                open_line: false,
            });
            self.mode = VimMode::Insert;
        } else {
            // An unterminated final line has no separator of its own to remove.
            if linewise
                && range.end == frame.text.len()
                && range.start > 0
                && (range.is_empty() || !frame.text.ends_with('\n'))
            {
                range.start = line_end(&frame.text, line_start(&frame.text, range.start - 1));
            }
            let start = range.start;
            let changed = frame.patch(range, String::new());
            if linewise {
                frame.caret(first_nonblank(&frame.text, start.min(frame.text.len())));
            } else {
                frame.caret(start);
            }
            if op == Op::Change {
                self.insertion = Some(Insertion {
                    setup: Some(replay),
                    keys: Vec::new(),
                    changed,
                    count: 1,
                    open_line: false,
                });
                self.mode = VimMode::Insert;
            } else if changed {
                self.remember(replay);
            }
        }
    }

    pub(super) fn visual_key(
        &mut self,
        frame: &mut Frame<'_>,
        at: usize,
        origin: usize,
        event: VimKeyEvent,
        config: &Vim,
    ) -> bool {
        let Some(c) = event.plain_char() else {
            return false;
        };
        match c {
            'v' | 'V' => {
                self.remember_visual();
                self.visual = None;
                self.mode = VimMode::Normal;
                frame.caret(at);
                return true;
            }
            'o' => {
                self.visual = Some((at, origin));
                return true;
            }
            'd' | 'x' | 'c' | 'y' | '>' | '<' | '~' => {}
            _ => return false,
        }
        let linewise = self.mode == VimMode::VisualLine;
        let range = if linewise {
            line_span(&frame.text, origin, at)
        } else {
            at.min(origin)..inclusive_end(&frame.text, at.max(origin))
        };
        let length = if linewise {
            frame.text
                [line_start(&frame.text, at.min(origin))..line_start(&frame.text, at.max(origin))]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                + 1
        } else {
            frame.text[range.clone()].chars().count()
        };
        let repeat = Repeat::visual(length, linewise, c);
        self.remember_visual();
        self.mode = VimMode::Normal;
        self.visual = None;
        frame.caret(range.start);
        if c == '~' {
            if toggle_case(frame, range).is_some() {
                self.remember(repeat);
            }
        } else if let Some(op) = Op::from_key(if c == 'x' { 'd' } else { c }) {
            self.operate(frame, op, range, linewise, repeat, config);
        }
        true
    }

    pub(super) fn put(
        &mut self,
        frame: &mut Frame<'_>,
        register: &Register,
        before: bool,
        count: usize,
    ) {
        if register.text.is_empty() || count == 0 {
            return;
        }
        let at = normal_cursor(&frame.text, frame.focus);
        let count = count.min(MAX_COUNT);
        let start = line_start(&frame.text, at);
        let end = line_end(&frame.text, start);
        let (pos, replacement, cursor) = if register.linewise {
            let newline = line_break(&frame.text);
            let mut contents = register.text.repeat(count);
            if before || frame.text.is_empty() {
                (start, contents, start)
            } else if let Some(after) = next_line(&frame.text, at) {
                (after, contents, after)
            } else {
                contents.truncate(contents.len() - if contents.ends_with("\r\n") { 2 } else { 1 });
                contents.insert_str(0, newline);
                (end, contents, end + newline.len())
            }
        } else {
            let pos = if before {
                at
            } else {
                next(&frame.text, at).min(end)
            };
            let contents = register.text.repeat(count);
            let cursor = pos + prev(&contents, contents.len());
            (pos, contents, cursor)
        };
        frame.patch(pos..pos, replacement);
        frame.caret(if register.linewise {
            first_nonblank(&frame.text, cursor)
        } else {
            cursor
        });
        self.remember(Repeat {
            kind: ChangeKind::Put {
                register: register.clone(),
                before,
                count,
            },
            insert: Vec::new(),
        });
    }
}

fn replace_count(keys: Vec<VimKeyEvent>, count: usize) -> Vec<VimKeyEvent> {
    fn after_count(keys: &[VimKeyEvent]) -> &[VimKeyEvent] {
        if keys
            .first()
            .and_then(|key| key.plain_char())
            .is_some_and(|c| matches!(c, '1'..='9'))
        {
            let len = keys
                .iter()
                .take_while(|key| key.plain_char().is_some_and(|c| c.is_ascii_digit()))
                .count();
            &keys[len..]
        } else {
            keys
        }
    }
    let tail = after_count(&keys);
    let mut result: Vec<_> = count
        .to_string()
        .chars()
        .map(VimKeyEvent::character)
        .collect();
    if let [first, remaining @ ..] = tail
        && first.plain_char().and_then(Op::from_key).is_some()
    {
        result.push(*first);
        result.extend_from_slice(after_count(remaining));
    } else {
        result.extend_from_slice(tail);
    }
    result
}

fn indent(frame: &mut Frame<'_>, range: Range<usize>, linewise: bool, outdent: bool) -> bool {
    // Match the Markdown editor's two-space indent step.
    const INDENT: &str = "  ";
    let start = line_start(&frame.text, range.start);
    let last = if range.start < range.end {
        prev(&frame.text, range.end)
    } else {
        range.start
    };
    let mut end = line_start(&frame.text, last);
    if linewise && range.end == frame.text.len() && range.is_empty() {
        end = range.end;
    }
    let stop = line_end(&frame.text, end);
    let mut replacement = String::new();
    for line in frame.text[start..stop].split_inclusive('\n') {
        if outdent {
            let len = if line.starts_with('\t') {
                1
            } else {
                line.bytes()
                    .take(INDENT.len())
                    .take_while(|&b| b == b' ')
                    .count()
            };
            replacement.push_str(&line[len..]);
        } else if line.trim_end_matches(['\r', '\n']).is_empty() {
            replacement.push_str(line);
        } else {
            replacement.push_str(INDENT);
            replacement.push_str(line);
        }
    }
    let modified = frame.patch(start..stop, replacement);
    frame.caret(first_nonblank(&frame.text, start));
    modified
}

pub(super) fn join_lines(frame: &mut Frame<'_>, at: usize, count: usize) -> Option<usize> {
    let end = line_end(&frame.text, line_start(&frame.text, at));
    let mut from = next_line(&frame.text, at)?;
    let mut stop = end;
    let mut replacement = String::new();
    let mut space =
        end > line_start(&frame.text, at) && !frame.text[..end].ends_with(char::is_whitespace);
    for _ in 0..count {
        let begin = first_nonblank(&frame.text, from);
        stop = line_end(&frame.text, from);
        let line = &frame.text[begin..stop];
        if space && !line.is_empty() && !line.starts_with(')') {
            replacement.push(' ');
        }
        replacement.push_str(line);
        if !line.is_empty() {
            space = !line.ends_with(char::is_whitespace);
        }
        let Some(after) = next_line(&frame.text, from) else {
            break;
        };
        from = after;
    }
    frame.patch(end..stop, replacement);
    Some(end)
}

pub(super) fn toggle_case(frame: &mut Frame<'_>, range: Range<usize>) -> Option<usize> {
    let mut replacement = String::new();
    for c in frame.text[range.clone()].chars() {
        if c.is_uppercase() {
            replacement.extend(c.to_lowercase());
        } else {
            replacement.extend(c.to_uppercase());
        }
    }
    let after = range.start + replacement.len();
    (!range.is_empty()).then(|| {
        frame.patch(range, replacement);
        after
    })
}
