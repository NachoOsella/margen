//! Headless tests for Vim input: the editor, the reading view, the explorer, the status badge
//! and Settings → Vim. Every vault here is synthetic and lives in a temp folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit};

use crate::*;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A temp vault removed when the test ends.
struct Vault(PathBuf);

impl Vault {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "margen-vim-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("the vault");
        for (path, contents) in files {
            let target = dir.join(path);
            std::fs::create_dir_all(target.parent().expect("a parent")).expect("the folder");
            std::fs::write(target, contents).expect("the note");
        }
        Self(dir)
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

/// `Note.md` open in Live Preview.
fn live(vault: &Vault, source: &str) -> Runtime<State> {
    std::fs::write(vault.0.join("Note.md"), source).expect("the note");
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Note.md").expect("the note opens");
    state.sync_editors();
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            tab.editor.mode = editor_view::Mode::Live;
        }
    }
    runtime(state, (900.0, 700.0))
}

fn focus(rt: &mut Runtime<State>, key: &str) {
    let key = key.to_owned();
    rt.update(move |_, tx| tx.focus(key, true));
    rt.frame(0.0);
}

fn key(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.0);
}

fn keys(rt: &mut Runtime<State>, text: &str) {
    for character in text.chars() {
        key(rt, Key::Text(character.to_string()));
    }
}

fn ctrl(rt: &mut Runtime<State>, character: char) {
    rt.key(KeyEvent {
        key: Key::Command(character),
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

/// Presses a control from the keyboard, as a settings page below the fold is reached.
fn activate(rt: &mut Runtime<State>, target: &str) {
    focus(rt, target);
    assert_eq!(
        rt.presented_focus_key(),
        Some(target),
        "{target} takes focus"
    );
    key(rt, Key::Text(" ".into()));
}

fn body(rt: &Runtime<State>) -> String {
    rt.state.panes[0].tabs[0].editor.body().to_owned()
}

fn caret(rt: &Runtime<State>) -> usize {
    rt.state.panes[0].tabs[0].editor.text.focus
}

fn set_caret(rt: &mut Runtime<State>, at: usize) {
    rt.state.panes[0].tabs[0].editor.text.set_caret(at);
}

/// The status badge's accessible name, when it shows.
fn badge(rt: &Runtime<State>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("status-vim"))
        .and_then(|element| element.label)
}

fn toggle_vim(rt: &mut Runtime<State>) {
    rt.update(|state, tx| commands::run(state, core_config::commands::TOGGLE_VIM, tx));
    rt.frame(0.0);
}

/// Runs frames until layout queries asked from a handler have answered.
fn settle(rt: &mut Runtime<State>) {
    for _ in 0..4 {
        rt.frame(0.0);
    }
}

fn scroll(rt: &Runtime<State>) -> f32 {
    *rt.state.panes[0].scroll_live.lock().expect("the scroll")
}

#[test]
fn vim_is_off_by_default_and_keys_type_text() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "Hello\n");
    assert!(!rt.state.settings.config.vim.enabled);
    focus(&mut rt, &pane_key(0, "editor"));
    set_caret(&mut rt, 5);
    keys(&mut rt, "jkd");
    assert_eq!(body(&rt), "Hellojkd\n");
    assert!(badge(&rt).is_none(), "no badge while Vim is off");
}

#[test]
fn the_toggle_turns_on_normal_mode_and_the_editor_edits_modally() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "one\ntwo\nthree\n");
    focus(&mut rt, &pane_key(0, "editor"));
    toggle_vim(&mut rt);
    assert!(rt.state.settings.config.vim.enabled);
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    set_caret(&mut rt, 0);
    keys(&mut rt, "j");
    assert_eq!(
        body(&rt),
        "one\ntwo\nthree\n",
        "Normal mode moves, it does not type"
    );
    assert_eq!(caret(&rt), 4, "j moves to the next line");
    keys(&mut rt, "k");
    assert_eq!(caret(&rt), 0);

    keys(&mut rt, "i");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: INSERT"));
    keys(&mut rt, "X");
    assert_eq!(body(&rt), "Xone\ntwo\nthree\n");
    key(&mut rt, Key::Escape);
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    keys(&mut rt, "dd");
    assert_eq!(body(&rt), "two\nthree\n");
    assert!(
        rt.state.panes[0].tabs[0].editor.dirty,
        "an edit marks the note dirty"
    );
    keys(&mut rt, "u");
    assert_eq!(body(&rt), "Xone\ntwo\nthree\n", "u reverts dd as one step");

    set_caret(&mut rt, 0);
    keys(&mut rt, "v");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: VISUAL"));
    keys(&mut rt, "ld");
    assert_eq!(
        body(&rt),
        "ne\ntwo\nthree\n",
        "v, l, d deletes the two characters"
    );
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    // A pending operator shows in the badge.
    keys(&mut rt, "2d");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL · 2d"));
    key(&mut rt, Key::Escape);
    assert_eq!(body(&rt), "ne\ntwo\nthree\n");

    // Toggling again leaves the editor modeless.
    toggle_vim(&mut rt);
    assert!(badge(&rt).is_none());
    set_caret(&mut rt, 0);
    keys(&mut rt, "j");
    assert_eq!(body(&rt), "jne\ntwo\nthree\n");
}

#[test]
fn an_escape_sequence_leaves_insert_mode_and_flushes_on_timeout() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "ab\n");
    rt.state.settings.config.vim.enabled = true;
    rt.state.settings.config.vim.escape_sequence = "jk".into();
    focus(&mut rt, &pane_key(0, "editor"));
    set_caret(&mut rt, 2);
    keys(&mut rt, "a");
    keys(&mut rt, "cd");
    keys(&mut rt, "jk");
    assert_eq!(body(&rt), "abcd\n", "jk is not typed");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    // A lone `j` waits for the timeout, then types.
    keys(&mut rt, "a");
    keys(&mut rt, "j");
    assert_eq!(body(&rt), "abcd\n");
    rt.frame(1.0);
    rt.frame(1.0);
    assert_eq!(body(&rt), "abcdj\n");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: INSERT"));
}

