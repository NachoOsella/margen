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
