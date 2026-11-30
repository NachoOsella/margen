use std::collections::BTreeSet;

use core_editor::{Command, Editor, Selection, Selections};

fn typed(text: &str) -> Command {
    Command::InsertText(text.to_string())
}

/// Runs a command at a caret and returns the text and the primary caret afterwards.
fn run(text: &str, caret: usize, command: Command) -> (String, usize) {
    let mut editor = Editor::new(text);
    editor.set_caret(caret);
    assert!(
        editor.apply(command, 0),
        "the command should change the document"
    );
    (editor.text(), editor.selections().primary().head)
}

fn no_change(text: &str, caret: usize, command: Command) {
    let mut editor = Editor::new(text);
    editor.set_caret(caret);
    assert!(
        !editor.apply(command, 0),
        "the command should not change the document"
    );
}

fn run_selected(text: &str, anchor: usize, head: usize, command: Command) -> (String, Selection) {
    let mut editor = Editor::new(text);
    editor.set_selections(Selections::new(vec![Selection::new(anchor, head)]));
    assert!(
        editor.apply(command, 0),
        "the command should change the document"
    );
    (editor.text(), *editor.selections().primary())
}

#[test]
fn insert_text_keeps_multibyte_offsets_valid() {
    let (text, caret) = run("café 🙂", 4, typed("!"));
    assert_eq!(text, "café! 🙂");
    assert_eq!(caret, 5);
}

#[test]
fn multi_cursor_insert_applies_to_every_selection() {
    let mut editor = Editor::new("ab\ncd");
    editor.set_selections(Selections::new(vec![
        Selection::caret(1),
        Selection::caret(4),
    ]));
    assert!(editor.apply(typed("X"), 0));
    assert_eq!(editor.text(), "aXb\ncXd");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(2), Selection::caret(6)]
    );
}

#[test]
fn insert_replaces_a_selection() {
    let (text, selection) = run_selected("hola mundo", 0, 4, typed("adiós"));
    assert_eq!(text, "adiós mundo");
    assert_eq!(selection, Selection::caret(5));
}

#[test]
fn delete_backward_handles_multibyte_and_crlf() {
    let (text, caret) = run("añb", 2, Command::DeleteBackward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);

    let (text, caret) = run("a\r\nb", 3, Command::DeleteBackward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);

    let (text, caret) = run("🙂🙂", 2, Command::DeleteBackward);
    assert_eq!(text, "🙂");
    assert_eq!(caret, 1);
}

#[test]
fn delete_forward_joins_lines_and_keeps_crlf_whole() {
    let (text, caret) = run("ab\ncd", 2, Command::DeleteForward);
    assert_eq!(text, "abcd");
    assert_eq!(caret, 2);

    let (text, caret) = run("a\r\nb", 1, Command::DeleteForward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);
}

#[test]
fn delete_word_backward_skips_spaces_first() {
    let (text, caret) = run("hola mundo cruel", 16, Command::DeleteWordBackward);
    assert_eq!(text, "hola mundo ");
    assert_eq!(caret, 11);

    let (text, _) = run("hola   mundo", 7, Command::DeleteWordBackward);
    assert_eq!(text, "mundo");
}

#[test]
fn delete_word_forward_stops_at_the_next_word() {
    let (text, caret) = run("hola mundo", 0, Command::DeleteWordForward);
    assert_eq!(text, "mundo");
    assert_eq!(caret, 0);
}

#[test]
fn enter_continues_lists_tasks_and_quotes() {
    assert_eq!(run("- item", 6, Command::Enter), ("- item\n- ".into(), 9));
    assert_eq!(
        run("1. first", 8, Command::Enter),
        ("1. first\n2. ".into(), 12)
    );
    assert_eq!(
        run("* [x] done", 10, Command::Enter),
        ("* [x] done\n* [ ] ".into(), 17)
    );
    assert_eq!(
        run("> quoted", 8, Command::Enter),
        ("> quoted\n> ".into(), 11)
    );
    assert_eq!(
        run("> - nested", 10, Command::Enter),
        ("> - nested\n> - ".into(), 15)
    );
    assert_eq!(run("text", 4, Command::Enter), ("text\n".into(), 5));
}