#[test]
fn insert_mode_keeps_markdown_enter_and_typing_undoes_as_one_step() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "- item\n");
    rt.state.settings.config.vim.enabled = true;
    focus(&mut rt, &pane_key(0, "editor"));
    set_caret(&mut rt, 0);
    keys(&mut rt, "A");
    key(&mut rt, Key::Enter);
    keys(&mut rt, "next");
    assert_eq!(
        body(&rt),
        "- item\n- next\n",
        "Enter continues the list in Insert mode"
    );
    key(&mut rt, Key::Escape);
    keys(&mut rt, "u");
    assert_ne!(body(&rt), "- item\n- next\n", "u undoes the typing");
}

#[test]
fn reading_mode_motions_scroll_jump_and_enter_the_editor() {
    let long: String = (0..200)
        .map(|index| format!("Paragraph {index} of a long note.\n\n"))
        .collect();
    let source = format!("# Top\n\n{long}## Middle\n\n{long}## End\n");
    let vault = Vault::new(&[("Long.md", &source)]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Long.md").expect("the note opens");
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            tab.editor.mode = editor_view::Mode::Reading;
        }
    }
    state.settings.config.vim.enabled = true;
    let mut rt = runtime(state, (900.0, 600.0));
    focus(&mut rt, &pane_viewport(0));
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: READ"));

    keys(&mut rt, "j");
    rt.frame(0.0);
    let after_j = scroll(&rt);
    assert!(after_j > 0.0, "j scrolls down");
    keys(&mut rt, "k");
    rt.frame(0.0);
    assert!(scroll(&rt) < after_j, "k scrolls up");

    keys(&mut rt, "G");
    rt.frame(0.0);
    let bottom = scroll(&rt);
    assert!(bottom > after_j * 10.0, "G goes to the bottom");
    keys(&mut rt, "g");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: READ · g"));
    keys(&mut rt, "g");
    rt.frame(0.0);
    assert_eq!(scroll(&rt), 0.0, "gg goes to the top");

    // `<C-d>` is Vim's here, not the shell's shortcut.
    ctrl(&mut rt, 'd');
    rt.frame(0.0);
    assert!(scroll(&rt) > 0.0, "Ctrl+D scrolls half a page");

    // A custom mapping overrides the default.
    rt.state
        .settings
        .config
        .vim
        .reading
        .insert("J".into(), "scroll_bottom".into());
    keys(&mut rt, "gg");
    rt.frame(0.0);
    keys(&mut rt, "J");
    rt.frame(0.0);
    assert!(scroll(&rt) >= bottom - 1.0, "J is mapped to scroll_bottom");

    keys(&mut rt, "i");
    rt.frame(0.0);
    assert_eq!(
        rt.state.panes[0].tabs[0].editor.mode,
        editor_view::Mode::Live
    );
    assert_eq!(rt.presented_focus_key(), Some(&pane_key(0, "editor")[..]));
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: INSERT"));
}

#[test]
fn reading_motions_stay_off_when_their_switch_is() {
    let vault = Vault::new(&[("Note.md", "# Title\n\nBody\n")]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Note.md").expect("the note opens");
    state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
    state.settings.config.vim.enabled = true;
    state.settings.config.vim.reading_motions = false;
    let mut rt = runtime(state, (900.0, 600.0));
    focus(&mut rt, &pane_viewport(0));
    keys(&mut rt, "i");
    assert_eq!(
        rt.state.panes[0].tabs[0].editor.mode,
        editor_view::Mode::Reading
    );
}

#[test]
fn explorer_motions_move_expand_collapse_and_open() {
    let vault = Vault::new(&[
        ("Alpha/One.md", "# One\n"),
        ("Alpha/Two.md", "# Two\n"),
        ("Beta.md", "# Beta\n"),
        ("Gamma.md", "# Gamma\n"),
    ]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.settings.config.vim.enabled = true;
    let mut rt = runtime(state, (1200.0, 800.0));
    let rows = |rt: &Runtime<State>| -> Vec<String> {
        crate::sidebar::visible_entries(&rt.state)
            .into_iter()
            .map(|(path, _)| path)
            .collect()
    };
    let first = rows(&rt)[0].clone();
    assert_eq!(first, "Alpha");
    focus(&mut rt, "tree:Alpha");
    assert_eq!(rt.presented_focus_key(), Some("tree:Alpha"));

    if rt.state.expanded.contains("Alpha") {
        keys(&mut rt, "h");
    }
    assert!(
        !rt.state.expanded.contains("Alpha"),
        "h collapses an open folder"
    );
    keys(&mut rt, "l");
    assert!(rt.state.expanded.contains("Alpha"), "l expands a folder");
    assert_eq!(rt.presented_focus_key(), Some("tree:Alpha"));
    keys(&mut rt, "l");
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:Alpha/One.md"),
        "l on an open folder enters it"
    );
    keys(&mut rt, "j");
    assert_eq!(rt.presented_focus_key(), Some("tree:Alpha/Two.md"));
    keys(&mut rt, "k");
    assert_eq!(rt.presented_focus_key(), Some("tree:Alpha/One.md"));
    keys(&mut rt, "h");
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:Alpha"),
        "h goes to the parent"
    );
    keys(&mut rt, "h");
    assert!(
        !rt.state.expanded.contains("Alpha"),
        "h collapses the folder"
    );

    keys(&mut rt, "G");
    let last = rows(&rt).last().cloned().expect("a row");
    assert_eq!(rt.presented_focus_key(), Some(&format!("tree:{last}")[..]));
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NAV"));
    keys(&mut rt, "gg");
    assert_eq!(rt.presented_focus_key(), Some("tree:Alpha"));

    // Arrows keep working with Vim on.
    key(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("tree:Beta.md"));
    keys(&mut rt, "o");
    rt.frame(0.0);
    assert_eq!(
        rt.state.active_note().map(|note| note.path.as_str()),
        Some("Beta.md")
    );

    focus(&mut rt, "tree:Gamma.md");
    key(&mut rt, Key::Escape);
    rt.frame(0.0);
    let focused = rt.presented_focus_key().map(str::to_owned);
    assert!(
        focused.as_deref() == Some(&pane_key(0, "editor")[..])
            || focused.as_deref() == Some(&pane_viewport(0)[..]),
        "Esc returns to the note, focus is {focused:?}"
    );
}

