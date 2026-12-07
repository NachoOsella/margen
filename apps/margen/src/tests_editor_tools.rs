//! Headless tests for wikilink autocomplete, find and replace, and the default view of new tabs.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::{State, editor_view, on_key, pane_key, poll, view};

/// A vault in the system temp directory, removed on drop. Never the repository's fixtures.
struct Vault(PathBuf);

impl Vault {
    fn new(files: &[(&str, &str)]) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "margen-editor-tools-{}-{unique}",
            std::process::id()
        ));
        for (path, source) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("the folder");
            std::fs::write(file, source).expect("the note");
        }
        Self(root)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).expect("the note")
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(vault: &Vault, note: &str) -> Runtime<State> {
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync(note).expect("the note opens");
    state.sync_editors();
    let mut rt = Runtime::new(state, view, (1000.0, 700.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn focus_editor_at(rt: &mut Runtime<State>, at: usize) {
    rt.update(|_, tx| tx.focus(pane_key(0, "editor"), true));
    rt.frame(0.0);
    rt.state.panes[0].tabs[0].editor.text.set_caret(at);
    rt.frame(0.0);
}

fn body(rt: &Runtime<State>) -> String {
    rt.state.panes[0].tabs[0].editor.body().to_owned()
}

fn selection(rt: &Runtime<State>) -> (usize, usize) {
    rt.state.panes[0].tabs[0].editor.text.range()
}

fn key(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

fn plain(rt: &mut Runtime<State>, pressed: Key) {
    key(rt, pressed, Mods::default());
}

fn shift(rt: &mut Runtime<State>, pressed: Key) {
    key(
        rt,
        pressed,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
}

fn primary() -> Mods {
    if cfg!(target_os = "macos") {
        Mods {
            cmd: true,
            logo: true,
            ..Mods::default()
        }
    } else {
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        }
    }
}

fn shortcut(rt: &mut Runtime<State>, character: char) {
    key(rt, Key::Command(character), primary());
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for character in text.chars() {
        plain(rt, Key::Text(character.to_string()));
    }
}

fn shows(rt: &Runtime<State>, wanted: &str) -> bool {
    rt.elements()
        .iter()
        .any(|element| element.text.as_deref() == Some(wanted))
}

fn popup_rows(rt: &Runtime<State>) -> usize {
    (0..20)
        .take_while(|index| rt.find(&format!("link-complete:{index}")).is_some())
        .count()
}

const NOTES: &[(&str, &str)] = &[
    ("Note.md", "Start "),
    (
        "Projects/Alpha plan.md",
        "# Alpha plan\n\n## Goals\n\n## Risks\n",
    ),
    ("Beta.md", "# Beta\n"),
    ("Café ñandú.md", "# Café\n"),
];

#[test]
fn typing_two_brackets_lists_notes_and_enter_inserts_the_link() {
    let vault = Vault::new(NOTES);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 6);
    type_text(&mut rt, "[[");
    assert!(rt.find("link-complete").is_some(), "`[[` opens the popup");
    assert!(popup_rows(&rt) >= 3, "an empty query lists notes");

    type_text(&mut rt, "alp");
    assert_eq!(popup_rows(&rt), 1, "the query filters the notes");
    assert!(
        rt.state.panes[0].tabs[0]
            .editor
            .text
            .text
            .ends_with("[[alp"),
        "typing still reaches the editor"
    );
    plain(&mut rt, Key::Enter);
    assert_eq!(body(&rt), "Start [[Alpha plan]]");
    assert_eq!(selection(&rt), (20, 20), "the caret lands after the link");
    assert!(rt.find("link-complete").is_none(), "accepting closes it");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);

    rt.frame(0.31);
    assert_eq!(vault.read("Note.md"), "Start [[Alpha plan]]");

    shortcut(&mut rt, 'z');
    assert_eq!(body(&rt), "Start [[alp", "one undo removes the completion");
}

#[test]
fn arrows_move_and_tab_accepts_reusing_a_closing_pair() {
    let vault = Vault::new(&[
        ("Note.md", "x [[]] y"),
        ("Aa.md", ""),
        ("Ab.md", ""),
        ("Ac.md", ""),
    ]);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 4);
    type_text(&mut rt, "a");
    assert_eq!(popup_rows(&rt), 3);
    plain(&mut rt, Key::Down);
    plain(&mut rt, Key::Down);
    plain(&mut rt, Key::Down);
    assert_eq!(rt.state.link_complete.selected, 0, "Down wraps to the top");
    plain(&mut rt, Key::Up);
    assert_eq!(rt.state.link_complete.selected, 2, "Up wraps to the bottom");
    plain(&mut rt, Key::Tab);
    assert_eq!(body(&rt), "x [[Ac]] y", "the existing `]]` is reused");
    assert_eq!(selection(&rt), (8, 8));
}

#[test]
fn escape_dismisses_without_editing_and_typing_reopens() {
    let vault = Vault::new(NOTES);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 6);
    type_text(&mut rt, "[[Be");
    assert!(rt.find("link-complete").is_some());
    plain(&mut rt, Key::Escape);
    assert!(rt.find("link-complete").is_none());
    assert_eq!(body(&rt), "Start [[Be");
    assert_eq!(
        rt.presented_focus_key(),
        Some(&pane_key(0, "editor")[..]),
        "the editor keeps focus"
    );
    plain(&mut rt, Key::Enter);
    assert_eq!(
        body(&rt),
        "Start [[Be\n",
        "Enter types again once dismissed"
    );
    shortcut(&mut rt, 'z');
    rt.state.panes[0].tabs[0].editor.text.set_caret(10);
    type_text(&mut rt, "t");
    assert!(rt.find("link-complete").is_some(), "typing reopens it");
}