#[test]
fn enter_ends_an_empty_item_and_keeps_outer_markers() {
    assert_eq!(run("- a\n- ", 6, Command::Enter), ("- a\n".into(), 4));
    assert_eq!(run("- [ ] ", 6, Command::Enter), (String::new(), 0));
    assert_eq!(run("> ", 2, Command::Enter), (String::new(), 0));
    assert_eq!(run("> - ", 4, Command::Enter), ("> ".into(), 2));
    assert_eq!(run("- a\n  - ", 8, Command::Enter), ("- a\n  ".into(), 6));
}

#[test]
fn enter_reads_multibyte_item_text_safely() {
    let (text, caret) = run("- café 🙂", 8, Command::Enter);
    assert_eq!(text, "- café 🙂\n- ");
    assert_eq!(caret, 11);

    let (text, caret) = run("- café", 6, Command::Enter);
    assert_eq!(text, "- café\n- ");
    assert_eq!(caret, 9);
}

#[test]
fn enter_splits_an_item_at_the_caret() {
    let (text, caret) = run("- one two", 5, Command::Enter);
    assert_eq!(text, "- one\n-  two");
    assert_eq!(caret, 8);
}

#[test]
fn enter_applies_to_every_selection() {
    let mut editor = Editor::new("- a\n- b");
    editor.set_selections(Selections::new(vec![
        Selection::caret(3),
        Selection::caret(7),
    ]));
    assert!(editor.apply(Command::Enter, 0));
    assert_eq!(editor.text(), "- a\n- \n- b\n- ");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(6), Selection::caret(13)]
    );
}

#[test]
fn indent_and_outdent_shift_whole_lines() {
    let (text, selection) = run_selected("- a\n- b", 0, 7, Command::Indent);
    assert_eq!(text, "  - a\n  - b");
    assert_eq!(selection, Selection::new(2, 11));

    let (text, selection) = run_selected("  - a\n  - b", 2, 11, Command::Outdent);
    assert_eq!(text, "- a\n- b");
    assert_eq!(selection, Selection::new(0, 7));
}

#[test]
fn outdent_removes_a_tab_or_one_space() {
    assert_eq!(run("\t- a", 4, Command::Outdent), ("- a".into(), 3));
    assert_eq!(run(" - a", 4, Command::Outdent), ("- a".into(), 3));
    no_change("- a", 3, Command::Outdent);
}

#[test]
fn indent_leaves_blank_lines_alone() {
    let (text, _) = run_selected("a\n\nb", 0, 4, Command::Indent);
    assert_eq!(text, "  a\n\n  b");
}

#[test]
fn heading_levels_replace_the_marker_and_strip_cleanly() {
    assert_eq!(
        run("title", 0, Command::SetHeading(1)),
        ("# title".into(), 2)
    );
    assert_eq!(
        run("# title", 0, Command::SetHeading(3)),
        ("### title".into(), 4)
    );
    assert_eq!(
        run("### title", 0, Command::SetHeading(0)),
        ("title".into(), 0)
    );
    assert_eq!(
        run("  ## title", 0, Command::SetHeading(1)),
        ("  # title".into(), 0)
    );
    assert_eq!(
        run("> # quote", 0, Command::SetHeading(2)),
        ("> ## quote".into(), 0)
    );
}

#[test]
fn heading_skips_code_fences() {
    let mut editor = Editor::new("```\ncode\n```");
    editor.set_caret(4);
    assert!(!editor.apply(Command::SetHeading(1), 0));
    assert_eq!(editor.text(), "```\ncode\n```");
}