#[test]
fn the_badge_opens_settings_on_the_vim_page() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "text\n");
    rt.state.settings.config.vim.enabled = true;
    rt.frame(0.0);
    click(&mut rt, "status-vim");
    assert!(rt.state.settings.open);
    assert_eq!(rt.state.settings.page, settings::Page::Vim);

    rt.state.settings.config.vim.show_mode_indicator = false;
    rt.update(|state, tx| state.close_settings(tx));
    rt.frame(0.0);
    assert!(badge(&rt).is_none(), "the indicator can be hidden");
}

#[test]
fn the_vim_settings_page_toggles_maps_and_searches() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "text\n");
    rt.update(|state, tx| {
        state.open_settings(tx);
        state.select_page(settings::Page::Vim, tx);
    });
    rt.frame(0.0);
    assert!(rt.find("settings:vim").is_some(), "the page renders");

    activate(&mut rt, "settings:toggle:vim-enabled");
    assert!(rt.state.settings.config.vim.enabled);
    activate(&mut rt, "settings:toggle:vim-reading-motions");
    assert!(!rt.state.settings.config.vim.reading_motions);

    // Add a Normal-mode mapping, then remove it.
    rt.state.settings.vim.keys = TextEdit::new("H");
    rt.state.settings.vim.target = TextEdit::new("^");
    rt.frame(0.0);
    activate(&mut rt, "settings:vim-keymap:add");
    assert_eq!(
        rt.state
            .settings
            .config
            .vim
            .normal
            .get("H")
            .map(String::as_str),
        Some("^")
    );
    assert!(rt.find("settings:vim-keymap:row:0").is_some());
    activate(&mut rt, "settings:vim-keymap:remove:0");
    assert!(rt.state.settings.config.vim.normal.is_empty());

    // Notation is checked before it is saved.
    rt.state.settings.vim.keys = TextEdit::new("<Bogus>");
    rt.frame(0.0);
    activate(&mut rt, "settings:vim-keymap:add");
    assert!(rt.state.settings.config.vim.normal.is_empty());
    assert!(rt.find("settings:vim-keymap:error").is_some());

    // A reader mapping targets an action id, which the reference can fill in.
    activate(&mut rt, "settings:vim-keymap:context:reading");
    assert!(rt.find("settings:vim-action:scroll_bottom").is_some());
    activate(&mut rt, "settings:vim-action:scroll_bottom");
    rt.state.settings.vim.keys = TextEdit::new("J");
    rt.frame(0.0);
    activate(&mut rt, "settings:vim-keymap:add");
    assert_eq!(
        rt.state
            .settings
            .config
            .vim
            .reading
            .get("J")
            .map(String::as_str),
        Some("scroll_bottom")
    );
    rt.state.settings.vim.keys = TextEdit::new("K");
    rt.state.settings.vim.target = TextEdit::new("not_an_action");
    rt.frame(0.0);
    activate(&mut rt, "settings:vim-keymap:add");
    assert!(!rt.state.settings.config.vim.reading.contains_key("K"));

    // The escape sequence is validated as the file reads it.
    rt.state.settings.vim.escape = TextEdit::new("j k");
    rt.update(|_, tx| tx.focus("settings:text:vim-escape-sequence", true));
    rt.frame(0.0);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.config.vim.escape_sequence, "");
    assert!(rt.state.settings.vim.escape_invalid);
    rt.state.settings.vim.escape = TextEdit::new("jk");
    rt.frame(0.0);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.settings.config.vim.escape_sequence, "jk");

    // Search finds the page in both languages.
    rt.update(|state, _| state.settings.search = TextEdit::new("vim"));
    rt.frame(0.0);
    assert!(rt.find("settings:search:toggle:vim-enabled").is_some());
    rt.update(|state, _| {
        state.settings.config.general.language = core_config::Language::Es;
        state.settings.search = TextEdit::new("navegación");
    });
    rt.frame(0.0);
    assert!(
        rt.find("settings:search:toggle:vim-navigation-motions")
            .is_some()
    );
    rt.update(|state, _| state.settings.config.general.language = core_config::Language::En);
    rt.frame(0.0);
}

#[test]
fn the_toggle_is_a_command_with_a_bindable_hotkey() {
    let vault = Vault::new(&[]);
    let rt = live(&vault, "text\n");
    assert!(
        rt.state
            .commands
            .iter()
            .any(|command| command.id == core_config::commands::TOGGLE_VIM)
    );
    assert!(
        settings::commands()
            .iter()
            .any(|command| command.id == core_config::commands::TOGGLE_VIM)
    );
}

fn chord(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

/// `Note.md` in Live Preview with Vim on, the editor focused, in Normal mode.
fn normal(vault: &Vault, source: &str) -> Runtime<State> {
    let mut rt = live(vault, source);
    rt.state.settings.config.vim.enabled = true;
    focus(&mut rt, &pane_key(0, "editor"));
    rt
}

#[test]
fn vim_normal_mode_swallows_paste_cut_and_word_deletes() {
    let vault = Vault::new(&[]);
    let mut rt = normal(&vault, "one two\n");
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    clipboard.set_text("PASTED");
    set_caret(&mut rt, 3);
    let primary = Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    };
    chord(&mut rt, Key::Command('v'), primary);
    rt.frame(0.0);
    assert_eq!(
        body(&rt),
        "one two\n",
        "Ctrl+V does not paste in Normal mode"
    );
    // Select a word as Visual mode would leave it, then try to cut it.
    rt.state.panes[0].tabs[0].editor.text.set_selection(0, 3);
    chord(&mut rt, Key::Command('x'), primary);
    rt.frame(0.0);
    assert_eq!(body(&rt), "one two\n", "Ctrl+X does not cut in Normal mode");
    set_caret(&mut rt, 7);
    let ctrl_only = Mods {
        ctrl: true,
        ..Mods::default()
    };
    chord(&mut rt, Key::Backspace, ctrl_only);
    chord(&mut rt, Key::Delete, ctrl_only);
    chord(
        &mut rt,
        Key::Insert,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    rt.frame(0.0);
    assert_eq!(
        body(&rt),
        "one two\n",
        "word deletes and Shift+Insert do nothing"
    );
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));
}

