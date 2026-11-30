use std::time::{Duration, Instant};

use core_editor::{Buffer, Editor, SearchMode, SearchOptions, Selection, Selections, find_all};

fn plain() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Plain,
        case_insensitive: false,
    }
}

fn regex() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Regex,
        case_insensitive: false,
    }
}

fn insensitive(mode: SearchMode) -> SearchOptions {
    SearchOptions {
        mode,
        case_insensitive: true,
    }
}

#[test]
fn plain_search_escapes_regex_metacharacters() {
    let buffer = Buffer::new("a.b a.b axb");
    let found = find_all(&buffer, "a.b", plain()).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].range, 0..3);
    assert_eq!(found[1].range, 4..7);

    let found = find_all(&buffer, "a.b", regex()).unwrap();
    assert_eq!(found.len(), 3);
}

#[test]
fn case_insensitive_search_folds_both_modes() {
    let buffer = Buffer::new("Hola hola HOLA");
    for mode in [SearchMode::Plain, SearchMode::Regex] {
        let found = find_all(&buffer, "hola", insensitive(mode)).unwrap();
        assert_eq!(found.len(), 3, "{mode:?}");
    }
}

#[test]
fn regex_search_reports_byte_ranges() {
    let buffer = Buffer::new("é1, 世界2");
    let found = find_all(&buffer, r"\d", regex()).unwrap();
    assert_eq!(found[0].range, 2..3);
    assert_eq!(found[1].range, 11..12);
}

#[test]
fn invalid_regex_reports_an_error() {
    let buffer = Buffer::new("text");
    let error = find_all(&buffer, "(", regex()).unwrap_err();
    assert!(!error.message().is_empty());
    assert_eq!(error.to_string(), error.message());
}

#[test]
fn empty_query_and_zero_width_matches_are_skipped() {
    let buffer = Buffer::new("abc");
    assert!(find_all(&buffer, "", plain()).unwrap().is_empty());
    assert!(find_all(&buffer, r"\b", regex()).unwrap().is_empty());
}

#[test]
fn replace_all_counts_and_undoes_in_one_step() {
    let mut editor = Editor::new("foo foo foo");
    let count = editor.replace_all("foo", "bar", plain(), 0).unwrap();
    assert_eq!(count, 3);
    assert_eq!(editor.text(), "bar bar bar");

    assert!(editor.undo());
    assert_eq!(editor.text(), "foo foo foo");
}

#[test]
fn replace_all_keeps_multibyte_offsets() {
    let mut editor = Editor::new("café café");
    let count = editor.replace_all("café", "tea", plain(), 0).unwrap();
    assert_eq!(count, 2);
    assert_eq!(editor.text(), "tea tea");
}

#[test]
fn regex_replace_expands_capture_groups() {
    let mut editor = Editor::new("one two");
    let count = editor.replace_all(r"(\w+)", "[$1]", regex(), 0).unwrap();
    assert_eq!(count, 2);
    assert_eq!(editor.text(), "[one] [two]");
}

#[test]
fn plain_replace_does_not_expand_dollar_groups() {
    let mut editor = Editor::new("a a");
    let count = editor.replace_all("a", "$1", plain(), 0).unwrap();
    assert_eq!(count, 2);
    assert_eq!(editor.text(), "$1 $1");
}

#[test]
fn replace_all_keeps_the_selections_mapped() {
    let mut editor = Editor::new("one two");
    editor.set_selections(Selections::new(vec![Selection::caret(7)]));
    editor.replace_all("one", "1", plain(), 0).unwrap();
    assert_eq!(editor.text(), "1 two");
    assert_eq!(*editor.selections().primary(), Selection::caret(5));
}

#[test]
fn replace_all_with_no_match_reports_zero() {
    let mut editor = Editor::new("text");
    assert_eq!(editor.replace_all("missing", "x", plain(), 0).unwrap(), 0);
    assert!(!editor.can_undo());
}

#[test]
#[ignore = "benchmark: replace-all with 30k matches"]
fn replace_all_thirty_thousand_matches() {
    let mut source = String::new();
    for _ in 0..3000 {
        source.push_str("foo foo foo foo foo foo foo foo foo foo\n");
    }
    let mut editor = Editor::new(&source);
    let start = Instant::now();
    let count = editor.replace_all("foo", "bar", plain(), 0).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(count, 30_000);
    assert!(editor.text().starts_with("bar bar"));

    let limit = if cfg!(debug_assertions) {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(20)
    };
    eprintln!("replace-all 30k matches: {elapsed:?}");
    assert!(elapsed < limit, "replace-all took {elapsed:?}");
}
