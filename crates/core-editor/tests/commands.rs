use std::collections::BTreeSet;
use std::time::{Duration, Instant};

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
    let (text, caret) = run("café 🙂", 5, typed("!"));
    assert_eq!(text, "café! 🙂");
    assert_eq!(caret, 6);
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
    assert_eq!(selection, Selection::caret(6));
}

#[test]
fn delete_backward_handles_multibyte_and_crlf() {
    let (text, caret) = run("añb", 3, Command::DeleteBackward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);

    let (text, caret) = run("a\r\nb", 3, Command::DeleteBackward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);

    no_change("🙂🙂", 0, Command::DeleteBackward);

    let (text, caret) = run("🙂🙂", 4, Command::DeleteBackward);
    assert_eq!(text, "🙂");
    assert_eq!(caret, 0);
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
    let (text, caret) = run("- café 🙂", 12, Command::Enter);
    assert_eq!(text, "- café 🙂\n- ");
    assert_eq!(caret, 15);

    let (text, caret) = run("- café", 7, Command::Enter);
    assert_eq!(text, "- café\n- ");
    assert_eq!(caret, 10);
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
    assert_eq!(run("# 🙂", 6, Command::SetHeading(0)), ("🙂".into(), 4));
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

#[test]
fn multi_caret_word_backspace_unions_overlapping_deletes() {
    let mut editor = Editor::new("hello");
    editor.set_selections(Selections::new(vec![
        Selection::caret(2),
        Selection::caret(4),
    ]));
    assert!(editor.apply(Command::DeleteWordBackward, 0));
    assert_eq!(editor.text(), "o");
    assert_eq!(editor.selections().to_vec(), [Selection::caret(0)]);
}

#[test]
fn backspace_removes_whole_grapheme_clusters() {
    let family = "👨‍👩‍👧";
    let source = format!("a{family}b");
    let (text, caret) = run(&source, 1 + family.len(), Command::DeleteBackward);
    assert_eq!(text, "ab");
    assert_eq!(caret, 1);

    let (text, caret) = run("🇪🇸x", 8, Command::DeleteBackward);
    assert_eq!(text, "x");
    assert_eq!(caret, 0);

    let (text, caret) = run("e\u{301}x", 3, Command::DeleteBackward);
    assert_eq!(text, "x");
    assert_eq!(caret, 0);

    let (text, caret) = run("\u{301}x", 2, Command::DeleteBackward);
    assert_eq!(text, "x");
    assert_eq!(caret, 0);

    let (text, caret) = run("x🇪🇸", 1, Command::DeleteForward);
    assert_eq!(text, "x");
    assert_eq!(caret, 1);
}

#[test]
fn move_line_down_handles_unequal_line_lengths() {
    let (text, caret) = run("a\nlonger line\nc", 0, Command::MoveLineDown);
    assert_eq!(text, "longer line\na\nc");
    assert_eq!(caret, 12);

    let (text, caret) = run("longer line\na\nc", 12, Command::MoveLineUp);
    assert_eq!(text, "a\nlonger line\nc");
    assert_eq!(caret, 0);
}

#[test]
fn move_lines_with_disjoint_selections() {
    let mut editor = Editor::new("a\nbb\nccc\ndddd");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::caret(7),
    ]));
    assert!(editor.apply(Command::MoveLineDown, 0));
    assert_eq!(editor.text(), "bb\na\ndddd\nccc");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(3), Selection::caret(12)]
    );
}

#[test]
fn duplicate_lines_with_disjoint_selections() {
    let mut editor = Editor::new("a\nbb\nccc");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::caret(5),
    ]));
    assert!(editor.apply(Command::DuplicateLine, 0));
    assert_eq!(editor.text(), "a\na\nbb\nccc\nccc");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(2), Selection::caret(11)]
    );
}

#[test]
fn duplicate_line_handles_unequal_line_lengths() {
    let (text, caret) = run("a\nlonger", 0, Command::DuplicateLine);
    assert_eq!(text, "a\na\nlonger");
    assert_eq!(caret, 2);
    let (text, caret) = run("a\nlonger", 2, Command::DuplicateLine);
    assert_eq!(text, "a\nlonger\nlonger");
    assert_eq!(caret, 9);
}

#[test]
fn enter_renumbers_following_ordered_siblings() {
    let (text, caret) = run("1. one\n2. three\n3. four", 6, Command::Enter);
    assert_eq!(text, "1. one\n2. \n3. three\n4. four");
    assert_eq!(caret, 10);

    let (text, _) = run("1. one\n2. two\n3. three", 11, Command::Enter);
    assert_eq!(text, "1. one\n2. t\n3. wo\n4. three");
}