#[test]
fn vim_backward_search_flips_n_and_shift_n() {
    let vault = Vault::new(&[]);
    let mut rt = normal(&vault, "foo a\nfoo b\nfoo c\nfoo d\n");
    // `#` on the third `foo` searches backward: the second.
    set_caret(&mut rt, 12);
    keys(&mut rt, "#");
    assert_eq!(caret(&rt), 6, "# goes to the previous match");
    keys(&mut rt, "n");
    assert_eq!(caret(&rt), 0, "n keeps going backward after #");
    keys(&mut rt, "N");
    assert_eq!(caret(&rt), 6, "N goes forward after #");
    // `*` turns it around.
    keys(&mut rt, "*");
    assert_eq!(caret(&rt), 12, "* goes to the next match");
    keys(&mut rt, "n");
    assert_eq!(caret(&rt), 18, "n goes forward after *");
    keys(&mut rt, "N");
    assert_eq!(caret(&rt), 12, "N goes backward after *");
    // `?` sets the direction for the query typed in Find.
    keys(&mut rt, "?");
    assert!(rt.state.vim.search_backward);
    rt.update(|state, tx| state.close_find(tx));
    rt.frame(0.0);
    focus(&mut rt, &pane_key(0, "editor"));
    set_caret(&mut rt, 12);
    keys(&mut rt, "n");
    assert_eq!(caret(&rt), 6, "n searches backward after ?");
}

#[test]
fn vim_half_page_in_visual_mode_extends_the_selection() {
    let source: String = (0..80).map(|index| format!("line {index:02}\n")).collect();
    let vault = Vault::new(&[]);
    let mut rt = normal(&vault, &source);
    set_caret(&mut rt, 0);
    keys(&mut rt, "v");
    ctrl(&mut rt, 'd');
    // The caret lands where the layout says half a page down: the field's line, then the
    // offset under it, answer over the next frames.
    settle(&mut rt);
    assert_eq!(
        badge(&rt).as_deref(),
        Some("Vim mode: VISUAL"),
        "still Visual"
    );
    let field = &rt.state.panes[0].tabs[0].editor.text;
    let (start, end) = (field.anchor.min(field.focus), field.anchor.max(field.focus));
    assert_eq!(start, 0);
    assert!(
        end > 8 * 3,
        "<C-d> grows the selection by lines, it is {end}"
    );
    keys(&mut rt, "d");
    assert_eq!(body(&rt), source[end..], "d deletes the grown selection");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));
}

#[test]
fn vim_reading_g_then_brackets_lands_on_the_last_heading() {
    let long: String = (0..200)
        .map(|index| format!("Paragraph {index} of a long note.\n\n"))
        .collect();
    let source = format!("# Top\n\n{long}## Middle\n\n{long}## End\n\n{long}");
    let vault = Vault::new(&[("Long.md", &source)]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Long.md").expect("the note opens");
    state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
    state.settings.config.vim.enabled = true;
    let mut rt = runtime(state, (900.0, 600.0));
    focus(&mut rt, &pane_viewport(0));
    keys(&mut rt, "G");
    rt.frame(0.0);
    let bottom = scroll(&rt);
    keys(&mut rt, "[[");
    rt.frame(0.0);
    rt.frame(0.5);
    rt.frame(1.0);
    let landed = scroll(&rt);
    assert!(landed > 0.0, "[[ after G lands on a heading, not the top");
    assert!(landed < bottom, "[[ after G scrolls up to the last heading");
}

#[test]
fn vim_settings_enter_adds_a_mapping_and_normal_lists_editor_actions() {
    let vault = Vault::new(&[]);
    let mut rt = live(&vault, "text\n");
    rt.update(|state, tx| {
        state.open_settings(tx);
        state.select_page(settings::Page::Vim, tx);
    });
    rt.frame(0.0);
    assert!(
        rt.find("settings:vim-action:save").is_some(),
        "Normal mode lists the editor's named actions"
    );
    activate(&mut rt, "settings:vim-action:save");
    assert_eq!(rt.state.settings.vim.target.text, "save");
    rt.state.settings.vim.keys = TextEdit::new("<C-s>");
    rt.frame(0.0);
    focus(&mut rt, "settings:text:vim-keymap-target");
    key(&mut rt, Key::Enter);
    assert_eq!(
        rt.state
            .settings
            .config
            .vim
            .normal
            .get("<C-s>")
            .map(String::as_str),
        Some("save"),
        "Return in the target field adds the mapping"
    );
    assert!(rt.state.settings.vim.keys.text.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Focus routing, passive Insert mode, the cursor and navigation

/// Vim on, `[editor] view_mode = "live"`, `open` loaded in the first tab in Live Preview.
fn vim_live(vault: &Vault, open: &str) -> Runtime<State> {
    let mut state = State::open(vec![vault.0.clone()], true);
    state.settings.config.editor.view_mode = core_config::ViewMode::Live;
    state.settings.config.vim.enabled = true;
    state.open_sync(open).expect("the note opens");
    state.sync_editors();
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            tab.editor.mode = editor_view::Mode::Live;
        }
    }
    runtime(state, (1100.0, 700.0))
}

fn primary(rt: &mut Runtime<State>, character: char) {
    chord(
        rt,
        Key::Command(character),
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    );
}

fn active_tab(rt: &Runtime<State>) -> &Tab {
    rt.state.panes[rt.state.active_pane].active_tab()
}

fn active_caret(rt: &Runtime<State>) -> usize {
    active_tab(rt).editor.text.focus
}

fn active_body(rt: &Runtime<State>) -> String {
    active_tab(rt).editor.body().to_owned()
}

fn focused(rt: &Runtime<State>) -> Option<String> {
    rt.presented_focus_key().map(str::to_owned)
}

#[test]
fn vim_keys_work_before_the_editor_is_ever_clicked() {
    let vault = Vault::new(&[("A.md", "one\ntwo\nthree\n")]);
    let mut rt = vim_live(&vault, "A.md");
    let editor = pane_key(0, "editor");

    // The note's viewport has focus, as after opening it: `j` moves the caret at once.
    focus(&mut rt, &pane_viewport(0));
    set_caret(&mut rt, 0);
    keys(&mut rt, "j");
    assert_eq!(caret(&rt), 4, "the first j moves the caret");
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));

    // Nothing focused at all: `dd`, then `i` and typing.
    rt.update(|_, tx| tx.blur());
    rt.frame(0.0);
    assert_eq!(focused(&rt), None);
    keys(&mut rt, "dd");
    assert_eq!(body(&rt), "one\nthree\n", "dd deletes the line");
    rt.update(|_, tx| tx.blur());
    rt.frame(0.0);
    keys(&mut rt, "i");
    keys(&mut rt, "X");
    assert_eq!(body(&rt), "one\nXthree\n", "i then X types");
    key(&mut rt, Key::Escape);
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    // `<C-w>h` goes to the explorer instead of falling through to Ctrl+W, Close tab.
    rt.update(|_, tx| tx.focus(pane_viewport(0), true));
    rt.frame(0.0);
    primary(&mut rt, 'w');
    keys(&mut rt, "h");
    settle(&mut rt);
    assert_eq!(rt.state.panes[0].tabs.len(), 1, "the tab stays open");
    assert!(rt.state.active_note().is_some(), "the note stays open");
    assert_eq!(focused(&rt).as_deref(), Some("tree:A.md"));
}