#[test]
fn moving_the_caret_out_of_the_link_or_closing_it_hides_the_popup() {
    let vault = Vault::new(NOTES);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 6);
    type_text(&mut rt, "[[B");
    assert!(rt.find("link-complete").is_some());
    plain(&mut rt, Key::Left);
    plain(&mut rt, Key::Left);
    plain(&mut rt, Key::Left);
    assert!(rt.find("link-complete").is_none(), "the caret left `[[`");
    plain(&mut rt, Key::End);
    type_text(&mut rt, "]]");
    assert!(
        rt.find("link-complete").is_none(),
        "a closed link has no popup"
    );
}

#[test]
fn completion_is_safe_with_multi_byte_text() {
    let vault = Vault::new(NOTES);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 6);
    type_text(&mut rt, "ñ [[ñan");
    assert_eq!(popup_rows(&rt), 1);
    plain(&mut rt, Key::Enter);
    assert_eq!(body(&rt), "Start ñ [[Café ñandú]]");
    let (start, _) = selection(&rt);
    assert_eq!(start, body(&rt).len());
}

#[test]
fn a_hash_lists_the_headings_of_the_named_note() {
    let vault = Vault::new(NOTES);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 6);
    type_text(&mut rt, "[[Alpha plan#");
    assert_eq!(popup_rows(&rt), 3, "every heading of the note");
    type_text(&mut rt, "ri");
    assert_eq!(popup_rows(&rt), 1);
    plain(&mut rt, Key::Enter);
    assert_eq!(body(&rt), "Start [[Alpha plan#Risks]]");
}

#[test]
fn a_bare_hash_lists_the_open_notes_unsaved_headings() {
    let vault = Vault::new(&[("Note.md", "# Intro\n\n## Details\n\n")]);
    let mut rt = open(&vault, "Note.md");
    let end = body(&rt).len();
    focus_editor_at(&mut rt, end);
    type_text(&mut rt, "## Fresh\n[[#fr");
    assert_eq!(popup_rows(&rt), 1, "a heading typed a moment ago counts");
    plain(&mut rt, Key::Tab);
    assert!(body(&rt).ends_with("[[#Fresh]]"), "{}", body(&rt));
}