#[test]
fn heading_moves_a_multibyte_caret() {
    assert_eq!(run("🙂x", 0, Command::SetHeading(1)), ("# 🙂x".into(), 2));
    assert_eq!(run("# 🙂", 4, Command::SetHeading(0)), ("🙂".into(), 1));
}

#[test]
fn task_toggles_on_lists_and_plain_lines() {
    assert_eq!(
        run("- item", 5, Command::ToggleTask),
        ("- [ ] item".into(), 9)
    );
    assert_eq!(
        run("- [ ] item", 9, Command::ToggleTask),
        ("- [x] item".into(), 9)
    );
    assert_eq!(
        run("- [x] item", 9, Command::ToggleTask),
        ("- [ ] item".into(), 9)
    );
    assert_eq!(
        run("1. item", 6, Command::ToggleTask),
        ("1. [ ] item".into(), 10)
    );
    assert_eq!(
        run("plain", 5, Command::ToggleTask),
        ("- [ ] plain".into(), 11)
    );
    assert_eq!(
        run("> quote", 7, Command::ToggleTask),
        ("> - [ ] quote".into(), 13)
    );
}

#[test]
fn task_skips_code_fences() {
    let mut editor = Editor::new("```\n- item\n```");
    editor.set_caret(6);
    assert!(!editor.apply(Command::ToggleTask, 0));
    assert_eq!(editor.text(), "```\n- item\n```");
}

#[test]
fn bold_wraps_and_unwraps_a_selection() {
    let (text, selection) = run_selected("a word b", 2, 6, Command::ToggleBold);
    assert_eq!(text, "a **word** b");
    assert_eq!(selection, Selection::new(4, 8));

    let (text, selection) = run_selected("a **word** b", 4, 8, Command::ToggleBold);
    assert_eq!(text, "a word b");
    assert_eq!(selection, Selection::new(2, 6));
}

#[test]
fn bold_toggles_the_word_at_a_caret_and_keeps_it_a_caret() {
    let (text, caret) = run("hola mundo", 7, Command::ToggleBold);
    assert_eq!(text, "hola **mundo**");
    assert_eq!(caret, 9);

    let (text, caret) = run("hola **mundo**", 9, Command::ToggleBold);
    assert_eq!(text, "hola mundo");
    assert_eq!(caret, 7);
}

#[test]
fn italic_and_bold_stack_on_the_same_marker_run() {
    let (text, _) = run("**word**", 3, Command::ToggleItalic);
    assert_eq!(text, "***word***");

    let (text, _) = run("***word***", 4, Command::ToggleItalic);
    assert_eq!(text, "**word**");

    let (text, _) = run("*word*", 3, Command::ToggleBold);
    assert_eq!(text, "***word***");

    let (text, _) = run("***word***", 4, Command::ToggleBold);
    assert_eq!(text, "*word*");
}

#[test]
fn underscore_italics_unwrap_but_not_inside_identifiers() {
    let (text, _) = run("an _emphasis_ here", 8, Command::ToggleItalic);
    assert_eq!(text, "an emphasis here");

    let mut editor = Editor::new("snake_case_name");
    editor.set_caret(7);
    assert!(editor.apply(Command::ToggleItalic, 0));
    assert_eq!(editor.text(), "*snake_case_name*");
}

#[test]
fn strike_code_and_highlight_toggle_around_the_word() {
    assert_eq!(
        run("word", 2, Command::ToggleStrike),
        ("~~word~~".into(), 4)
    );
    assert_eq!(run("~~word~~", 4, Command::ToggleStrike).0, "word");
    assert_eq!(
        run("word", 2, Command::ToggleInlineCode),
        ("`word`".into(), 3)
    );
    assert_eq!(run("`word`", 3, Command::ToggleInlineCode).0, "word");
    assert_eq!(run("``word``", 4, Command::ToggleInlineCode).0, "word");
    assert_eq!(
        run("word", 2, Command::ToggleHighlight),
        ("==word==".into(), 4)
    );
    assert_eq!(run("==word==", 4, Command::ToggleHighlight).0, "word");
}