#[test]
fn tabs_history_and_view_toggles_keep_vim_in_the_editor() {
    let vault = Vault::new(&[
        ("A.md", "alpha\nbeta\n"),
        ("B.md", "gamma\ndelta\n"),
        ("C.md", "first\nsecond\n"),
    ]);
    let mut rt = vim_live(&vault, "A.md");
    let editor = pane_key(0, "editor");
    rt.update(|state, tx| state.open_path("B.md", true, tx));
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("B.md"));
    assert_eq!(
        focused(&rt).as_deref(),
        Some(&editor[..]),
        "a new tab takes the editor"
    );
    keys(&mut rt, "j");
    assert_eq!(active_caret(&rt), "gamma\n".len());

    // `gT` and `gt` switch tabs and the next key still drives the editor.
    keys(&mut rt, "gT");
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("A.md"));
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));
    keys(&mut rt, "j");
    assert_eq!(active_caret(&rt), "alpha\n".len(), "j after gT moves in A");
    keys(&mut rt, "gt");
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("B.md"));

    // Clicking a tab keeps Vim live too.
    let first = rt.state.panes[0].tabs[0].id;
    click(&mut rt, &format!("pane:0:tab:{first}"));
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("A.md"));
    keys(&mut rt, "k");
    assert_eq!(active_caret(&rt), 0, "k after a tab click moves in A");
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));

    // Going back with `<C-o>` lands in the editor.
    rt.update(|state, tx| state.open_path("C.md", false, tx));
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("C.md"));
    primary(&mut rt, 'o');
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("A.md"), "<C-o> goes back");
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));
    keys(&mut rt, "j");
    assert_eq!(active_caret(&rt), "alpha\n".len());

    // Mod+E to Reading and back: the reader scrolls, then the editor has the keyboard again.
    primary(&mut rt, 'e');
    settle(&mut rt);
    assert_eq!(active_tab(&rt).editor.mode, editor_view::Mode::Reading);
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: READ"));
    primary(&mut rt, 'e');
    settle(&mut rt);
    assert_eq!(active_tab(&rt).editor.mode, editor_view::Mode::Live);
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));
    keys(&mut rt, "k");
    assert_eq!(active_caret(&rt), 0, "k after Mod+E moves the caret");
    assert_eq!(active_body(&rt), "alpha\nbeta\n");
}

#[test]
fn insert_mode_typing_is_native_so_wikilink_completion_opens() {
    let vault = Vault::new(&[("Other note.md", "# Other\n")]);
    let mut rt = normal(&vault, "text\n");
    keys(&mut rt, "A");
    keys(&mut rt, " [[");
    assert_eq!(body(&rt), "text [[\n");
    assert!(
        rt.find("link-complete").is_some(),
        "typing [[ in Insert mode opens the link popup"
    );
    keys(&mut rt, "Oth");
    assert_eq!(body(&rt), "text [[Oth\n");
    assert!(rt.find("link-complete").is_some());
    key(&mut rt, Key::Escape);
    key(&mut rt, Key::Escape);
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));
    // Dot repeats the typed insertion.
    set_caret(&mut rt, 0);
    keys(&mut rt, "ihi");
    key(&mut rt, Key::Escape);
    keys(&mut rt, "0.");
    assert!(body(&rt).starts_with("hihitext"), "{:?}", body(&rt));
}

#[test]
fn normal_mode_draws_a_block_and_hides_the_bar() {
    let vault = Vault::new(&[]);
    let mut rt = normal(&vault, "word\n\nmore\n");
    set_caret(&mut rt, 0);
    rt.frame(0.0);
    let theme = crate::theme::Theme::from_config(&rt.state.settings.config, false);
    let tab = &rt.state.panes[0].tabs[0];
    let (caret_color, block) = crate::vim::cursor_look(&rt.state, tab, &theme);
    assert_eq!(
        caret_color,
        rune::Color::TRANSPARENT,
        "Normal hides the bar"
    );
    let block = block.expect("a block over the character");
    assert_eq!((block.start, block.end), (0, 1));

    // On the empty line there is no character: the bar shows in the accent.
    set_caret(&mut rt, "word\n".len());
    let tab = &rt.state.panes[0].tabs[0];
    let (caret_color, block) = crate::vim::cursor_look(&rt.state, tab, &theme);
    assert!(block.is_none());
    assert_eq!(caret_color, theme.accent);

    keys(&mut rt, "i");
    let tab = &rt.state.panes[0].tabs[0];
    let (caret_color, block) = crate::vim::cursor_look(&rt.state, tab, &theme);
    assert!(block.is_none(), "Insert draws no block");
    assert_eq!(caret_color, theme.accent, "Insert shows the bar");
}