#[test]
fn mod_f_finds_steps_and_escape_returns_to_the_editor() {
    let vault = Vault::new(&[("Note.md", "one Two two\ntwo three TWO\n")]);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 0);
    shortcut(&mut rt, 'f');
    assert!(rt.find(&pane_key(0, "find-bar")).is_some());
    assert_eq!(
        rt.presented_focus_key(),
        Some(&pane_key(0, "find-input")[..])
    );
    type_text(&mut rt, "two");
    assert_eq!(selection(&rt), (4, 7), "the first match is selected");
    assert!(shows(&rt, "1 / 4"));

    plain(&mut rt, Key::Enter);
    assert_eq!(selection(&rt), (8, 11));
    assert!(shows(&rt, "2 / 4"));
    shift(&mut rt, Key::Enter);
    shift(&mut rt, Key::Enter);
    assert_eq!(
        selection(&rt),
        (22, 25),
        "Shift+Enter wraps to the last match"
    );

    let (x, y) = rt
        .find(&pane_key(0, "find-match-case"))
        .expect("the toggle");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(rt.state.find.match_case);
    assert!(shows(&rt, "1 / 2"), "only lowercase matches remain");
    assert_eq!(selection(&rt), (8, 11));

    rt.update(|_, tx| tx.focus(pane_key(0, "find-input"), true));
    rt.frame(0.0);
    plain(&mut rt, Key::Escape);
    assert!(rt.find(&pane_key(0, "find-bar")).is_none());
    assert_eq!(rt.presented_focus_key(), Some(&pane_key(0, "editor")[..]));
    assert_eq!(selection(&rt), (8, 11), "the match stays selected");
    assert!(
        !rt.state.panes[0].tabs[0].editor.dirty,
        "finding edits nothing"
    );
}

#[test]
fn reopening_find_keeps_the_query_rather_than_the_selected_match() {
    let vault = Vault::new(&[("Note.md", "One one\n")]);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 0);
    shortcut(&mut rt, 'f');
    type_text(&mut rt, "one");
    assert_eq!(selection(&rt), (0, 3));

    shortcut(&mut rt, 'h');
    assert_eq!(rt.state.find.query.text, "one");
    assert_eq!(selection(&rt), (0, 3));
    assert_eq!(
        rt.presented_focus_key(),
        Some(&pane_key(0, "find-replace-input")[..])
    );
}

#[test]
fn a_short_selection_seeds_the_query_and_no_match_says_so() {
    let vault = Vault::new(&[("Note.md", "alpha beta alpha\n")]);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 0);
    rt.state.panes[0].tabs[0].editor.text.set_selection(6, 10);
    shortcut(&mut rt, 'f');
    assert_eq!(rt.state.find.query.text, "beta");
    assert!(shows(&rt, "1 / 1"));
    shortcut(&mut rt, 'a');
    type_text(&mut rt, "zzz");
    assert!(shows(&rt, "No matches"));
}

#[test]
fn replace_and_replace_all_are_undoable_edits_that_autosave() {
    let vault = Vault::new(&[("Note.md", "cat dog cat bird cat\n")]);
    let mut rt = open(&vault, "Note.md");
    focus_editor_at(&mut rt, 0);
    shortcut(&mut rt, 'h');
    assert!(rt.find(&pane_key(0, "find-replace-input")).is_some());
    rt.update(|_, tx| tx.focus(pane_key(0, "find-input"), true));
    rt.frame(0.0);
    type_text(&mut rt, "cat");
    rt.update(|_, tx| tx.focus(pane_key(0, "find-replace-input"), true));
    rt.frame(0.0);
    type_text(&mut rt, "fox");

    plain(&mut rt, Key::Enter);
    assert_eq!(body(&rt), "fox dog cat bird cat\n");
    assert_eq!(selection(&rt), (8, 11), "the next match is selected");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);

    let (x, y) = rt
        .find(&pane_key(0, "find-replace-all"))
        .expect("replace all");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert_eq!(body(&rt), "fox dog fox bird fox\n");
    assert!(shows(&rt, "No matches"));

    rt.frame(0.31);
    assert_eq!(vault.read("Note.md"), "fox dog fox bird fox\n");

    plain(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some(&pane_key(0, "editor")[..]));
    shortcut(&mut rt, 'z');
    assert_eq!(
        body(&rt),
        "fox dog cat bird cat\n",
        "replace all is one step"
    );
    shortcut(&mut rt, 'z');
    assert_eq!(body(&rt), "cat dog cat bird cat\n");
}

#[test]
fn find_from_the_reading_view_opens_the_editor_and_empty_tabs_do_nothing() {
    let vault = Vault::new(&[("Note.md", "word\n"), ("Empty.md", "")]);
    let mut rt = open(&vault, "Note.md");
    rt.state.set_editor_mode(0, editor_view::Mode::Reading);
    rt.frame(0.0);
    shortcut(&mut rt, 'f');
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Live);
    assert!(rt.find(&pane_key(0, "find-bar")).is_some());
    type_text(&mut rt, "word");
    assert_eq!(selection(&rt), (0, 4));
    plain(&mut rt, Key::Escape);

    shortcut(&mut rt, 't');
    shortcut(&mut rt, 'f');
    assert!(
        rt.find(&pane_key(0, "find-bar")).is_none(),
        "a new tab has no note"
    );

    rt.update(|state, _| {
        state.open_sync("Empty.md").expect("the empty note");
        state.sync_editors();
    });
    rt.frame(0.0);
    shortcut(&mut rt, 'f');
    type_text(&mut rt, "x");
    assert!(shows(&rt, "No matches"));
    plain(&mut rt, Key::Enter);
}