#[test]
fn enter_inside_a_fence_never_continues_a_list() {
    let (text, caret) = run("```\n- item\n```", 10, Command::Enter);
    assert_eq!(text, "```\n- item\n\n```");
    assert_eq!(caret, 11);
}

#[test]
fn enter_inside_a_quoted_fence_keeps_the_quote() {
    let (text, caret) = run("> ```\n> - item\n> ```", 14, Command::Enter);
    assert_eq!(text, "> ```\n> - item\n> \n> ```");
    assert_eq!(caret, 17);
}

#[test]
fn enter_uses_the_line_ending_style() {
    let (text, caret) = run("a\r\nb", 1, Command::Enter);
    assert_eq!(text, "a\r\n\r\nb");
    assert_eq!(caret, 3);

    let (text, caret) = run("- item\r\nx", 6, Command::Enter);
    assert_eq!(text, "- item\r\n- \r\nx");
    assert_eq!(caret, 10);
}

#[test]
fn enter_removes_one_quote_level_at_a_time() {
    let mut editor = Editor::new("> > ");
    editor.set_caret(4);
    assert!(editor.apply(Command::Enter, 0));
    assert_eq!(editor.text(), "> ");
    assert_eq!(editor.selections().primary().head, 2);

    assert!(editor.apply(Command::Enter, 100));
    assert_eq!(editor.text(), "");
    assert_eq!(editor.selections().primary().head, 0);
}

#[test]
fn toggles_do_not_treat_escaped_markers_as_a_wrap() {
    let (text, _) = run("\\*word\\*", 3, Command::ToggleItalic);
    assert_eq!(text, "\\**word*\\*");
    let (text, _) = run("\\**word*\\*", 4, Command::ToggleItalic);
    assert_eq!(text, "\\*word\\*");
}

#[test]
fn inline_code_uses_a_longer_run_than_the_content() {
    let (text, selection) = run_selected("a`b", 0, 3, Command::ToggleInlineCode);
    assert_eq!(text, "``a`b``");
    assert_eq!(selection, Selection::new(2, 5));

    let (text, selection) = run_selected("``a`b``", 2, 5, Command::ToggleInlineCode);
    assert_eq!(text, "a`b");
    assert_eq!(selection, Selection::new(0, 3));
}

#[test]
fn toggles_preserve_a_reversed_selection() {
    let (text, selection) = run_selected("a word b", 6, 2, Command::ToggleBold);
    assert_eq!(text, "a **word** b");
    assert_eq!(selection, Selection::new(8, 4));

    let (text, selection) = run_selected("a **word** b", 8, 4, Command::ToggleBold);
    assert_eq!(text, "a word b");
    assert_eq!(selection, Selection::new(6, 2));

    let (text, selection) = run_selected("note", 4, 0, Command::InsertLink);
    assert_eq!(text, "[[note]]");
    assert_eq!(selection, Selection::new(6, 2));
}

#[test]
fn a_selection_change_ends_the_typing_group() {
    let mut editor = Editor::new("");
    editor.set_caret(0);
    editor.apply(typed("a"), 0);
    editor.set_caret(1);
    editor.apply(typed("b"), 100);
    assert_eq!(editor.text(), "ab");

    assert!(editor.undo());
    assert_eq!(editor.text(), "a");
    assert!(editor.undo());
    assert_eq!(editor.text(), "");
}

#[test]
fn paste_is_its_own_undo_step() {
    let mut editor = Editor::new("");
    editor.apply(typed("a"), 0);
    editor.apply(Command::Paste("bc".into()), 100);
    assert_eq!(editor.text(), "abc");
    assert!(editor.undo());
    assert_eq!(editor.text(), "a");
    assert!(editor.redo());
    assert_eq!(editor.text(), "abc");

    editor.apply(typed("d"), 200);
    assert!(editor.undo());
    assert_eq!(editor.text(), "abc");
}

#[test]
fn no_op_edits_are_not_recorded() {
    let mut editor = Editor::new("a");
    editor.set_caret(0);
    assert!(!editor.apply(Command::MoveLineUp, 0));
    assert!(!editor.can_undo());

    editor.apply(typed("x"), 10);
    assert!(!editor.apply(Command::MoveLineUp, 20));
    assert!(editor.undo());
    assert_eq!(editor.text(), "a");
}