#[test]
fn a_mouse_drag_in_normal_mode_enters_visual_and_a_click_settles_on_a_character() {
    let vault = Vault::new(&[]);
    let line = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
    let mut rt = normal(&vault, &format!("{line}\n"));
    let editor = pane_key(0, "editor");
    let [x, y, _, height] = rt.text_line(&editor, 0).expect("the first line").rect;
    let y = y + height / 2.0;
    rt.pointer_down(x + 4.0, y);
    rt.frame(0.0);
    rt.pointer_move(x + 40.0, y);
    rt.frame(0.0);
    rt.pointer_move(x + 90.0, y);
    rt.frame(0.0);
    rt.pointer_up(x + 90.0, y);
    rt.frame(0.0);
    let field = &rt.state.panes[0].tabs[0].editor.text;
    assert_ne!(field.anchor, field.focus, "the drag selected text");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: VISUAL"));
    let selected = field.anchor.max(field.focus) - field.anchor.min(field.focus);
    keys(&mut rt, "d");
    assert_eq!(
        body(&rt).len(),
        line.len() + 1 - selected,
        "d deletes the drag"
    );
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: NORMAL"));

    // A click past the line's end puts the block on the last character.
    let [x, y, w, height] = rt.text_line(&editor, 0).expect("the first line").rect;
    let y = y + height / 2.0;
    rt.pointer_down(x + w - 2.0, y);
    rt.pointer_up(x + w - 2.0, y);
    rt.frame(0.0);
    let text = body(&rt);
    let end = text.find('\n').unwrap_or(text.len());
    assert_eq!(caret(&rt), end - 1, "the caret sits on the last character");

    // Undo restores the text with a collapsed caret on a character.
    keys(&mut rt, "u");
    let field = &rt.state.panes[0].tabs[0].editor.text;
    assert_eq!(field.anchor, field.focus);
    assert!(field.focus < line.len());
}

#[test]
fn a_large_explorer_jumps_to_unmounted_rows_and_previews_without_leaving() {
    let files: Vec<(String, String)> = (0..80)
        .map(|index| (format!("Note {index:03}.md"), format!("# Note {index}\n")))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect();
    let vault = Vault::new(&files);
    let mut rt = vim_live(&vault, "Note 000.md");
    assert!(
        rt.find("tree:Note 079.md").is_none(),
        "the last row is not built yet"
    );
    focus(&mut rt, "tree:Note 000.md");
    keys(&mut rt, "G");
    settle(&mut rt);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("tree:Note 079.md"),
        "G reaches the last row"
    );
    keys(&mut rt, "gg");
    settle(&mut rt);
    assert_eq!(
        focused(&rt).as_deref(),
        Some("tree:Note 000.md"),
        "gg the first"
    );
    ctrl(&mut rt, 'd');
    settle(&mut rt);
    let after = focused(&rt).expect("a row");
    assert!(after.starts_with("tree:Note 0") && after != "tree:Note 000.md");

    // Space previews the note and keeps the keyboard on the row.
    keys(&mut rt, "gg");
    settle(&mut rt);
    keys(&mut rt, "jj");
    settle(&mut rt);
    keys(&mut rt, " ");
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("Note 002.md"));
    assert_eq!(focused(&rt).as_deref(), Some("tree:Note 002.md"));
    keys(&mut rt, "j ");
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("Note 003.md"));

    // `<C-w>w` goes back to the note, in its editor.
    ctrl(&mut rt, 'w');
    keys(&mut rt, "w");
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some(&pane_key(0, "editor")[..]));

    // Enter opens the note and moves into it.
    focus(&mut rt, "tree:Note 005.md");
    key(&mut rt, Key::Enter);
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("Note 005.md"));
    assert_eq!(focused(&rt).as_deref(), Some(&pane_key(0, "editor")[..]));

    // `j` on the explorer's frame lands on a row.
    focus(&mut rt, "sidebar-files");
    keys(&mut rt, "j");
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some("tree:Note 005.md"));
}

