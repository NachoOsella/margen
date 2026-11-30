//! Random text with every line-break-like character, driven through every command.
//!
//! The point is not a particular result but that no command hangs, produces a position inside a
//! character, or leaves text that undo cannot restore.

use core_editor::{Buffer, Command, Editor, Selection, Selections, word_range};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "a", "b", "c", " ", "\t", "\n", "\r", "\r\n", "\u{0b}", "\u{0c}", "\u{85}", "\u{2028}",
    "\u{2029}", "-", "*", ">", "`", "#", "[", "]", "1.", "é", "🙂", "\u{301}",
];

fn random_text(rng: &mut Rng) -> String {
    let pieces = rng.below(48);
    let mut text = String::new();
    for _ in 0..pieces {
        text.push_str(PIECES[rng.below(PIECES.len())]);
    }
    text
}

fn boundaries(text: &str) -> Vec<usize> {
    let mut positions: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    positions.push(text.len());
    positions
}

fn random_selections(rng: &mut Rng, text: &str) -> Selections {
    let positions = boundaries(text);
    let count = 1 + rng.below(3);
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let first = positions[rng.below(positions.len())];
        let second = positions[rng.below(positions.len())];
        items.push(match rng.below(4) {
            0 => Selection::caret(first),
            1 if first < second => Selection::new(first, second),
            2 if second < first => Selection::new(first, second),
            _ => Selection::caret(second),
        });
    }
    Selections::new(items)
}

fn commands() -> Vec<Command> {
    vec![
        Command::InsertText("x".into()),
        Command::Paste("p\nq".into()),
        Command::DeleteBackward,
        Command::DeleteForward,
        Command::DeleteWordBackward,
        Command::DeleteWordForward,
        Command::Enter,
        Command::Indent,
        Command::Outdent,
        Command::ToggleBold,
        Command::ToggleItalic,
        Command::ToggleStrike,
        Command::ToggleInlineCode,
        Command::ToggleHighlight,
        Command::SetHeading(2),
        Command::ToggleTask,
        Command::InsertLink,
        Command::MoveLineUp,
        Command::MoveLineDown,
        Command::DuplicateLine,
    ]
}

fn assert_positions(text: &str, editor: &Editor) {
    assert!(!editor.selections().is_empty());
    for selection in editor.selections().iter() {
        assert!(
            selection.anchor <= text.len() && text.is_char_boundary(selection.anchor),
            "anchor {} in {:?}",
            selection.anchor,
            text
        );
        assert!(
            selection.head <= text.len() && text.is_char_boundary(selection.head),
            "head {} in {:?}",
            selection.head,
            text
        );
    }
}

#[test]
fn random_line_breaks_never_hang_or_corrupt() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let commands = commands();
    for case in 0..120 {
        let text = random_text(&mut rng);
        let buffer = Buffer::new(&text);
        for position in boundaries(&text) {
            let range = word_range(&buffer, position);
            assert!(range.start <= range.end && range.end <= text.len());
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        }
        for command in &commands {
            let mut editor = Editor::new(&text);
            editor.set_selections(random_selections(&mut rng, &text));
            let changed = editor.apply(command.clone(), 0);
            let result = editor.text();
            assert_positions(&result, &editor);
            if changed {
                assert!(editor.undo(), "case {case}: undo {command:?}");
                assert_eq!(editor.text(), text, "case {case}: undo {command:?}");
                assert_positions(&editor.text(), &editor);
                assert!(editor.redo(), "case {case}: redo {command:?}");
                assert_eq!(editor.text(), result, "case {case}: redo {command:?}");
                assert_positions(&editor.text(), &editor);
            } else {
                assert!(!editor.can_undo(), "case {case}: {command:?} was recorded");
            }
        }
    }
}

#[test]
fn bare_carriage_returns_are_content() {
    let mut editor = Editor::new("a\rb");
    assert_eq!(editor.buffer().line_count(), 1);
    editor.set_caret(2);
    assert!(editor.apply(Command::DeleteWordBackward, 0));
    assert_eq!(editor.text(), "b");

    let mut editor = Editor::new("a\rb");
    editor.set_caret(1);
    assert!(!editor.apply(Command::MoveLineUp, 0));
    assert_eq!(editor.text(), "a\rb");
}

#[test]
fn only_lf_and_crlf_break_lines() {
    for text in [
        "a\rb",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
        "a\u{0b}b",
        "a\u{0c}b",
    ] {
        assert_eq!(Editor::new(text).buffer().line_count(), 1, "{text:?}");
    }
    assert_eq!(Editor::new("a\nb").buffer().line_count(), 2);
    assert_eq!(Editor::new("a\r\nb").buffer().line_count(), 2);
}