#[test]
fn inline_toggle_at_an_empty_caret_pairs_the_markers() {
    assert_eq!(run("", 0, Command::ToggleBold), ("****".into(), 2));
    assert_eq!(run("a  b", 2, Command::ToggleItalic), ("a ** b".into(), 3));
}

#[test]
fn link_wraps_a_selection_or_inserts_an_empty_target() {
    assert_eq!(
        run_selected("note", 0, 4, Command::InsertLink),
        ("[[note]]".to_string(), Selection::new(2, 6))
    );
    assert_eq!(run("note", 4, Command::InsertLink), ("note[[]]".into(), 6));
}

#[test]
fn link_applies_to_every_selection() {
    let mut editor = Editor::new("a b");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::new(2, 3),
    ]));
    assert!(editor.apply(Command::InsertLink, 0));
    assert_eq!(editor.text(), "[[]]a [[b]]");
}

#[test]
fn move_line_down_swaps_with_the_next_line() {
    assert_eq!(
        run("a\nb\nc", 0, Command::MoveLineDown),
        ("b\na\nc".into(), 2)
    );
    no_change("a\nb\nc", 4, Command::MoveLineDown);
}

#[test]
fn move_line_up_swaps_with_the_previous_line() {
    assert_eq!(
        run("a\nb\nc", 4, Command::MoveLineUp),
        ("a\nc\nb".into(), 2)
    );
    no_change("a\nb\nc", 0, Command::MoveLineUp);
    no_change("a\n", 2, Command::MoveLineUp);
}

#[test]
fn move_lines_moves_the_whole_selected_block() {
    let (text, selection) = run_selected("a\nb\nc\nd", 2, 5, Command::MoveLineUp);
    assert_eq!(text, "b\nc\na\nd");
    assert_eq!(selection, Selection::new(0, 3));

    let (text, selection) = run_selected("a\nb\nc\nd", 2, 5, Command::MoveLineDown);
    assert_eq!(text, "a\nd\nb\nc");
    assert_eq!(selection, Selection::new(4, 7));
}

#[test]
fn move_lines_keeps_crlf_and_a_missing_final_newline() {
    assert_eq!(
        run("a\r\nb\r\n", 0, Command::MoveLineDown),
        ("b\r\na\r\n".into(), 3)
    );
    assert_eq!(run("a\nb", 2, Command::MoveLineUp), ("b\na".into(), 0));
    assert_eq!(run("a\nb", 0, Command::MoveLineDown), ("b\na".into(), 2));
}

#[test]
fn duplicate_line_copies_the_block_and_lands_on_the_copy() {
    assert_eq!(
        run("a\nb", 0, Command::DuplicateLine),
        ("a\na\nb".into(), 2)
    );
    assert_eq!(
        run("a\nb", 2, Command::DuplicateLine),
        ("a\nb\nb".into(), 4)
    );
    assert_eq!(
        run("a\nb\n", 0, Command::DuplicateLine),
        ("a\na\nb\n".into(), 2)
    );
    assert_eq!(
        run("a\r\nb\r\n", 0, Command::DuplicateLine),
        ("a\r\na\r\nb\r\n".into(), 3)
    );
}

#[test]
fn duplicate_line_copies_a_multiline_selection() {
    let (text, selection) = run_selected("a\nb\nc", 0, 3, Command::DuplicateLine);
    assert_eq!(text, "a\nb\na\nb\nc");
    assert_eq!(selection, Selection::new(4, 7));
}