#[test]
fn reading_j_presses_add_up_and_escape_clears_a_selection() {
    let long: String = (0..200)
        .map(|index| format!("Paragraph {index} of a long note.\n\n"))
        .collect();
    let vault = Vault::new(&[("Long.md", &long)]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Long.md").expect("the note opens");
    state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
    state.settings.config.vim.enabled = true;
    let mut rt = runtime(state, (900.0, 600.0));
    focus(&mut rt, &pane_viewport(0));
    keys(&mut rt, "j");
    rt.frame(0.0);
    let one = scroll(&rt);
    assert!(one > 0.0);
    keys(&mut rt, "gg");
    rt.frame(0.0);
    assert_eq!(scroll(&rt), 0.0);
    // Three presses before any frame reports the new offset.
    for _ in 0..3 {
        rt.key(KeyEvent::from(Key::Text("j".into())));
    }
    rt.frame(0.0);
    rt.frame(0.0);
    let three = scroll(&rt);
    assert!(
        (three - one * 3.0).abs() < 1.0,
        "three j presses travel three steps: {three} vs {one}"
    );

    rt.update(|_, tx| tx.select_all_text(pane_viewport(0)));
    rt.frame(0.0);
    assert!(rt.text_selection().is_some(), "the note has a selection");
    key(&mut rt, Key::Escape);
    rt.frame(0.0);
    assert!(rt.text_selection().is_none(), "Esc clears it");
    assert_eq!(
        rt.state.panes[0].tabs[0].editor.mode,
        editor_view::Mode::Reading
    );
}

#[test]
fn reading_brackets_follow_a_manual_scroll() {
    let long: String = (0..120)
        .map(|index| format!("Paragraph {index} of a long note.\n\n"))
        .collect();
    let source = format!("# One\n\n{long}## Two\n\n{long}## Three\n\n{long}");
    let vault = Vault::new(&[("Long.md", &source)]);
    let mut state = State::open(vec![vault.0.clone()], true);
    state.open_sync("Long.md").expect("the note opens");
    state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
    state.settings.config.vim.enabled = true;
    let mut rt = runtime(state, (900.0, 600.0));
    focus(&mut rt, &pane_viewport(0));
    keys(&mut rt, "]]");
    settle(&mut rt);
    let two = scroll(&rt);
    assert!(two > 0.0, "]] lands on Two");
    keys(&mut rt, "]]");
    settle(&mut rt);
    let three = scroll(&rt);
    assert!(three > two, "]] again lands on Three");
    // Scroll by hand back between One and Two, then `]]` goes to Two, not past Three.
    rt.update(move |_, tx| tx.scroll_to_y(pane_viewport(0), two / 2.0));
    settle(&mut rt);
    keys(&mut rt, "]]");
    settle(&mut rt);
    assert!((scroll(&rt) - two).abs() < 2.0, "]] after a manual scroll");
    keys(&mut rt, "[[");
    settle(&mut rt);
    assert_eq!(
        scroll(&rt),
        0.0,
        "[[ before the first heading goes to the top"
    );
}

#[test]
fn the_switcher_and_palette_move_with_ctrl_j_k_n_p() {
    let vault = Vault::new(&[("A.md", "a\n"), ("B.md", "b\n"), ("C.md", "c\n")]);
    let mut rt = vim_live(&vault, "A.md");
    for command in [
        core_config::commands::QUICK_SWITCHER,
        core_config::commands::COMMAND_PALETTE,
    ] {
        rt.update(move |state, tx| commands::run(state, command, tx));
        rt.frame(0.0);
        assert!(rt.state.palette.is_open());
        let start = rt.state.palette.selected;
        primary(&mut rt, 'j');
        assert_eq!(rt.state.palette.selected, start + 1, "Ctrl+J moves down");
        primary(&mut rt, 'n');
        assert_eq!(rt.state.palette.selected, start + 2, "Ctrl+N moves down");
        primary(&mut rt, 'k');
        assert_eq!(rt.state.palette.selected, start + 1, "Ctrl+K moves up");
        primary(&mut rt, 'p');
        assert_eq!(rt.state.palette.selected, start, "Ctrl+P moves up");
        assert!(rt.state.palette.is_open(), "the chords do not run commands");
        key(&mut rt, Key::Escape);
        assert!(!rt.state.palette.is_open());
    }

    // Picking a note in the switcher with Vim on lands in its editor.
    rt.update(|state, tx| commands::run(state, core_config::commands::QUICK_SWITCHER, tx));
    rt.frame(0.0);
    keys(&mut rt, "C");
    assert!(!rt.state.palette.entries().is_empty(), "C matches C.md");
    key(&mut rt, Key::Enter);
    settle(&mut rt);
    assert_eq!(rt.state.active_path(), Some("C.md"));
    assert_eq!(focused(&rt).as_deref(), Some(&pane_key(0, "editor")[..]));
    keys(&mut rt, "j");
    assert_eq!(active_caret(&rt), 2, "j works right after the switcher");
}

#[test]
fn ctrl_d_moves_by_the_measured_viewport_and_g_skips_the_final_newline() {
    let source: String = (0..120).map(|index| format!("line {index:03}\n")).collect();
    let vault = Vault::new(&[]);
    let mut rt = normal(&vault, &source);
    set_caret(&mut rt, 0);
    ctrl(&mut rt, 'd');
    settle(&mut rt);
    let height = rt.state.panes[0].height;
    assert!(height > 100.0, "the pane's height is measured: {height}");
    let moved = caret(&rt) / "line 000\n".len();
    assert!(moved > 3, "half a page is several lines: {moved}");
    assert!(scroll(&rt) > 0.0, "the note scrolls with the caret");
    keys(&mut rt, "G");
    assert_eq!(
        &body(&rt)[caret(&rt)..],
        "line 119\n",
        "G is on the last line"
    );
}

#[test]
fn side_panel_lists_walk_with_j_k_and_hand_back_to_the_note() {
    let vault = Vault::new(&[
        ("A.md", "# One\n\ntext\n\n## Two\n\nmore\n\n## Three\n"),
        ("B.md", "# B\n"),
    ]);
    let mut rt = vim_live(&vault, "A.md");
    rt.state.right.open = true;
    rt.state.right.view = crate::rightpanel::View::Outline;
    rt.frame(0.0);
    let editor = pane_key(0, "editor");
    focus(&mut rt, &editor);

    // `<C-w>l` from the last pane enters the right sidebar.
    ctrl(&mut rt, 'w');
    keys(&mut rt, "l");
    settle(&mut rt);
    let first = focused(&rt).expect("a row");
    assert!(first.starts_with("right-outline:"), "{first}");
    keys(&mut rt, "j");
    let second = focused(&rt).expect("a row");
    assert!(
        second.starts_with("right-outline:") && second != first,
        "{second}"
    );
    keys(&mut rt, "G");
    let last = focused(&rt).expect("a row");
    keys(&mut rt, "k");
    assert_eq!(focused(&rt).as_deref(), Some(&second[..]));
    assert_ne!(last, second);
    keys(&mut rt, "gg");
    assert_eq!(focused(&rt).as_deref(), Some(&first[..]));
    key(&mut rt, Key::Escape);
    settle(&mut rt);
    assert_eq!(
        focused(&rt).as_deref(),
        Some(&editor[..]),
        "Esc returns to the note"
    );

    // Bookmarks walk the same way, and `<C-w>l` returns to the note.
    for path in ["A.md", "B.md"] {
        let item = crate::bookmarks::path_bookmark(path, false).expect("a bookmark");
        rt.state.bookmarks.add(item);
    }
    rt.state.sidebar_panel = crate::sidebar::Panel::Bookmarks;
    rt.frame(0.0);
    focus(&mut rt, "bookmarks:note:A.md");
    keys(&mut rt, "j");
    assert_eq!(focused(&rt).as_deref(), Some("bookmarks:note:B.md"));
    keys(&mut rt, "k");
    assert_eq!(focused(&rt).as_deref(), Some("bookmarks:note:A.md"));
    ctrl(&mut rt, 'w');
    keys(&mut rt, "l");
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some(&editor[..]));
}

/// Ctrl as a script or macOS reports it, and as Linux does: with `cmd` too, the same chord as
/// `Mod+H` (Find and replace).
const PANEL_MODS: [Mods; 2] = [
    Mods {
        ctrl: true,
        cmd: false,
        alt: false,
        shift: false,
        logo: false,
    },
    Mods {
        ctrl: true,
        cmd: true,
        alt: false,
        shift: false,
        logo: false,
    },
];

fn panel(rt: &mut Runtime<State>, character: char, mods: Mods) {
    chord(rt, Key::Command(character), mods);
    settle(rt);
}

fn replace_open(rt: &Runtime<State>) -> bool {
    rt.state.find.replace && rt.state.find.target.is_some()
}