#[test]
fn edit_spans_describe_typing_newlines_and_undo() {
    let mut editor = Editor::new("abc\ndef");
    editor.set_caret(3);
    assert!(editor.apply(Command::Enter, 0));
    let edit = editor.take_edit().unwrap();
    assert_eq!(
        (edit.first_line, edit.last_line, edit.line_delta),
        (0, 1, 1)
    );
    assert!(editor.take_edit().is_none());

    editor.set_caret(0);
    editor.apply(typed("x"), 10);
    let edit = editor.take_edit().unwrap();
    assert_eq!(
        (edit.first_line, edit.last_line, edit.line_delta),
        (0, 0, 0)
    );

    editor.apply(Command::Undo, 20);
    let edit = editor.take_edit().unwrap();
    assert_eq!(
        (edit.first_line, edit.last_line, edit.line_delta),
        (0, 0, 0)
    );
    assert_eq!(editor.text(), "abc\n\ndef");
}

#[test]
fn dropped_conflicting_edits_do_not_keep_their_carets() {
    let mut editor = Editor::new("- ");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::new(1, 2),
    ]));
    assert!(editor.apply(Command::Enter, 0));
    assert_eq!(editor.text(), "");
    assert_eq!(editor.selections().to_vec(), [Selection::caret(0)]);
}

#[test]
fn a_caret_with_nothing_to_delete_still_survives() {
    let mut editor = Editor::new("hello");
    editor.set_selections(Selections::new(vec![
        Selection::caret(0),
        Selection::caret(4),
    ]));
    assert!(editor.apply(Command::DeleteBackward, 0));
    assert_eq!(editor.text(), "helo");
    assert_eq!(
        editor.selections().to_vec(),
        [Selection::caret(0), Selection::caret(3)]
    );
}

#[test]
fn multi_caret_indent_keeps_every_caret() {
    let mut editor = Editor::new("- a\n- b");
    editor.set_selections(Selections::new(vec![
        Selection::caret(2),
        Selection::caret(6),
    ]));
    assert!(editor.apply(Command::Indent, 0));
    assert_eq!(editor.text(), "  - a\n  - b");
    assert_eq!(editor.selections().len(), 2);
}

#[test]
fn move_keeps_a_selection_ending_at_the_next_line_start() {
    let (text, selection) = run_selected("abc\ndef\nghi", 4, 8, Command::MoveLineUp);
    assert_eq!(text, "def\nabc\nghi");
    assert_eq!(selection, Selection::new(0, 4));

    let (text, selection) = run_selected("abc\ndef\nghi", 0, 4, Command::MoveLineDown);
    assert_eq!(text, "def\nabc\nghi");
    assert_eq!(selection, Selection::new(4, 8));

    let (text, selection) = run_selected("abc\ndef\nghi", 8, 4, Command::MoveLineUp);
    assert_eq!(text, "def\nabc\nghi");
    assert_eq!(selection, Selection::new(4, 0));
}

#[test]
fn duplicate_keeps_a_selection_ending_at_the_next_line_start() {
    let (text, selection) = run_selected("abc\ndef\nghi", 4, 8, Command::DuplicateLine);
    assert_eq!(text, "abc\ndef\ndef\nghi");
    assert_eq!(selection, Selection::new(8, 12));
}

#[test]
fn enter_at_two_ordered_items_renumbers_once_per_list() {
    let mut editor = Editor::new("1. first\n2. second\n3. third");
    editor.set_selections(Selections::new(vec![
        Selection::caret(8),
        Selection::caret(18),
    ]));
    assert!(editor.apply(Command::Enter, 0));
    assert_eq!(editor.text(), "1. first\n2. \n3. second\n4. \n5. third");
}

#[test]
fn enter_keeps_the_first_number_of_an_ordered_list() {
    let (text, _) = run("5. a\n6. b", 4, Command::Enter);
    assert_eq!(text, "5. a\n6. \n7. b");
}

#[test]
fn ordered_markers_stop_at_nine_digits() {
    let (text, _) = run("123456789. nine", 15, Command::Enter);
    assert_eq!(text, "123456789. nine\n123456790. ");
}

#[test]
fn ten_digit_ordered_markers_are_not_lists() {
    let (text, _) = run("1234567890. not a list", 22, Command::Enter);
    assert_eq!(text, "1234567890. not a list\n");
}