#[test]
fn typing_groups_within_the_window_and_splits_after_it() {
    let mut editor = Editor::new("");
    assert!(editor.apply(typed("a"), 0));
    assert!(editor.apply(typed("b"), 400));
    assert!(editor.apply(typed("c"), 900));
    assert_eq!(editor.text(), "abc");

    assert!(editor.undo());
    assert_eq!(editor.text(), "");
    assert_eq!(*editor.selections().primary(), Selection::caret(0));

    assert!(editor.redo());
    assert_eq!(editor.text(), "abc");
    assert_eq!(editor.selections().primary().head, 3);

    let mut editor = Editor::new("");
    editor.apply(typed("a"), 0);
    editor.apply(typed("b"), 501);
    assert!(editor.undo());
    assert_eq!(editor.text(), "a");
}

#[test]
fn moving_the_caret_breaks_typing_groups() {
    let mut editor = Editor::new("");
    editor.apply(typed("a"), 0);
    editor.set_caret(0);
    editor.apply(typed("b"), 100);
    assert_eq!(editor.text(), "ba");

    assert!(editor.undo());
    assert_eq!(editor.text(), "a");
}

#[test]
fn backspace_groups_separately_from_typing() {
    let mut editor = Editor::new("");
    editor.apply(typed("abc"), 0);
    editor.apply(Command::DeleteBackward, 600);
    editor.apply(Command::DeleteBackward, 700);
    assert_eq!(editor.text(), "a");

    assert!(editor.undo());
    assert_eq!(editor.text(), "abc");
    assert!(editor.undo());
    assert_eq!(editor.text(), "");
    assert!(!editor.undo());
}

#[test]
fn a_new_edit_clears_redo() {
    let mut editor = Editor::new("");
    editor.apply(typed("a"), 0);
    editor.apply(typed("b"), 600);
    assert!(editor.undo());
    editor.apply(typed("c"), 1200);
    assert!(!editor.redo());
    assert_eq!(editor.text(), "ac");
}

#[test]
fn compound_commands_undo_in_one_step() {
    let mut editor = Editor::new("title");
    editor.set_caret(0);
    editor.apply(Command::SetHeading(2), 0);
    editor.apply(Command::ToggleTask, 100);
    assert_eq!(editor.text(), "- [ ] ## title");

    assert!(editor.undo());
    assert_eq!(editor.text(), "## title");
    assert!(editor.undo());
    assert_eq!(editor.text(), "title");
}

#[test]
fn undo_restores_every_caret_of_a_multi_cursor_edit() {
    let mut editor = Editor::new("ab\ncd");
    editor.set_selections(Selections::new(vec![
        Selection::caret(1),
        Selection::caret(4),
    ]));
    editor.apply(typed("X"), 0);
    assert_eq!(editor.text(), "aXb\ncXd");

    assert!(editor.undo());
    assert_eq!(editor.text(), "ab\ncd");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(1), Selection::caret(4)]
    );
}

#[test]
fn undo_and_redo_are_available_as_commands() {
    let mut editor = Editor::new("");
    editor.apply(typed("a"), 0);
    assert!(editor.apply(Command::Undo, 0));
    assert_eq!(editor.text(), "");
    assert!(editor.apply(Command::Redo, 0));
    assert_eq!(editor.text(), "a");
}

#[test]
fn active_lines_follow_every_caret() {
    let mut editor = Editor::new("a\nbc\nd");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::caret(5),
    ]));
    assert_eq!(editor.active_lines(), BTreeSet::from([0, 2]));
}

#[test]
fn heading_levels_above_six_are_ignored() {
    no_change("title", 0, Command::SetHeading(7));
}

#[test]
fn set_selections_clamps_to_the_buffer_and_keeps_the_primary() {
    let mut editor = Editor::new("abc");
    editor.set_selections(Selections::with_primary(
        vec![Selection::new(1, 99), Selection::caret(50)],
        1,
    ));
    assert_eq!(editor.selections().to_vec(), vec![Selection::new(1, 3)]);
    assert_eq!(editor.selections().primary().head, 3);
}