#[test]
fn ctrl_h_and_ctrl_l_move_between_the_editor_and_the_explorer() {
    for mods in PANEL_MODS {
        let vault = Vault::new(&[("A.md", "one\ntwo\n")]);
        let mut rt = vim_live(&vault, "A.md");
        let editor = pane_key(0, "editor");
        focus(&mut rt, &editor);

        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some("tree:A.md"), "{mods:?}");
        assert!(!replace_open(&rt), "Ctrl+H does not open Replace");

        // Already the leftmost panel: Ctrl+H stays put and never reaches Mod+H.
        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some("tree:A.md"), "{mods:?}");
        assert!(!replace_open(&rt));
        focus(&mut rt, "sidebar-files");
        panel(&mut rt, 'h', mods);
        assert!(!replace_open(&rt), "the explorer's tab keeps Ctrl+H");

        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&editor[..]), "{mods:?}");
        assert!(!replace_open(&rt));
    }
}

#[test]
fn ctrl_h_and_ctrl_l_walk_split_panes_and_both_sidebars() {
    for mods in PANEL_MODS {
        let vault = Vault::new(&[("A.md", "# A\n\none\n"), ("B.md", "# B\n\n## Two\n")]);
        let mut rt = vim_live(&vault, "A.md");
        rt.state.right.open = true;
        rt.state.right.view = crate::rightpanel::View::Outline;
        rt.update(|state, _| {
            state.split_with_note("B.md").expect("a split");
        });
        settle(&mut rt);
        for pane in &mut rt.state.panes {
            for tab in &mut pane.tabs {
                tab.editor.mode = editor_view::Mode::Live;
            }
        }
        rt.state.sync_editors();
        settle(&mut rt);
        let first = pane_key(0, "editor");
        let second = pane_key(1, "editor");
        focus(&mut rt, &second);
        rt.state.active_pane = 1;

        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&first[..]), "{mods:?}");
        assert_eq!(rt.state.active_pane, 0);
        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some("tree:A.md"), "{mods:?}");
        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&first[..]), "{mods:?}");
        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&second[..]), "{mods:?}");
        assert_eq!(rt.state.active_pane, 1);
        panel(&mut rt, 'l', mods);
        let row = focused(&rt).expect("a right sidebar row");
        assert!(row.starts_with("right-outline:"), "{row}");

        // The rightmost panel: Ctrl+L stays, Ctrl+H returns to the last pane.
        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&row[..]));
        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&second[..]), "{mods:?}");
        assert!(!replace_open(&rt), "Ctrl+H never opens Replace");
    }
}

#[test]
fn ctrl_l_from_the_last_pane_opens_the_right_sidebar() {
    let vault = Vault::new(&[("A.md", "# A\n")]);
    let mut rt = vim_live(&vault, "A.md");
    rt.state.right.open = false;
    rt.frame(0.0);
    focus(&mut rt, &pane_key(0, "editor"));
    panel(&mut rt, 'l', PANEL_MODS[1]);
    assert!(rt.state.right.open, "Ctrl+L opens the right sidebar");
    assert_eq!(rt.state.vim.context, crate::vim::Context::Nav);
}

#[test]
fn ctrl_h_and_ctrl_l_leave_and_return_to_the_reader() {
    for mods in PANEL_MODS {
        let vault = Vault::new(&[("A.md", "# A\n\none\n")]);
        let mut rt = vim_live(&vault, "A.md");
        rt.state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
        rt.frame(0.0);
        let viewport = pane_viewport(0);
        focus(&mut rt, &viewport);

        panel(&mut rt, 'h', mods);
        assert_eq!(focused(&rt).as_deref(), Some("tree:A.md"), "{mods:?}");
        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&viewport[..]), "{mods:?}");
        assert_eq!(
            rt.state.panes[0].tabs[0].editor.mode,
            editor_view::Mode::Reading
        );
        assert!(!replace_open(&rt));
    }
}

#[test]
fn ctrl_h_and_ctrl_l_leave_and_return_to_a_graph_canvas() {
    for mods in PANEL_MODS {
        let vault = Vault::new(&[("A.md", "[[B]]\n"), ("B.md", "# B\n")]);
        let mut rt = vim_live(&vault, "A.md");
        rt.update(|state, tx| {
            let pane = crate::graph::open(state);
            tx.focus(crate::graph::canvas_key(pane), true);
        });
        settle(&mut rt);
        let canvas = crate::graph::canvas_key(0);
        assert!(active_tab(&rt).graph, "the graph tab is active");
        assert_eq!(focused(&rt).as_deref(), Some(&canvas[..]));

        panel(&mut rt, 'h', mods);
        let explorer = focused(&rt).expect("the explorer");
        assert!(
            explorer.starts_with("tree:") || explorer == "sidebar-files",
            "{explorer}"
        );
        assert!(active_tab(&rt).graph, "Ctrl+H does not close the graph");

        panel(&mut rt, 'l', mods);
        assert_eq!(focused(&rt).as_deref(), Some(&canvas[..]), "{mods:?}");

        // `<C-w>h` works from the canvas too, and `<C-w>` never closes the graph tab.
        chord(&mut rt, Key::Command('w'), mods);
        keys(&mut rt, "h");
        settle(&mut rt);
        assert!(active_tab(&rt).graph, "the graph tab stays open");
        let explorer = focused(&rt).expect("the explorer");
        assert!(
            explorer.starts_with("tree:") || explorer == "sidebar-files",
            "{explorer}"
        );
    }
}

#[test]
fn ctrl_h_still_opens_replace_with_vim_off() {
    let vault = Vault::new(&[("A.md", "one\n")]);
    let mut rt = vim_live(&vault, "A.md");
    rt.state.settings.config.vim.enabled = false;
    focus(&mut rt, &pane_key(0, "editor"));
    panel(&mut rt, 'h', PANEL_MODS[1]);
    assert!(replace_open(&rt), "Mod+H opens Find and replace");
}

#[test]
fn ctrl_h_stays_passive_in_insert_mode() {
    let vault = Vault::new(&[("A.md", "one\n")]);
    let mut rt = vim_live(&vault, "A.md");
    let editor = pane_key(0, "editor");
    focus(&mut rt, &editor);
    keys(&mut rt, "i");
    assert_eq!(badge(&rt).as_deref(), Some("Vim mode: INSERT"));
    panel(&mut rt, 'h', PANEL_MODS[1]);
    assert!(replace_open(&rt), "Insert mode leaves Mod+H alone");
}