#[test]
fn new_tabs_open_in_the_view_the_settings_choose() {
    let vault = Vault::new(&[
        ("Note.md", "body\n"),
        ("Other.md", "other\n"),
        (".app/settings.toml", "[editor]\nview_mode = \"reading\"\n"),
    ]);
    let mut state = State::open(vec![vault.0.clone()], true);
    assert_eq!(
        state.settings.config.editor.view_mode,
        core_config::ViewMode::Reading
    );
    state.open_sync("Note.md").expect("the note opens");
    let mut rt = Runtime::new(state, view, (1000.0, 700.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Reading);
    assert!(rt.find(&pane_key(0, "editor")).is_none());

    shortcut(&mut rt, 't');
    rt.update(|state, _| state.open_sync("Other.md").expect("the other note"));
    rt.frame(0.0);
    assert_eq!(rt.state.panes[0].tabs.len(), 2);
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Reading);
    assert!(rt.find(&pane_key(0, "note-content")).is_some());
}

#[test]
fn new_tabs_stay_editable_by_default() {
    let vault = Vault::new(&[("Note.md", "body\n")]);
    let mut rt = open(&vault, "Note.md");
    shortcut(&mut rt, 't');
    rt.update(|state, _| {
        state.open_sync("Note.md").expect("the note opens");
        state.sync_editors();
    });
    rt.frame(0.0);
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Live);
    assert!(rt.find(&pane_key(0, "editor")).is_some());
}

/// The window point at the middle of byte `at` in the first pane's editor.
fn byte_point(rt: &Runtime<State>, at: usize) -> (f32, f32) {
    let key = pane_key(0, "editor");
    let line = rt.text_line(&key, at).expect("the line is laid out");
    let y = line.rect[1] + line.rect[3] / 2.0;
    let mut x = line.rect[0];
    while x < line.rect[0] + line.rect[2] {
        if rt
            .text_offset_at(&key, x, y)
            .is_some_and(|offset| offset > at)
        {
            return (x - 2.0, y);
        }
        x += 1.0;
    }
    panic!("byte {at} has no point")
}

#[test]
fn clicking_a_task_box_off_the_caret_line_ticks_it_and_keeps_the_caret() {
    let vault = Vault::new(&[("Tasks.md", "Intro\n\n- [ ] Write the draft\n")]);
    let mut rt = open(&vault, "Tasks.md");
    focus_editor_at(&mut rt, 0);
    let task = |rt: &Runtime<State>| {
        rt.state.panes[0].tabs[0]
            .editor
            .text
            .pills()
            .any(|(_, id)| id == "task:2")
    };
    assert!(
        task(&rt),
        "the task box draws as a checkbox off the caret's line"
    );
    let inner = body(&rt).find("[ ]").expect("the box") + 1;
    // The brackets take no room, so the chip sits just after the list marker's space.
    let (x, y) = byte_point(&rt, inner - 2);
    let (x, y) = (x + 9.0, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(body(&rt).contains("- [x] Write the draft"), "{}", body(&rt));
    assert_eq!(selection(&rt), (0, 0), "the caret stays where it was");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(
        body(&rt).contains("- [ ] Write the draft"),
        "a second click clears it"
    );

    // On the caret's line the box is source again, so it can be edited as text.
    rt.update(|state, _| state.panes[0].tabs[0].editor.text.set_caret(inner));
    rt.frame(0.0);
    assert!(!task(&rt));
}

#[test]
fn an_open_fold_chevron_shows_only_on_the_hovered_line() {
    let vault = Vault::new(&[("Fold.md", "# One\n\nbody\n\n# Two\n\ntext\n")]);
    let mut rt = open(&vault, "Fold.md");
    assert_eq!(rt.state.panes[0].tabs[0].editor.hover_line, None);
    let at = body(&rt).find("Two").expect("the heading");
    let (x, y) = byte_point(&rt, at + 1);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(rt.state.panes[0].tabs[0].editor.hover_line, Some(4));
}