#[test]
#[ignore = "benchmark: Enter at the tail of a 12.5k-line list"]
fn enter_at_the_tail_of_a_long_list() {
    let mut source = String::with_capacity(12_500 * 12);
    for index in 0..12_500 {
        source.push_str(&format!("- item {index}\n"));
    }
    let mut editor = Editor::new(&source);
    let last = editor.buffer().last_content_line();
    editor.set_caret(editor.buffer().line_end(last));
    let start = Instant::now();
    assert!(editor.apply(Command::Enter, 0));
    let elapsed = start.elapsed();
    let limit = if cfg!(debug_assertions) {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(1)
    };
    eprintln!("Enter at the tail of 12.5k lines: {elapsed:?}");
    assert!(elapsed < limit, "Enter took {elapsed:?}");
}

#[test]
fn a_quoted_fence_ends_when_the_quote_depth_drops() {
    let (text, caret) = run("> ```\n> code\n\n- item", 20, Command::Enter);
    assert_eq!(text, "> ```\n> code\n\n- item\n- ");
    assert_eq!(caret, 23);
}

#[test]
fn enter_renumbers_past_nested_children() {
    let (text, _) = run("1. first\n   - child\n2. second", 8, Command::Enter);
    assert_eq!(text, "1. first\n2. \n   - child\n3. second");
}

#[test]
fn ordered_renumbering_never_emits_ten_digits() {
    let mut editor = Editor::new("999999999. nine\n999999999. ten");
    editor.set_caret(15);
    assert!(editor.apply(Command::Enter, 0));
    let text = editor.text();
    assert!(!text.contains("1000000000"), "{text:?}");
    assert!(text.starts_with("999999999. nine\n999999999. "), "{text:?}");
}

#[test]
#[ignore = "benchmark: Enter at the head of a 12.5k-line ordered list"]
fn enter_at_the_head_of_a_long_ordered_list() {
    let mut source = String::new();
    for index in 1..=12_500 {
        source.push_str(&format!("{index}. item {index}\n"));
    }
    let mut editor = Editor::new(&source);
    editor.set_caret(editor.buffer().line_end(0));
    let start = Instant::now();
    assert!(editor.apply(Command::Enter, 0));
    let elapsed = start.elapsed();
    let limit = if cfg!(debug_assertions) {
        Duration::from_secs(2)
    } else {
        Duration::from_millis(8)
    };
    eprintln!("Enter at the head of 12.5k ordered lines: {elapsed:?}");
    assert!(elapsed < limit, "Enter took {elapsed:?}");
}

#[test]
fn enter_on_an_ordered_item_replaces_the_selection() {
    let (text, caret) = run_selected("1. one two", 7, 10, Command::Enter);
    assert_eq!(text, "1. one \n2. ");
    assert_eq!(caret, Selection::caret(11));
}

#[test]
fn enter_on_a_parent_and_a_nested_ordered_item_keeps_both() {
    let mut editor = Editor::new("1. first\n   1. child\n2. second");
    editor.set_selections(Selections::new(vec![
        Selection::caret(8),
        Selection::caret(20),
    ]));
    assert!(editor.apply(Command::Enter, 0));
    assert_eq!(
        editor.text(),
        "1. first\n2. \n   1. child\n   2. \n3. second"
    );
}

#[test]
fn a_top_level_fence_ends_the_list_run() {
    let (text, _) = run(
        "1. first\n\n```\ncode\n```\n\n1. independent",
        8,
        Command::Enter,
    );
    assert_eq!(text, "1. first\n2. \n\n```\ncode\n```\n\n1. independent");
}

#[test]
fn the_line_that_leaves_a_quoted_fence_continues_a_list() {
    let (text, caret) = run("> ```\n> code\n- item", 19, Command::Enter);
    assert_eq!(text, "> ```\n> code\n- item\n- ");
    assert_eq!(caret, 22);
}

#[test]
#[ignore = "benchmark: word-backspace over a 100k-byte token"]
fn delete_word_backward_over_a_100k_token() {
    let mut source = "a".repeat(100_000);
    source.push_str(" tail");
    let mut editor = Editor::new(&source);
    editor.set_caret(100_000);
    let start = Instant::now();
    assert!(editor.apply(Command::DeleteWordBackward, 0));
    let elapsed = start.elapsed();
    assert_eq!(editor.text(), " tail");
    let limit = if cfg!(debug_assertions) {
        Duration::from_millis(300)
    } else {
        Duration::from_millis(2)
    };
    eprintln!("word-backspace over 100k bytes: {elapsed:?}");
    assert!(elapsed < limit, "word-backspace took {elapsed:?}");
}
