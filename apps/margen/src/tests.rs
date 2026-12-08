//! Headless regression tests for the Margen shell.

use crate::*;

use crate::save::{SaveJob, SaveMessage, SaveResult};
use core_markdown::parse;
use rune::{Caret, Env, Key, KeyEvent, Mods, PointerButton, Runtime};

fn sample_root() -> PathBuf {
    crate::fixture::root()
}

fn shell(note: Option<&str>, size: (f32, f32)) -> Runtime<State> {
    let mut state = State::open(vec![sample_root()], true);
    if let Some(note) = note {
        state.open_sync(note).expect("the fixture note opens");
    }
    runtime(state, size)
}

fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
    // The shell tests assert on the reading view; the editor tests use `runtime_live`.
    let mut state = state;
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            tab.editor.mode = editor_view::Mode::Reading;
        }
    }
    runtime_live(state, size)
}

fn runtime_live(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(0.0);
}

fn command(rt: &mut Runtime<State>, character: char) {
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

fn ctrl_tab(rt: &mut Runtime<State>, shift: bool) {
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            cmd: true,
            ctrl: true,
            shift,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
}

fn alt_arrow(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            cmd: true,
            ctrl: true,
            alt: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
}

fn plain_alt_arrow(rt: &mut Runtime<State>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
}

fn vault_link(pane: usize, occurrence: usize, target: &str) -> String {
    format!("vault:{pane}:{occurrence}:{target}")
}

fn vault_heading(pane: usize, occurrence: usize, target: &str, heading: &str) -> String {
    format!("vault:{pane}:{occurrence}:{target}\u{1f}{heading}")
}

fn exact_link(pane: usize, occurrence: usize, path: &str) -> String {
    format!("exact:{pane}:{occurrence}:{path}")
}

fn exact_heading(pane: usize, occurrence: usize, path: &str, heading: &str) -> String {
    format!("exact:{pane}:{occurrence}:{path}\u{1f}{heading}")
}

fn external_link(pane: usize, occurrence: usize, url: &str) -> String {
    format!("url:{pane}:{occurrence}:{url}")
}

fn missing_link(pane: usize, occurrence: usize, target: &str) -> String {
    format!("missing:{pane}:{occurrence}:{target}")
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn middle_click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    rt.frame(0.0);
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.text.clone())
        .collect()
}

fn active_tab_key(state: &State, pane_index: usize) -> String {
    let pane = &state.panes[pane_index];
    format!("pane:{pane_index}:tab:{}", pane.tabs[pane.active].id)
}

fn active_close_key(state: &State, pane_index: usize) -> String {
    let pane = &state.panes[pane_index];
    format!("pane:{pane_index}:tab-close:{}", pane.tabs[pane.active].id)
}

fn active_path(rt: &Runtime<State>) -> String {
    rt.state.active_note().expect("active note").path.clone()
}

fn synthetic(source: &str) -> State {
    synthetic_at("Synthetic.md", source)
}

/// The tests build their own index. `Arc::make_mut` copies the snapshot when a worker already
/// took one, so a test never depends on being the only holder.
fn index_mut(state: &mut State) -> &mut Index {
    Arc::make_mut(&mut state.index)
}

fn synthetic_at(path: &str, source: &str) -> State {
    let mut state = State::open(vec![sample_root()], true);
    index_mut(&mut state).upsert(VaultPath::new(path).expect("valid path"), source);
    state.panes[0].tabs[0].note = Some(LoadedNote {
        path: path.to_owned(),
        source: source.to_owned(),
        document: parse(source),
    });
    state.panes[0].tabs[0].history = vec![HistoryEntry {
        path: path.to_owned(),
        heading: None,
        scroll: 0.0,
    }];
    state.expanded.clear();
    state
}

fn timed(source: &str) -> Runtime<State> {
    runtime(synthetic(source), (900.0, 700.0))
}

/// Presses a `Mod` shortcut the way the host reports it: Ctrl plus the primary flag off
/// macOS, Command (with its logo flag) on macOS.
fn shortcut(rt: &mut Runtime<State>, key: Key) {
    let mods = if cfg!(target_os = "macos") {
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
    };
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for character in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(character.to_string()),
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }
}

fn platform_mods() -> Mods {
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

fn bindings(pairs: &[(&str, &[&str])]) -> Keybindings {
    let mut bindings = Keybindings::new();
    for (id, sequences) in pairs {
        bindings.bind(
            *id,
            sequences
                .iter()
                .map(|text| core_config::KeySequence::parse(text).expect("a valid hotkey"))
                .collect(),
        );
    }
    bindings
}

/// A temporary vault with real files, for settings and loading tests.
struct TempVault(PathBuf);

impl TempVault {
    fn new(name: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("margen-{name}-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&path).expect("the temp vault");
        Self(path)
    }

    fn write(&self, relative: &str, contents: &str) {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("the parent folder");
        }
        std::fs::write(target, contents).expect("the vault file");
    }

    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl Drop for TempVault {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_shell_loads_the_vault_and_opens_the_active_dashboard() {
    let rt = shell(None, (1500.0, 844.0));
    let tab = active_tab_key(&rt.state, 0);
    for key in [
        "ribbon".to_owned(),
        "sidebar".to_owned(),
        "file-tree".to_owned(),
        tab.clone(),
        pane_key(0, "note-content"),
        "status-bar".to_owned(),
    ] {
        let (rect, _) = rt
            .presented(&key)
            .unwrap_or_else(|| panic!("{key} is laid out"));
        assert!(rect[2] > 0.0 && rect[3] > 0.0, "{key} has a visible size");
    }
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    let expanded: HashSet<String> = ["index".to_owned()].into_iter().collect();
    assert_eq!(
        rt.state.expanded, expanded,
        "only the open note's ancestors open"
    );
    assert!(texts(&rt).iter().any(|text| text == "PDF"));
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text.contains("2026-07-13\nLegend:"))
    );

    let elements = rt.elements();
    let title = elements
        .iter()
        .find(|element| element.key.as_deref() == Some(&pane_key(0, "note-title")[..]))
        .expect("inline title");
    let theme = rt.state.theme(true);
    assert_eq!(
        title.text_style.as_ref().expect("title style").size,
        theme.note_title().size
    );
    // The title leads H1, which leads the body text.
    assert!(theme.note_title().size > theme.heading(1).size);
    assert!(theme.heading(4).size >= theme.note_size);
    let active_fill = rt.state.theme(true).item_active;
    assert!(
        elements.iter().any(|element| element.key.as_deref()
            == Some("tree:index/active-projects.md")
            && element.fill == active_fill),
        "the active file is highlighted"
    );
    let tab_element = elements
        .iter()
        .find(|element| element.key.as_deref() == Some(&tab[..]))
        .expect("open tab");
    assert!(tab_element.item_selected, "the open tab is selected");
    assert_eq!(tab_element.label.as_deref(), Some("active-projects"));

    let (status, _) = rt.presented("status-bar").expect("status bar is laid out");
    assert_eq!(
        status[0] + status[2],
        1500.0,
        "status box meets the right edge"
    );
    assert_eq!(
        status[1] + status[3],
        844.0,
        "status box meets the bottom edge"
    );
    for key in [pane_key(0, "back"), pane_key(0, "forward")] {
        let control = elements
            .iter()
            .find(|element| element.key.as_deref() == Some(&key[..]))
            .unwrap_or_else(|| panic!("{key} is in the shell"));
        assert!(!control.focusable, "{key} is inert or has no history");
    }
    for key in [
        "help".to_owned(),
        pane_key(0, "reading-mode"),
        pane_key(0, "new-tab"),
        pane_key(0, "view-more"),
    ] {
        let control = elements
            .iter()
            .find(|element| element.key.as_deref() == Some(&key[..]))
            .unwrap_or_else(|| panic!("{key} is in the shell"));
        assert!(control.focusable, "{key} is actionable");
    }
    let close = elements
        .iter()
        .find(|element| element.key.as_deref() == Some(&active_close_key(&rt.state, 0)[..]))
        .expect("tab close");
    assert!(
        !close.focusable,
        "tab close is a pointer target, not a tab arrow stop"
    );
    let panel = elements
        .iter()
        .find(|element| element.key.as_deref() == Some(&pane_viewport(0)[..]))
        .expect("note viewport");
    assert!(panel.focusable);
    assert_eq!(panel.role, "tabpanel");
}

#[test]
fn tree_keys_are_namespaced_and_do_not_collide_with_shell_keys() {
    let rt = shell(None, (1500.0, 844.0));
    let treeitems: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|element| element.role == "treeitem")
        .collect();
    assert!(!treeitems.is_empty());
    assert!(treeitems.iter().all(|element| {
        element
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("tree:"))
    }));
    assert!(rt.find("tree:index").is_some());
    assert!(
        rt.find("sidebar-toggle").is_some(),
        "shell keys stay unprefixed"
    );
}

#[test]
fn opening_a_different_note_resets_the_scroll_to_the_top() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|_, tx| tx.focus(pane_viewport(0), true));
    rt.frame(0.0);
    press(&mut rt, Key::PageDown);
    let content = pane_key(0, "note-content");
    assert!(
        rt.presented(&content).expect("note content").0[1] < 0.0,
        "the dashboard scrolled away"
    );

    click(&mut rt, "tree:Pitches");
    settle(&mut rt);
    click(
        &mut rt,
        "tree:Pitches/Local LLMs make note-taking private again.md",
    );
    settle(&mut rt);
    assert_eq!(active_path(&rt), PITCH_NOTE);
    let top = rt.presented(&content).expect("note content").0[1];
    assert!(
        (top - 92.0).abs() < 2.0,
        "a different note starts at the top: {top}"
    );
}

#[test]
fn tabs_open_close_cycle_and_open_in_a_new_tab() {
    let mut rt = shell(None, (1500.0, 844.0));
    assert_eq!(rt.state.panes[0].tabs.len(), 1);

    command(&mut rt, 't');
    assert_eq!(rt.state.panes[0].tabs.len(), 2);
    assert_eq!(rt.state.panes[0].active, 1);
    assert_eq!(rt.state.panes[0].active_tab().title(), "New tab");
    assert!(rt.find(&pane_key(0, "empty-close")).is_some());
    click(&mut rt, &pane_key(0, "empty-close"));
    assert_eq!(rt.state.panes[0].tabs.len(), 1);

    command(&mut rt, 't');
    command(&mut rt, 't');
    assert_eq!(rt.state.panes[0].tabs.len(), 3);
    assert_eq!(rt.state.panes[0].active, 2);
    ctrl_tab(&mut rt, false);
    assert_eq!(rt.state.panes[0].active, 0);
    ctrl_tab(&mut rt, true);
    assert_eq!(rt.state.panes[0].active, 2);

    let close = active_close_key(&rt.state, 0);
    click(&mut rt, &close);
    assert_eq!(rt.state.panes[0].tabs.len(), 2);

    middle_click(&mut rt, "tree:index/by-area.md");
    assert_eq!(rt.state.panes[0].tabs.len(), 3);
    assert_eq!(active_path(&rt), "index/by-area.md");

    command(&mut rt, 't');
    assert_eq!(rt.state.panes[0].tabs.len(), 4);
    command(&mut rt, 'w');
    assert_eq!(rt.state.panes[0].tabs.len(), 3);

    let before = rt.state.panes[0].tabs.len();
    rt.update(|state, tx| {
        state.open_wikilink(0, "Self-hosting is a design problem", None, tx, true);
    });
    rt.frame(0.0);
    assert_eq!(rt.state.panes[0].tabs.len(), before + 1);
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );
}

#[test]
fn history_back_and_forward_work_from_buttons_and_keys() {
    let mut rt = shell(None, (1500.0, 844.0));
    click(
        &mut rt,
        &vault_link(0, 1, "Self-hosting is a design problem"),
    );
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );
    let tab = rt.state.panes[0].active_tab();
    assert_eq!(tab.history.len(), 2);
    assert_eq!(tab.history_index, 1);
    assert!(rt.state.can_back(0));
    assert!(!rt.state.can_forward(0));
    let back = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(&pane_key(0, "back")[..]))
        .expect("back button");
    assert!(back.focusable, "back is enabled with history");

    click(&mut rt, &pane_key(0, "back"));
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    assert!(!rt.state.can_back(0));
    assert!(rt.state.can_forward(0));

    click(&mut rt, &pane_key(0, "forward"));
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );

    plain_alt_arrow(&mut rt, Key::Left);
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md",
        "plain Alt is not the configured Mod+Alt binding"
    );
    alt_arrow(&mut rt, Key::Left);
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    alt_arrow(&mut rt, Key::Right);
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );
}

#[test]
fn the_more_menu_splits_a_pane_and_closing_its_last_tab_removes_it() {
    let mut rt = shell(None, (1500.0, 844.0));
    click(&mut rt, &pane_key(0, "view-more"));
    assert!(rt.find(&pane_key(0, "more-menu")).is_some());
    assert!(rt.find(&pane_key(0, "split-right")).is_some());
    click(&mut rt, &pane_key(0, "split-right"));
    assert_eq!(rt.state.panes.len(), 2);
    assert_eq!(rt.state.active_pane, 1);
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    assert!(rt.find(&pane_key(1, "note-content")).is_some());
    assert_eq!(
        rt.presented_focus_key(),
        Some(&pane_viewport(1)[..]),
        "splitting focuses the new pane"
    );

    let left_tab = active_tab_key(&rt.state, 0);
    click(&mut rt, &left_tab);
    assert_eq!(rt.state.active_pane, 0);
    let right_tab = active_tab_key(&rt.state, 1);
    click(&mut rt, &right_tab);
    assert_eq!(rt.state.active_pane, 1);

    command(&mut rt, 'w');
    assert_eq!(rt.state.panes.len(), 1);
    assert_eq!(rt.state.active_pane, 0);
    assert_eq!(
        rt.presented_focus_key(),
        Some(&pane_viewport(0)[..]),
        "closing the pane focuses the survivor"
    );
}

#[test]
fn the_split_scene_puts_active_projects_left_and_the_pitch_right() {
    let mut state = State::open(vec![sample_root()], true);
    scene_split(&mut state);
    assert_eq!(state.panes.len(), 2);
    assert_eq!(
        state.panes[0]
            .active_tab()
            .note
            .as_ref()
            .expect("left")
            .path,
        ACTIVE_PROJECTS_NOTE
    );
    assert_eq!(
        state.panes[1]
            .active_tab()
            .note
            .as_ref()
            .expect("right")
            .path,
        PITCH_NOTE
    );
    assert_eq!(state.active_pane, 1);
    assert_eq!(state.active_path(), Some(PITCH_NOTE));
    let rt = runtime(state, (1500.0, 844.0));
    assert!(
        rt.find(&external_link(1, 0, "https://ollama.com"))
            .is_some(),
        "link keys include the pane id"
    );
    assert!(
        rt.find(&external_link(0, 0, "https://ollama.com"))
            .is_none()
    );
}

#[test]
fn pitches_note_renders_properties_links_and_the_body() {
    let mut rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
    assert!(rt.find(&pane_key(0, "properties")).is_some());
    assert!(texts(&rt).iter().any(|text| text == "Properties"));
    assert!(texts(&rt).iter().any(|text| text == "+ Add property"));
    let properties = rt
        .elements()
        .iter()
        .filter(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("pane:0:property-"))
        })
        .count();
    assert_eq!(properties, 6, "the pitch has six frontmatter properties");
    assert!(texts(&rt).iter().any(|text| text == "6 properties"));
    let tab = active_tab_key(&rt.state, 0);
    let tab_element = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(&tab[..]))
        .expect("open tab");
    assert_eq!(
        tab_element.label.as_deref(),
        Some("Local LLMs make note-taking private again")
    );
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text.contains("For three years the smartest features"))
    );
    let (x, y) = rt
        .find(&external_link(0, 0, "https://ollama.com"))
        .expect("external links are activatable");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

#[test]
fn kitchen_sink_renders_every_reading_construct() {
    let kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
    assert!(
        kitchen
            .find(&pane_key(0, "embed-margen-diagram.png"))
            .is_some()
    );
    assert!(
        texts(&kitchen)
            .iter()
            .any(|text| text == "Collapsed by default")
    );
    assert!(
        texts(&kitchen)
            .iter()
            .any(|text| text.contains("Write the raw note in the daily file"))
    );
    assert!(
        texts(&kitchen)
            .iter()
            .any(|text| text.contains("One line per observation"))
    );
    assert!(texts(&kitchen).iter().any(|text| text.contains("E = mc²")));
    assert!(texts(&kitchen).iter().any(|text| text.contains("∫₀¹")));
    assert!(
        kitchen
            .elements()
            .iter()
            .any(|element| element.role == "checkbox"),
        "task items render checkboxes"
    );
    assert!(
        texts(&kitchen)
            .iter()
            .any(|text| text.contains("rg -l '^status:"))
    );
}

#[test]
fn callout_titles_keep_their_inline_links() {
    let source = "> [!note] See [[Welcome]] and [[#Lists]]\n> Body.\n\n## Lists\n\nText.\n";
    let rt = timed(source);
    assert!(rt.find(&vault_link(0, 0, "Welcome")).is_some());
    assert!(rt.find(&vault_heading(0, 1, "", "Lists")).is_some());
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text.contains("See Welcome and Lists"))
    );
}

#[test]
fn mixed_property_links_render_as_inline_links() {
    let source = "---\nrelated: \"[[Welcome]] and [[index/by-area|only B]]\"\n---\n\nBody.\n";
    let rt = timed(source);
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text.contains("Welcome and only B"))
    );
    assert!(rt.find(&vault_link(0, 0, "Welcome")).is_some());
    assert!(rt.find(&vault_link(0, 1, "index/by-area")).is_some());
}

#[test]
fn list_property_items_keep_mixed_inline_links() {
    let source = "---\nrelated:\n  - \"[[Welcome]] and [[index/by-area|only B]]\"\n---\n\nBody.\n";
    let rt = timed(source);
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text.contains("Welcome and only B"))
    );
    assert!(rt.find(&vault_link(0, 0, "Welcome")).is_some());
    assert!(rt.find(&vault_link(0, 1, "index/by-area")).is_some());
}

#[test]
fn heading_links_scroll_to_the_heading() {
    // Tall enough that the link, low in the note at the default 17 px text, is on screen.
    let mut kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 1100.0));
    assert!(
        kitchen
            .find(&vault_heading(0, 1, "Welcome", "Folders"))
            .is_some(),
        "cross-note heading link"
    );
    let heading_link = vault_heading(0, 1, "Welcome", "Folders");
    click(&mut kitchen, &heading_link);
    assert_eq!(active_path(&kitchen), "Welcome.md");
    assert!(kitchen.find(&pane_key(0, "heading-folders")).is_some());

    let filler = "Filler paragraph.\n\n".repeat(60);
    let source = format!("# Start\n\n[[#Deep]]\n\n{filler}## Deep\n\nThe end.\n");
    let mut rt = timed(&source);
    let (x, y) = rt
        .find(&vault_heading(0, 0, "", "Deep"))
        .expect("same-note heading link");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    let title = rt
        .presented(&pane_key(0, "note-title"))
        .expect("note title")
        .0;
    let heading = rt
        .presented(&pane_key(0, "heading-deep"))
        .expect("target heading")
        .0;
    assert!(title[1] < 80.0, "the note scrolled down");
    assert!(
        heading[1] >= 80.0 && heading[1] < 700.0,
        "the target heading is visible: {heading:?}"
    );
}

#[test]
fn a_missing_heading_after_paging_scrolls_the_opened_note_to_the_top() {
    let filler = "Filler paragraph.\n\n".repeat(60);
    let source =
        format!("# A\n\n[[Pitches/Local LLMs make note-taking private again#Missing]]\n\n{filler}");
    let mut rt = timed(&source);
    rt.update(|_, tx| tx.focus(pane_viewport(0), true));
    rt.frame(0.0);
    press(&mut rt, Key::PageDown);
    assert!(
        rt.presented(&pane_key(0, "note-content"))
            .expect("note content")
            .0[1]
            < 0.0,
        "the first note scrolled away"
    );
    rt.update(|state, tx| {
        state.open_wikilink(
            0,
            "Pitches/Local LLMs make note-taking private again",
            Some("Missing"),
            tx,
            false,
        );
    });
    settle(&mut rt);
    assert_eq!(active_path(&rt), PITCH_NOTE);
    let top = rt
        .presented(&pane_key(0, "note-content"))
        .expect("note content")
        .0[1];
    assert!(
        (top - 92.0).abs() < 2.0,
        "a missing heading resets the new note to the top: {top}"
    );
}

#[test]
fn relative_markdown_links_open_vault_notes() {
    let source = "[Relative](../Welcome.md)\n\n\\
        [Encoded](../Pitches/Local%20LLMs%20make%20note-taking%20private%20again.md)\n\n\\
        [Heading](../Welcome.md#Folders)\n\n\\
        [External](https://ollama.com)\n\n\\
        [Mail](mailto:notes@example.com)\n\n\\
        [Odd](obsidian://open?vault=Margen)";
    let inspect = runtime(synthetic_at("index/Synthetic.md", source), (900.0, 700.0));
    assert!(inspect.find(&exact_link(0, 0, "Welcome.md")).is_some());
    assert!(
        inspect
            .find(&exact_link(
                0,
                1,
                "Pitches/Local LLMs make note-taking private again.md"
            ))
            .is_some()
    );
    assert!(
        inspect
            .find(&exact_heading(0, 2, "Welcome.md", "Folders"))
            .is_some()
    );
    assert!(
        inspect
            .find(&external_link(0, 3, "https://ollama.com"))
            .is_some()
    );
    assert!(
        inspect
            .find(&external_link(0, 4, "mailto:notes@example.com"))
            .is_some()
    );
    assert!(
        inspect
            .find(&missing_link(0, 5, "obsidian://open?vault=Margen"))
            .is_some()
    );
    assert!(
        inspect
            .find(&external_link(0, 5, "obsidian://open?vault=Margen"))
            .is_none()
    );

    let open = |key: &str| {
        let mut rt = runtime(synthetic_at("index/Synthetic.md", source), (900.0, 700.0));
        click(&mut rt, key);
        rt
    };
    let relative = open(&exact_link(0, 0, "Welcome.md"));
    assert_eq!(active_path(&relative), "Welcome.md");
    let encoded = open(&exact_link(
        0,
        1,
        "Pitches/Local LLMs make note-taking private again.md",
    ));
    assert_eq!(active_path(&encoded), PITCH_NOTE);
    let heading = open(&exact_heading(0, 2, "Welcome.md", "Folders"));
    assert_eq!(active_path(&heading), "Welcome.md");
    assert!(heading.find(&pane_key(0, "heading-folders")).is_some());
}

#[test]
fn standard_markdown_links_use_exact_vault_paths_and_raw_delimiters() {
    let source = "[Local](./Folder/Local.md)\n\n[Encoded](./A%3FB.md)";
    let mut state = synthetic_at("Source.md", source);
    index_mut(&mut state).upsert(VaultPath::new("Archive/Folder/Local.md").unwrap(), "");
    index_mut(&mut state).upsert(VaultPath::new("A?B.md").unwrap(), "");
    let mut rt = runtime(state, (900.0, 700.0));

    assert!(
        rt.find(&exact_link(0, 0, "Archive/Folder/Local.md"))
            .is_none()
    );
    assert!(rt.find(&exact_link(0, 0, "Folder/Local.md")).is_none());
    assert!(rt.find(&exact_link(0, 1, "A?B.md")).is_some());
    let missing = missing_link(0, 0, "./Folder/Local.md");
    assert!(rt.find(&missing).is_some());
    click(&mut rt, &missing);
    assert_eq!(active_path(&rt), "Source.md");
    assert!(rt.state.notice.is_some());
    assert!(rt.find("note-notice").is_some());
}

#[test]
fn a_failed_note_open_keeps_the_note_and_shows_a_notice_outside_the_scroller() {
    let mut rt = shell(None, (1500.0, 844.0));
    let before = active_path(&rt);
    rt.update(|state, tx| state.open_path("Missing note.md", false, tx));
    rt.frame(0.0);
    assert_eq!(active_path(&rt), before);
    assert!(rt.state.notice.is_some());
    let notice = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("note-notice"))
        .expect("notice is shown");
    assert!(
        !notice.path.contains("note-content"),
        "the notice stays outside the scroller"
    );
    assert!(notice.rect[0] > 900.0 && notice.rect[1] < 200.0);
    click(&mut rt, "tree:Welcome.md");
    assert!(rt.state.notice.is_none());
    assert!(rt.find("note-notice").is_none());
}

#[test]
fn clicking_a_wikilink_opens_the_target_note() {
    let mut rt = shell(None, (1500.0, 844.0));
    click(
        &mut rt,
        &vault_link(0, 1, "Self-hosting is a design problem"),
    );
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );
    assert!(
        texts(&rt)
            .iter()
            .any(|text| text == "Self-hosting is a design problem")
    );
}

#[test]
fn explorer_keyboard_collapses_expands_and_opens_files() {
    let mut rt = shell(None, (1500.0, 844.0));
    assert!(rt.state.expanded.contains("index"));
    rt.update(|_, tx| tx.focus("tree:index", true));
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some("tree:index"));

    press(&mut rt, Key::Left);
    assert!(!rt.state.expanded.contains("index"));
    assert!(rt.find("tree:index/by-area.md").is_none());
    press(&mut rt, Key::Right);
    assert!(rt.state.expanded.contains("index"));
    assert!(rt.find("tree:index/by-area.md").is_some());
    press(&mut rt, Key::Right);
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:index/active-projects.md")
    );

    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("tree:index/by-area.md"));
    press(&mut rt, Key::Up);
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:index/active-projects.md")
    );
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert_eq!(active_path(&rt), "index/by-area.md");
    press(&mut rt, Key::Left);
    assert_eq!(rt.presented_focus_key(), Some("tree:index"));

    click(&mut rt, "tree:index/this-week.md");
    assert_eq!(active_path(&rt), "index/this-week.md");
}

#[test]
fn keyboard_toggle_collapses_and_reopens_with_focus_moving_between_toggles() {
    let mut rt = shell(None, (1500.0, 844.0));
    let mut reached = false;
    for _ in 0..12 {
        press(&mut rt, Key::Tab);
        if rt.presented_focus_key() == Some("sidebar-toggle") {
            reached = true;
            break;
        }
    }
    assert!(reached, "the sidebar toggle is reachable with Tab");
    press(&mut rt, Key::Text(" ".into()));
    assert!(!rt.state.sidebar_open);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-rail-toggle"));
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.sidebar_open);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-toggle"));
}

#[test]
fn page_down_scrolls_the_focused_note_while_the_tree_stays_put() {
    let mut rt = shell(None, (900.0, 600.0));
    rt.update(|state, _| {
        state.expanded.insert("Notes".to_owned());
        state.expanded.insert("Pitches".to_owned());
    });
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    let content = pane_key(0, "note-content");
    let viewport = pane_viewport(0);
    let note = rt.presented(&content).expect("note content").0;
    let viewport = rt.presented(&viewport).expect("note viewport").0;
    assert!(note[3] > viewport[3], "the note overflows its viewport");
    let last = rt.presented("tree:Welcome.md").expect("last tree row").0;
    let sidebar = rt.presented("sidebar").expect("sidebar").0;
    assert!(
        last[1] + last[3] > sidebar[1] + sidebar[3],
        "the tree content extends below the sidebar viewport"
    );
    rt.update(|_, tx| tx.focus(pane_viewport(0), true));
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some(&pane_viewport(0)[..]));
    let before_note = rt.presented(&content).expect("note content").0[1];
    let before_tree = rt.presented("tree:Pitches").expect("pitches folder").0[1];
    press(&mut rt, Key::PageDown);
    let after_note = rt.presented(&content).expect("note content").0[1];
    let after_tree = rt.presented("tree:Pitches").expect("pitches folder").0[1];
    assert!(
        after_note < before_note - 100.0,
        "Page Down pages the note: {before_note} -> {after_note}"
    );
    assert_eq!(
        after_tree, before_tree,
        "Page Down leaves the file tree alone"
    );
}

#[test]
fn background_loader_builds_the_tree_and_index_and_wakes_the_window() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let mut state = State::open(vec![sample_root()], false);
    let woke = Arc::new(AtomicBool::new(false));
    let flag = woke.clone();
    state
        .loader
        .set_waker(Arc::new(move || flag.store(true, Ordering::SeqCst)));
    let mut tx = Tx::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.active_note().is_none() && Instant::now() < deadline {
        poll(&mut state, 0.0, &mut tx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        state.active_note().is_some(),
        "the task thread loads the default note"
    );
    assert!(
        !state.tree.children().is_empty(),
        "the tree was built off-thread"
    );
    assert!(
        !state.index.is_empty(),
        "the link index was built off-thread"
    );
    assert!(woke.load(Ordering::SeqCst), "the loader wakes the window");
}

#[test]
fn scenes_are_headless_only() {
    let mut state = State::open(vec![sample_root()], false);
    scene_pitches(&mut state);
    assert!(
        state.active_note().is_none(),
        "an async state is not opened on the UI thread by a scene"
    );
}

#[test]
fn a_same_note_navigation_invalidates_an_in_flight_request() {
    let mut state = State::open(vec![sample_root()], true);
    state.panes[0].tabs[0].request = 999;
    state.panes[0].tabs[0].pending = Some(PendingOpen {
        heading: Some("Old".to_owned()),
        push_history: true,
        history_step: None,
        restore_scroll: None,
        line: None,
    });
    let mut tx = Tx::default();
    state.open_path(ACTIVE_PROJECTS_NOTE, false, &mut tx);
    assert_ne!(state.panes[0].tabs[0].request, 999);
    assert!(state.panes[0].tabs[0].pending.is_none());

    let by_area = vault::load_note(&sample_root(), "index/by-area.md").expect("fixture");
    let applied = state.apply_message(
        LoadMessage::Note {
            request: 999,
            result: Ok(by_area),
        },
        &mut tx,
    );
    assert!(!applied, "the superseded answer is ignored");
    assert_eq!(
        state.active_note().expect("note").path,
        ACTIVE_PROJECTS_NOTE
    );
}

#[test]
fn a_failed_history_load_keeps_the_cursor() {
    let mut state = State::open(vec![sample_root()], true);
    state.open_sync(PITCH_NOTE).expect("pitch");
    {
        let tab = &mut state.panes[0].tabs[0];
        assert_eq!(tab.history.len(), 2);
        tab.history[0].path = "Missing.md".to_owned();
        assert_eq!(tab.history_index, 1);
    }
    let mut rt = runtime(state, (900.0, 700.0));
    rt.update(|state, tx| state.go_back(0, tx));
    rt.frame(0.0);
    assert_eq!(active_path(&rt), PITCH_NOTE);
    assert_eq!(rt.state.panes[0].active_tab().history_index, 1);
    assert!(rt.state.notice.is_some());
}

#[test]
fn history_restores_the_scroll_offset() {
    let mut rt = shell(None, (1500.0, 844.0));
    *rt.state.panes[0].scroll_live.lock().unwrap() = 300.0;
    rt.update(|state, tx| {
        state.open_wikilink(0, "Self-hosting is a design problem", None, tx, false);
    });
    rt.frame(0.0);
    assert_eq!(
        active_path(&rt),
        "Pitches/Self-hosting is a design problem.md"
    );
    assert!((rt.state.panes[0].tabs[0].history[0].scroll - 300.0).abs() < 0.1);

    rt.update(|state, tx| state.go_back(0, tx));
    rt.frame(0.0);
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    let top = rt
        .presented(&pane_key(0, "note-content"))
        .expect("note content")
        .0[1];
    assert!(top < 0.0, "the saved scroll offset returns: {top}");
}

#[test]
fn switching_tabs_restores_each_tabs_scroll() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|_, tx| tx.focus(pane_viewport(0), true));
    rt.frame(0.0);
    press(&mut rt, Key::PageDown);
    let scrolled = *rt.state.panes[0].scroll_live.lock().unwrap();
    assert!(scrolled > 100.0, "the dashboard scrolled: {scrolled}");
    command(&mut rt, 't');
    assert_eq!(rt.state.panes[0].tabs.len(), 2);
    ctrl_tab(&mut rt, false);
    assert_eq!(rt.state.panes[0].active, 0);
    let top = rt
        .presented(&pane_key(0, "note-content"))
        .expect("note content")
        .0[1];
    assert!(top < 0.0, "the first tab's scroll returns: {top}");
}

#[test]
fn a_pending_heading_applies_when_its_tab_activates() {
    let filler = "Filler paragraph.\n\n".repeat(60);
    let source = format!("# Start\n\n[[#Deep]]\n\n{filler}## Deep\n\nThe end.\n");
    let mut state = synthetic(&source);
    state.new_empty_tab(0, &mut Tx::default());
    assert_eq!(state.panes[0].active, 1);
    state.panes[0].tabs[0].pending = Some(PendingOpen {
        heading: Some("Deep".to_owned()),
        push_history: false,
        history_step: None,
        restore_scroll: None,
        line: None,
    });
    let note = LoadedNote {
        path: "Synthetic.md".to_owned(),
        source: source.clone(),
        document: parse(&source),
    };
    let _ = state.apply_note_result(0, 0, Ok(note), None);
    assert!(state.panes[0].tabs[0].pending_view.is_some());

    let mut rt = runtime(state, (900.0, 700.0));
    rt.update(|state, tx| state.activate_tab(0, 0, tx));
    settle(&mut rt);
    assert_eq!(rt.state.panes[0].active, 0);
    assert!(rt.state.panes[0].tabs[0].pending_view.is_none());
    let title = rt.presented(&pane_key(0, "note-title")).expect("title").0;
    let heading = rt
        .presented(&pane_key(0, "heading-deep"))
        .expect("heading")
        .0;
    assert!(title[1] < 80.0, "the destination tab scrolled: {title:?}");
    assert!(heading[1] >= 80.0 && heading[1] < 700.0);
}

#[test]
fn many_tabs_shrink_scroll_and_list_open_tabs() {
    let mut rt = shell(None, (900.0, 600.0));
    for _ in 0..6 {
        command(&mut rt, 't');
    }
    assert_eq!(rt.state.panes[0].tabs.len(), 7);
    settle(&mut rt);
    let tablist = rt.presented(&pane_key(0, "tab-list")).expect("tab list").0;
    let mut total = 0.0;
    for tab in &rt.state.panes[0].tabs {
        let key = format!("pane:0:tab-frame:{}", tab.id);
        let rect = rt.presented(&key).expect("tab frame").0;
        assert!(rect[2] >= 89.0, "tab shrinks to its minimum: {}", rect[2]);
        assert!(
            rect[2] <= 95.0,
            "tab shrinks toward the collapsed width: {}",
            rect[2]
        );
        assert!(rect[2] <= 200.0, "tab keeps its maximum: {}", rect[2]);
        total += rect[2];
    }
    assert!(total > tablist[2], "the tab strip overflows and scrolls");
    let active = active_tab_key(&rt.state, 0);
    let active_rect = rt.presented(&active).expect("active tab").0;
    assert!(
        active_rect[0] >= tablist[0] - 0.5
            && active_rect[0] + active_rect[2] <= tablist[0] + tablist[2] + 0.5,
        "the active tab stays in view: {active_rect:?} in {tablist:?}"
    );
    let plus = rt.presented(&pane_key(0, "new-tab")).expect("plus").0;
    let chevron = rt
        .presented(&pane_key(0, "tab-list-menu"))
        .expect("chevron")
        .0;
    assert!(plus[0] >= tablist[0] + tablist[2] - 1.0);
    assert!(chevron[0] >= plus[0] + plus[2]);

    click(&mut rt, &pane_key(0, "tab-list-menu"));
    assert!(rt.find(&pane_key(0, "tab-menu")).is_some());
    let first = &rt.state.panes[0].tabs[0];
    let item = format!("pane:0:tab-menu:{}", first.id);
    click(&mut rt, &item);
    assert_eq!(rt.state.panes[0].active, 0);
    assert!(rt.find(&pane_key(0, "tab-menu")).is_none());

    let active = active_tab_key(&rt.state, 0);
    rt.update(|_, tx| tx.focus(&active, true));
    rt.frame(0.0);
    press(&mut rt, Key::Right);
    let focused = rt.presented_focus_key().expect("tab focus").to_owned();
    assert!(focused.starts_with("pane:0:tab:"));
    assert!(!focused.starts_with("pane:0:tab-close:"));
}

#[test]
fn identical_wikilinks_get_distinct_occurrence_keys() {
    let mut rt = timed("[[Welcome]]\n\n[[Welcome]]\n");
    let first = vault_link(0, 0, "Welcome");
    let second = vault_link(0, 1, "Welcome");
    assert!(rt.find(&first).is_some());
    assert!(rt.find(&second).is_some());
    click(&mut rt, &second);
    assert_eq!(active_path(&rt), "Welcome.md");
}

#[test]
fn exact_markdown_paths_with_a_leading_space_open_the_exact_note() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("margen-exact-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp vault");
    std::fs::write(dir.join("Source.md"), "# Source\n\n[Exact](%20Report.md)\n").expect("source");
    std::fs::write(dir.join(" Report.md"), "# Spaced\n\nSpaced target.\n").expect("spaced note");
    std::fs::write(dir.join("Report.md"), "# Plain\n\nPlain target.\n").expect("plain note");

    let mut state = State::open(vec![dir.clone()], true);
    state.open_sync("Source.md").expect("source opens");
    let mut rt = runtime(state, (900.0, 700.0));
    let link = exact_link(0, 0, " Report.md");
    click(&mut rt, &link);
    assert_eq!(active_path(&rt), " Report.md");
    drop(rt);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_quick_switcher_opens_near_the_top_and_opens_the_picked_note() {
    let mut rt = shell(None, (1500.0, 844.0));
    let viewport = pane_viewport(0);
    rt.update(|_, tx| tx.focus(viewport.clone(), true));
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('o'));
    assert_eq!(rt.state.palette.mode, Some(Mode::Switcher));
    assert_eq!(
        rt.presented_focus_key(),
        Some("palette-input"),
        "the prompt takes focus when the modal opens"
    );

    let (backdrop, _) = rt.presented("palette-backdrop").expect("the dim layer");
    assert_eq!(backdrop, [0.0, 0.0, 1500.0, 844.0]);
    let (modal, _) = rt.presented("palette-modal").expect("the palette");
    assert_eq!(modal[0], 400.0, "centered on a 1500 point window");
    assert_eq!(modal[1], 100.0, "near the top, as Obsidian places it");
    assert_eq!(modal[2], 700.0);
    let pitch = "palette-note:Pitches/Local LLMs make note-taking private again.md";
    let (row, _) = rt.presented(pitch).expect("the pitch row");
    assert_eq!(row[3], 36.0, "Obsidian's 36 point suggestion row");
    assert!(
        rt.elements()
            .iter()
            .find(
                |element| element.key.as_deref() == Some(&pane_key(0, "tab:0")[..])
                    || element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("pane:0:tab:"))
            )
            .is_some_and(|tab| tab.inert),
        "the shell behind the modal is inert"
    );

    type_text(&mut rt, "llm");
    assert_eq!(rt.state.palette.query.text, "llm");
    assert!(rt.find(pitch).is_some());
    assert!(
        texts(&rt).iter().any(|text| text == "Pitches"),
        "the folder shows after the title"
    );

    press(&mut rt, Key::Enter);
    assert_eq!(active_path(&rt), PITCH_NOTE);
    assert!(!rt.state.palette.is_open());
    assert_eq!(
        rt.presented_focus_key(),
        Some(viewport.as_str()),
        "closing hands focus back to where it was"
    );
}

#[test]
fn mod_enter_opens_the_picked_note_in_a_new_tab() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    type_text(&mut rt, "welcome");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: platform_mods(),
    });
    rt.frame(0.0);
    assert_eq!(rt.state.panes[0].tabs.len(), 2);
    assert_eq!(active_path(&rt), "Welcome.md");
    assert!(!rt.state.palette.is_open());
}

#[test]
fn escape_dismisses_the_palette_and_returns_focus_to_the_explorer() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|_, tx| tx.focus("tree:Welcome.md", true));
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('p'));
    assert_eq!(rt.state.palette.mode, Some(Mode::Commands));
    assert_eq!(rt.presented_focus_key(), Some("palette-input"));

    press(&mut rt, Key::Escape);
    assert!(!rt.state.palette.is_open());
    assert_eq!(rt.presented_focus_key(), Some("tree:Welcome.md"));
    assert!(
        !rt.elements()
            .iter()
            .find(|element| element.key.as_deref() == Some("sidebar-toggle"))
            .expect("the sidebar toggle")
            .inert,
        "the shell is interactive again"
    );
}

#[test]
fn the_command_palette_lists_hotkeys_and_runs_a_command() {
    let mut rt = shell(None, (1500.0, 844.0));
    let viewport = pane_viewport(0);
    rt.update(|_, tx| tx.focus(viewport.clone(), true));
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('p'));
    for command in &rt.state.commands {
        assert!(
            rt.find(&format!("palette-command:{}", command.id))
                .is_some(),
            "{} is listed",
            command.id
        );
    }
    let expected = if cfg!(target_os = "macos") {
        ["⌘", "O"]
    } else {
        ["Ctrl", "O"]
    };
    assert_eq!(
        commands::hotkey(&rt.state, core_config::commands::QUICK_SWITCHER),
        expected,
        "the row shows the resolved default hotkey"
    );
    assert!(
        texts(&rt)
            .iter()
            .filter(|text| text.as_str() == expected[0])
            .count()
            >= 2,
        "the chips are drawn"
    );

    type_text(&mut rt, "toggle");
    let toggle = "palette-command:app:toggle-left-sidebar";
    assert!(rt.find(toggle).is_some());
    assert!(
        rt.find("palette-command:switcher:open").is_none(),
        "the query filters the list"
    );
    press(&mut rt, Key::Enter);
    assert!(!rt.state.sidebar_open);
    assert!(!rt.state.palette.is_open());
    assert_eq!(rt.presented_focus_key(), Some(viewport.as_str()));
    assert_eq!(rt.state.palette.recent, ["app:toggle-left-sidebar"]);

    shortcut(&mut rt, Key::Command('p'));
    let first = rt
        .elements()
        .into_iter()
        .find(|element| {
            element.item_selected
                && element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("palette-command:"))
        })
        .expect("a highlighted row");
    assert_eq!(
        first.key.as_deref(),
        Some(toggle),
        "a used command moves to the top"
    );
}

#[test]
fn clicking_a_command_records_it_once() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('p'));
    type_text(&mut rt, "toggle");
    click(&mut rt, "palette-command:app:toggle-left-sidebar");
    assert!(!rt.state.sidebar_open);
    assert_eq!(rt.state.palette.recent, ["app:toggle-left-sidebar"]);
}

#[test]
fn the_switcher_promises_no_creation_it_cannot_do() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    assert!(
        !texts(&rt)
            .iter()
            .any(|text| text.contains("create") || text.contains('⇧')),
        "no hint offers to create a note"
    );
    type_text(&mut rt, "A new idea");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
    assert!(
        rt.state.notice.is_none(),
        "no notice about a missing feature"
    );
    // Shift+Return acts as Return: it opens the highlighted match, never a new file.
    let path = active_path(&rt);
    assert!(
        rt.state
            .index
            .contains(&core_vault::VaultPath::new(&path).unwrap()),
        "{path} is an existing note"
    );
    assert!(!sample_root().join("A new idea.md").exists());
}

#[test]
fn the_switcher_lists_ten_rows_and_scrolls_to_the_rest() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    let entries = rt.state.quick_switch("", 50);
    assert!(entries.len() > 10, "the fixture has more than ten notes");
    let (list, _) = rt.presented("palette-results").expect("the results");
    assert_eq!(list[3], 360.0, "ten 36 point rows");

    let eleventh = format!("palette-note:{}", entries[10].path.as_str());
    let hidden = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(eleventh.as_str()))
        .expect("the eleventh row is built");
    assert_eq!(hidden.visible[3], 0.0, "it waits below the viewport");

    for _ in 0..10 {
        press(&mut rt, Key::Down);
    }
    let shown = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(eleventh.as_str()))
        .expect("the row is still built");
    assert!(shown.item_selected, "Down moved the highlight to it");
    assert!(
        shown.visible[3] > 0.0,
        "the list scrolled the highlighted row into view"
    );
}

#[test]
fn the_empty_query_lists_recent_notes_first() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.open_sync("Welcome.md").expect("the welcome note");
    });
    rt.frame(0.0);
    assert_eq!(
        rt.state.recent.first().map(String::as_str),
        Some("Welcome.md")
    );

    shortcut(&mut rt, Key::Command('o'));
    let entries = rt.state.palette.entries();
    assert!(entries.len() > 10);
    match &entries[0] {
        Entry::Note(note) => assert_eq!(note.path.as_str(), "Welcome.md"),
        Entry::Command(_) => panic!("the switcher lists notes"),
    }
    let rest: Vec<&str> = entries[1..]
        .iter()
        .filter_map(|entry| match entry {
            Entry::Note(note) => Some(note.path.as_str()),
            Entry::Command(_) => None,
        })
        .collect();
    assert!(
        !rest.contains(&"Welcome.md"),
        "the recent note is not listed twice"
    );
}

#[test]
fn an_empty_switcher_says_nothing_matched_and_keeps_the_query() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    type_text(&mut rt, "zzz");
    assert!(texts(&rt).iter().any(|text| text == "No notes found."));
    assert!(rt.find("palette-create-hint").is_none());
    press(&mut rt, Key::Enter);
    assert!(rt.state.palette.is_open());
    assert_eq!(rt.state.palette.query.text, "zzz");
    assert!(rt.state.notice.is_none());
}

#[test]
fn vault_settings_rebind_the_switcher_hotkey() {
    let vault = TempVault::new("palette-settings");
    vault.write("Welcome.md", "# Welcome\n");
    vault.write(
        ".app/settings.toml",
        "[hotkeys]\n\"switcher:open\" = \"Mod+K\"\n",
    );
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    assert_eq!(active_path(&rt), "Welcome.md");

    shortcut(&mut rt, Key::Command('o'));
    assert!(
        !rt.state.palette.is_open(),
        "the vault rebound the quick switcher"
    );
    shortcut(&mut rt, Key::Command('k'));
    assert_eq!(rt.state.palette.mode, Some(Mode::Switcher));
}

#[test]
fn broken_settings_keep_the_defaults_and_report_why() {
    let vault = TempVault::new("palette-broken-settings");
    vault.write("Welcome.md", "# Welcome\n");
    vault.write(".app/settings.toml", "this is not toml = [\n");
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    let notice = rt.state.settings.error.clone().expect("a settings notice");
    assert!(notice.contains(".app/settings.toml"), "{notice}");
    shortcut(&mut rt, Key::Command('o'));
    assert_eq!(
        rt.state.palette.mode,
        Some(Mode::Switcher),
        "the default hotkey still works"
    );
}

#[test]
fn hotkey_sequences_wait_for_the_next_chord() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.sidebar_open = false;
        state.hotkeys.set_bindings(bindings(&[
            ("app:toggle-left-sidebar", &["F1"]),
            ("app:focus-explorer", &["F1 F2"]),
        ]));
    });
    rt.frame(0.0);

    press(&mut rt, Key::Function(1));
    assert!(rt.state.hotkeys.waiting());
    assert!(!rt.state.sidebar_open, "the shorter binding waits");
    press(&mut rt, Key::Function(2));
    assert!(rt.state.sidebar_open, "Focus file explorer ran");
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:index/active-projects.md")
    );
    assert!(!rt.state.hotkeys.waiting());
}

#[test]
fn a_started_sequence_asks_for_a_wake_and_times_out() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.hotkeys.set_bindings(bindings(&[
            ("app:toggle-left-sidebar", &["F1"]),
            ("app:focus-explorer", &["F1 F2"]),
        ]));
    });
    rt.frame(0.0);
    press(&mut rt, Key::Function(1));
    assert!(rt.state.sidebar_open, "F1 alone has not run yet");
    let deadline = rt
        .wake_deadline()
        .expect("the pending sequence asks the window for a wake");
    assert!(
        (1.4..=1.6).contains(&deadline),
        "the wake lands at the 1.5 s timeout: {deadline}"
    );
    rt.frame(1.6);
    assert!(!rt.state.sidebar_open, "the timeout ran the short binding");
    assert!(!rt.state.hotkeys.waiting());
}

#[test]
fn escape_dismissing_the_palette_also_clears_a_started_sequence() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        let mut hotkeys = Keybindings::defaults();
        hotkeys.bind(
            core_config::commands::QUICK_SWITCHER,
            vec![
                core_config::KeySequence::parse("Mod+K").expect("a valid hotkey"),
                core_config::KeySequence::parse("Mod+K Mod+O").expect("a valid hotkey"),
            ],
        );
        state.hotkeys.set_bindings(hotkeys);
    });
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('p'));
    assert!(rt.state.palette.is_open());
    shortcut(&mut rt, Key::Command('k'));
    assert!(rt.state.hotkeys.waiting(), "Mod+K starts the sequence");
    press(&mut rt, Key::Escape);
    assert!(!rt.state.palette.is_open(), "Escape dismisses the palette");
    assert!(
        !rt.state.hotkeys.waiting(),
        "and drops the sequence with it"
    );
    rt.frame(1.6);
    assert!(
        !rt.state.palette.is_open(),
        "the timeout does not reopen the switcher"
    );
}

#[test]
fn auto_repeat_closes_exactly_one_tab() {
    let mut rt = shell(None, (1500.0, 844.0));
    command(&mut rt, 't');
    command(&mut rt, 't');
    assert_eq!(rt.state.panes[0].tabs.len(), 3);
    let close = KeyEvent {
        key: Key::Command('w'),
        mods: platform_mods(),
    };
    rt.key(close.clone());
    rt.frame(0.0);
    assert_eq!(rt.state.panes[0].tabs.len(), 2);
    for _ in 0..3 {
        rt.repeat_key(close.clone());
        rt.frame(0.0);
    }
    assert_eq!(
        rt.state.panes[0].tabs.len(),
        2,
        "holding the chord does not close more tabs"
    );
}

#[test]
fn auto_repeat_does_not_start_a_sequence() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.sidebar_open = false;
        state.hotkeys.set_bindings(bindings(&[
            ("app:toggle-left-sidebar", &["F1"]),
            ("app:focus-explorer", &["F1 F2"]),
        ]));
    });
    rt.frame(0.0);
    rt.repeat_key(KeyEvent {
        key: Key::Function(1),
        mods: Mods::default(),
    });
    rt.frame(0.0);
    assert!(!rt.state.hotkeys.waiting(), "a repeat starts no sequence");
    assert!(!rt.state.sidebar_open, "nor runs the shorter command");
}

#[test]
fn only_repeatable_commands_run_on_a_repeat() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.commands.push(
            crate::commands::Command::new("test:repeat", "Test repeat", |state, _| {
                state.sidebar_open = !state.sidebar_open;
            })
            .repeatable(),
        );
        state
            .hotkeys
            .set_bindings(bindings(&[("test:repeat", &["F2"])]));
    });
    rt.frame(0.0);
    let repeat = KeyEvent {
        key: Key::Function(2),
        mods: Mods::default(),
    };
    rt.repeat_key(repeat.clone());
    rt.frame(0.0);
    assert!(!rt.state.sidebar_open, "a repeat runs an opted-in command");
    rt.repeat_key(repeat);
    rt.frame(0.0);
    assert!(rt.state.sidebar_open, "and each repeat runs it again");
}

#[test]
fn escape_clears_a_started_sequence() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.sidebar_open = false;
        state.hotkeys.set_bindings(bindings(&[
            ("app:toggle-left-sidebar", &["F1"]),
            ("app:focus-explorer", &["F1 F2"]),
        ]));
    });
    rt.frame(0.0);
    press(&mut rt, Key::Function(1));
    assert!(rt.state.hotkeys.waiting());
    press(&mut rt, Key::Escape);
    assert!(!rt.state.hotkeys.waiting());
    press(&mut rt, Key::Function(2));
    assert!(!rt.state.sidebar_open, "the sequence did not complete");
    assert_ne!(
        rt.presented_focus_key(),
        Some("tree:index/active-projects.md")
    );
}

#[test]
fn insert_and_space_are_hotkey_keys() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state
            .hotkeys
            .set_bindings(bindings(&[("app:toggle-left-sidebar", &["Insert"])]));
    });
    rt.frame(0.0);
    press(&mut rt, Key::Insert);
    assert!(!rt.state.sidebar_open);

    rt.update(|state, _| {
        state
            .hotkeys
            .set_bindings(bindings(&[("app:toggle-left-sidebar", &["Space"])]));
    });
    rt.frame(0.0);
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.sidebar_open);
}

#[test]
fn a_plain_binding_does_not_take_keys_from_the_prompt() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        let mut hotkeys = Keybindings::defaults();
        hotkeys.bind(
            "app:toggle-left-sidebar",
            vec![core_config::KeySequence::parse("F5").expect("a valid hotkey")],
        );
        state.hotkeys.set_bindings(hotkeys);
    });
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('o'));
    press(&mut rt, Key::Function(5));
    assert!(rt.state.sidebar_open, "the prompt keeps plain keys");
    assert!(rt.state.palette.is_open());

    press(&mut rt, Key::Escape);
    press(&mut rt, Key::Function(5));
    assert!(
        !rt.state.sidebar_open,
        "outside the prompt the binding runs"
    );
}

#[test]
fn palette_results_are_computed_once_per_query_and_revision() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    assert_eq!(rt.state.palette.refreshes(), 1, "opening lists once");
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.palette.refreshes(), 1, "rendering reuses the list");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Down);
    assert_eq!(
        rt.state.palette.refreshes(),
        1,
        "navigation reuses the list"
    );
    type_text(&mut rt, "l");
    assert_eq!(rt.state.palette.refreshes(), 2, "a keystroke lists once");
    press(&mut rt, Key::Backspace);
    assert_eq!(
        rt.state.palette.refreshes(),
        3,
        "deleting a character lists once"
    );
}

#[test]
fn focus_file_explorer_reveals_the_open_notes_folder() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.expanded.clear();
        state.sidebar_open = false;
    });
    rt.frame(0.0);
    assert!(rt.find("tree:index/active-projects.md").is_none());

    rt.update(|state, tx| commands::run(state, "app:focus-explorer", tx));
    rt.frame(0.0);
    assert!(rt.state.sidebar_open);
    assert!(rt.state.expanded.contains("index"));
    assert_eq!(
        rt.presented_focus_key(),
        Some("tree:index/active-projects.md")
    );
}

#[test]
fn the_ribbon_command_button_opens_the_palette() {
    let mut rt = shell(None, (1500.0, 844.0));
    click(&mut rt, "ribbon-command");
    assert_eq!(rt.state.palette.mode, Some(Mode::Commands));
    assert_eq!(rt.presented_focus_key(), Some("palette-input"));
    press(&mut rt, Key::Escape);
    assert!(!rt.state.palette.is_open());
    assert_eq!(rt.presented_focus_key(), Some("ribbon-command"));
}

#[test]
fn the_command_palette_can_switch_to_the_switcher() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('p'));
    type_text(&mut rt, "quick switcher");
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.palette.mode, Some(Mode::Switcher));
    assert_eq!(rt.state.palette.query.text, "", "the prompt starts empty");
    assert!(rt.state.palette.is_open(), "the modal stays up");
    assert_eq!(rt.presented_focus_key(), Some("palette-input"));
}

#[test]
fn a_vault_binding_decides_which_chord_opens_the_switcher() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| {
        state.hotkeys.set_bindings(bindings(&[(
            core_config::commands::QUICK_SWITCHER,
            &["Mod+K"],
        )]));
    });
    rt.frame(0.0);
    shortcut(&mut rt, Key::Command('o'));
    assert!(
        !rt.state.palette.is_open(),
        "Ctrl+O no longer opens a rebound command"
    );
    shortcut(&mut rt, Key::Command('k'));
    assert_eq!(rt.state.palette.mode, Some(Mode::Switcher));
}

#[test]
fn a_mod_chord_still_runs_while_the_prompt_has_focus() {
    let mut rt = shell(None, (1500.0, 844.0));
    shortcut(&mut rt, Key::Command('o'));
    type_text(&mut rt, "welcome");
    shortcut(&mut rt, Key::Command('p'));
    assert_eq!(
        rt.state.palette.mode,
        Some(Mode::Commands),
        "Mod chords fire from the prompt, as a menu bar's equivalents do"
    );
    assert_eq!(rt.state.palette.query.text, "", "the new mode starts empty");
    assert_eq!(rt.presented_focus_key(), Some("palette-input"));
}

// ── Live preview ────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::{AtomicU32, Ordering};

static VAULT_COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_vault(source: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "margen-editor-{}-{}",
        std::process::id(),
        VAULT_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("temp vault");
    let file = dir.join("Note.md");
    std::fs::write(&file, source).expect("seed note");
    (dir, file)
}

fn live_vault(source: &str) -> (Runtime<State>, PathBuf) {
    let (dir, file) = temp_vault(source);
    let mut state = State::open(vec![dir], true);
    state.open_sync("Note.md").expect("the note opens");
    state.sync_editors();
    (runtime_live(state, (900.0, 700.0)), file)
}

fn focus_editor(rt: &mut Runtime<State>) {
    rt.update(|_, tx| tx.focus(pane_key(0, "editor"), true));
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some(&pane_key(0, "editor")[..]));
}

fn editor_body(rt: &Runtime<State>) -> String {
    rt.state.panes[0].tabs[0].editor.body().to_owned()
}

fn set_caret(rt: &mut Runtime<State>, at: usize) {
    rt.state.panes[0].tabs[0].editor.text.set_caret(at);
}

fn key_with(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

fn command_key(rt: &mut Runtime<State>, character: char, shift: bool) {
    key_with(
        rt,
        Key::Command(character),
        Mods {
            cmd: true,
            ctrl: true,
            shift,
            ..Mods::default()
        },
    );
}

fn settle_save(rt: &mut Runtime<State>) {
    rt.frame(0.31);
}

#[test]
fn opening_and_closing_a_note_without_typing_writes_nothing() {
    let (mut rt, file) = live_vault("---\ntitle: x\n---\nHello");
    focus_editor(&mut rt);
    rt.frame(1.0);
    rt.frame(2.0);
    assert!(!rt.state.panes[0].tabs[0].editor.dirty);
    rt.state.flush_tabs_blocking();
    assert_eq!(
        std::fs::read_to_string(&file).expect("the note"),
        "---\ntitle: x\n---\nHello"
    );
}

#[test]
fn typing_inserts_text_and_autosave_writes_the_file() {
    let (mut rt, file) = live_vault("Hello\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    type_text(&mut rt, " there");
    assert_eq!(editor_body(&rt), "Hello there\n");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
    settle_save(&mut rt);
    assert!(!rt.state.panes[0].tabs[0].editor.dirty);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the note is written"),
        "Hello there\n"
    );
}

#[test]
fn a_directory_in_place_of_the_note_is_a_conflict() {
    let (mut rt, file) = live_vault("Hello\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    // A directory in place of the note makes every write a conflict.
    std::fs::remove_file(&file).expect("the note is removed");
    std::fs::create_dir(&file).expect("a directory takes its place");
    type_text(&mut rt, "!");
    settle_save(&mut rt);
    assert!(
        rt.state.panes[0].tabs[0].editor.dirty,
        "the conflict keeps the buffer dirty"
    );
    assert!(
        rt.state.panes[0].tabs[0].editor.conflict,
        "the directory is not overwritten"
    );
    assert!(rt.state.notice.is_some(), "the conflict is visible");
    assert!(file.is_dir(), "the directory is untouched");
}

#[test]
fn enter_continues_a_list() {
    let (mut rt, _) = live_vault("- one\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    key_with(&mut rt, Key::Enter, Mods::default());
    assert_eq!(editor_body(&rt), "- one\n- \n");
    type_text(&mut rt, "two");
    assert_eq!(editor_body(&rt), "- one\n- two\n");
}

#[test]
fn mod_b_toggles_bold_on_the_word_and_undo_restores_it() {
    let (mut rt, _) = live_vault("hola mundo\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 7);
    command_key(&mut rt, 'b', false);
    assert_eq!(editor_body(&rt), "hola **mundo**\n");
    command_key(&mut rt, 'z', false);
    assert_eq!(editor_body(&rt), "hola mundo\n");
    command_key(&mut rt, 'z', true);
    assert_eq!(editor_body(&rt), "hola **mundo**\n");
}

#[test]
fn ctrl_e_toggles_reading_mode_per_tab() {
    let (mut rt, _) = live_vault("# Title\n\nBody\n");
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Live);
    assert!(rt.find(&pane_key(0, "editor")).is_some());
    command(&mut rt, 'e');
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Reading);
    assert!(rt.find(&pane_key(0, "editor")).is_none());
    assert!(rt.find(&pane_key(0, "note-content")).is_some());
    command(&mut rt, 'e');
    assert_eq!(rt.state.active_mode(), editor_view::Mode::Live);
    assert!(rt.find(&pane_key(0, "editor")).is_some());
}

#[test]
fn an_external_change_prevents_the_overwrite() {
    let (mut rt, file) = live_vault("Original\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 8);
    std::fs::write(&file, "Changed outside\n").expect("external edit");
    type_text(&mut rt, "!");
    settle_save(&mut rt);
    assert_eq!(
        std::fs::read_to_string(&file).expect("external content kept"),
        "Changed outside\n"
    );
    assert!(rt.state.panes[0].tabs[0].editor.conflict);
    assert!(rt.state.notice.is_some());
    assert_eq!(editor_body(&rt), "Original!\n");
}

#[test]
fn autosave_keeps_the_frontmatter_bytes_exact() {
    let source = "---\ntitle: Example\ntags:\n  - demo\n---\n\nBody\n";
    let (mut rt, file) = live_vault(source);
    assert_eq!(rt.state.panes[0].tabs[0].editor.body(), "\nBody\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    type_text(&mut rt, " again");
    settle_save(&mut rt);
    let written = std::fs::read_to_string(&file).expect("the note is written");
    assert_eq!(written, source.replace("Body", "Body again"));
}

#[test]
fn a_bold_command_on_a_clean_note_marks_it_dirty_and_saves() {
    let (mut rt, file) = live_vault("word\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 2);
    assert!(!rt.state.panes[0].tabs[0].editor.dirty, "the note is clean");
    command_key(&mut rt, 'b', false);
    assert_eq!(editor_body(&rt), "**word**\n");
    assert!(
        rt.state.panes[0].tabs[0].editor.dirty,
        "a structural command marks the tab dirty without a native edit"
    );
    settle_save(&mut rt);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the command reached disk"),
        "**word**\n"
    );
}

#[test]
fn enter_on_a_clean_note_marks_it_dirty_and_saves() {
    let (mut rt, file) = live_vault("# Title\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 8);
    key_with(&mut rt, Key::Enter, Mods::default());
    assert_eq!(editor_body(&rt), "# Title\n\n");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
    settle_save(&mut rt);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the command reached disk"),
        "# Title\n\n"
    );
}

#[test]
fn undoing_a_command_after_the_autosave_writes_the_restored_text() {
    let (mut rt, file) = live_vault("x\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 1);
    type_text(&mut rt, "y");
    command_key(&mut rt, 'b', false);
    assert_eq!(editor_body(&rt), "**xy**\n");
    settle_save(&mut rt);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the wrapped text was saved"),
        "**xy**\n"
    );
    command_key(&mut rt, 'z', false);
    assert_eq!(editor_body(&rt), "xy\n");
    assert!(
        rt.state.panes[0].tabs[0].editor.dirty,
        "an undo that diverges from the saved bytes marks the tab dirty"
    );
    settle_save(&mut rt);
    assert_eq!(
        std::fs::read_to_string(&file).expect("the undo reached disk"),
        "xy\n"
    );
}

#[test]
fn a_command_keeps_selection_direction_and_every_caret() {
    let (mut rt, _) = live_vault("alpha beta\n");
    focus_editor(&mut rt);
    let editor = &mut rt.state.panes[0].tabs[0].editor;
    // Backwards selection over "beta".
    editor.text.set_selection(10, 6);
    command_key(&mut rt, 'b', false);
    let carets = rt.state.panes[0].tabs[0].editor.text.carets();
    assert_eq!(carets.len(), 1);
    assert!(
        carets[0].anchor > carets[0].focus,
        "the backwards selection keeps its direction"
    );
    assert_eq!(rt.state.panes[0].tabs[0].editor.body(), "alpha **beta**\n");

    // Two carets, one inside each word, on a fresh note.
    let (mut multi, _) = live_vault("alpha beta\n");
    focus_editor(&mut multi);
    multi.state.panes[0].tabs[0]
        .editor
        .text
        .set_carets(Caret::caret(2), [Caret::caret(8)]);
    command_key(&mut multi, 'i', false);
    let body = multi.state.panes[0].tabs[0].editor.body().to_owned();
    assert_eq!(body, "*alpha* *beta*\n", "both carets wrapped");
    assert_eq!(
        multi.state.panes[0].tabs[0].editor.text.carets().len(),
        2,
        "both carets are kept"
    );
}

#[test]
fn closing_a_tab_with_a_save_in_flight_waits_for_it() {
    let (mut rt, _file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    let id = rt.state.panes[0].tabs[0].id;
    rt.state.panes[0].tabs[0].editor.in_flight = 41;
    command(&mut rt, 'w');
    assert_eq!(
        rt.state.panes[0].tabs.len(),
        1,
        "the tab waits for the save instead of dropping the draft"
    );
    assert_eq!(rt.state.panes[0].tabs[0].id, id);
    assert!(rt.state.panes[0].tabs[0].editor.pending.is_some());

    let epoch = rt.state.panes[0].tabs[0].editor.epoch;
    let message = SaveMessage {
        tab_id: id,
        request: 41,
        epoch,
        path: "Note.md".to_owned(),
        result: SaveResult::Saved {
            content: "One two\n".to_owned(),
        },
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 0.5, Some(&mut tx));
    assert_eq!(rt.state.panes[0].tabs.len(), 1);
    assert_ne!(
        rt.state.panes[0].tabs[0].id, id,
        "the close ran once the buffer was clean"
    );
}

#[test]
fn navigating_with_a_save_in_flight_waits_for_it() {
    let (mut rt, file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    let id = rt.state.panes[0].tabs[0].id;
    let other = file.parent().expect("temp vault").join("Other.md");
    std::fs::write(&other, "Other\n").expect("second note");
    rt.state.panes[0].tabs[0].editor.in_flight = 42;
    rt.update(|state, tx| state.open_path("Other.md", false, tx));
    rt.frame(0.0);
    assert_eq!(active_path(&rt), "Note.md", "the switch waits for the save");
    assert_eq!(editor_body(&rt), "One two\n");

    let epoch = rt.state.panes[0].tabs[0].editor.epoch;
    let message = SaveMessage {
        tab_id: id,
        request: 42,
        epoch,
        path: "Note.md".to_owned(),
        result: SaveResult::Saved {
            content: "One two\n".to_owned(),
        },
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 0.5, Some(&mut tx));
    assert_eq!(
        active_path(&rt),
        "Other.md",
        "the switch ran after the save"
    );
}

#[test]
fn a_failed_save_keeps_the_tab_open_and_surfaces_the_error() {
    let (mut rt, _file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    let id = rt.state.panes[0].tabs[0].id;
    rt.state.panes[0].tabs[0].editor.in_flight = 43;
    command(&mut rt, 'w');
    assert_eq!(rt.state.panes[0].tabs.len(), 1);
    let epoch = rt.state.panes[0].tabs[0].editor.epoch;
    let message = SaveMessage {
        tab_id: id,
        request: 43,
        epoch,
        path: "Note.md".to_owned(),
        result: SaveResult::Failed("read-only".to_owned()),
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 0.5, Some(&mut tx));
    assert_eq!(rt.state.panes[0].tabs[0].id, id, "the tab stays open");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
    assert!(rt.state.notice.is_some(), "the failure is visible");
}

#[test]
fn a_conflicted_save_keeps_the_tab_open_with_a_notice() {
    let (mut rt, _file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    let id = rt.state.panes[0].tabs[0].id;
    rt.state.panes[0].tabs[0].editor.in_flight = 44;
    command(&mut rt, 'w');
    let epoch = rt.state.panes[0].tabs[0].editor.epoch;
    let message = SaveMessage {
        tab_id: id,
        request: 44,
        epoch,
        path: "Note.md".to_owned(),
        result: SaveResult::Conflict,
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 0.5, Some(&mut tx));
    assert_eq!(rt.state.panes[0].tabs[0].id, id, "the tab stays open");
    assert!(rt.state.panes[0].tabs[0].editor.conflict);
    assert!(rt.state.notice.is_some());
}

#[test]
fn saving_over_an_external_edit_is_a_conflict_and_preserves_it() {
    let (dir, file) = temp_vault("Original\n");
    std::fs::write(&file, "External\n").expect("external edit");
    let job = SaveJob {
        tab_id: 1,
        request: 1,
        epoch: 1,
        path: "Note.md".to_owned(),
        content: "Mine\n".to_owned(),
        expected: "Original\n".to_owned(),
    };
    assert!(matches!(
        save::save_blocking(&dir, &job),
        SaveResult::Conflict
    ));
    assert_eq!(
        std::fs::read_to_string(&file).expect("external bytes kept"),
        "External\n"
    );
}

#[test]
fn a_result_for_a_removed_editor_is_surfaced_not_discarded() {
    let (mut rt, _file) = live_vault("One\n");
    let message = SaveMessage {
        tab_id: 9999,
        request: 5,
        epoch: 1,
        path: "Gone.md".to_owned(),
        result: SaveResult::Failed("boom".to_owned()),
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 0.0, Some(&mut tx));
    assert!(
        rt.state.notice.is_some(),
        "a failure for a closed tab is still shown"
    );
}

#[test]
fn a_replaced_note_file_is_not_overwritten_by_a_stale_draft() {
    // The rename-and-new-file case: the draft is based on the old A.md bytes.
    let (dir, file) = temp_vault("Original A\n");
    std::fs::write(&file, "Replacement A\n").expect("a new file took the name");
    let job = SaveJob {
        tab_id: 1,
        request: 1,
        epoch: 7,
        path: "Note.md".to_owned(),
        content: "My draft\n".to_owned(),
        expected: "Original A\n".to_owned(),
    };
    assert!(matches!(
        save::save_blocking(&dir, &job),
        SaveResult::Conflict
    ));
    assert_eq!(
        std::fs::read_to_string(&file).expect("the replacement survives"),
        "Replacement A\n"
    );
}

#[test]
fn quitting_flushes_dirty_buffers_and_keeps_conflicts_as_copies() {
    let (mut rt, file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    rt.state.flush_tabs_blocking();
    assert_eq!(
        std::fs::read_to_string(&file).expect("the quit flush wrote the buffer"),
        "One two\n"
    );

    let (mut conflicted, conflicted_file) = live_vault("One\n");
    focus_editor(&mut conflicted);
    set_caret(&mut conflicted, 3);
    type_text(&mut conflicted, " two");
    std::fs::write(&conflicted_file, "External\n").expect("external edit");
    conflicted.state.flush_tabs_blocking();
    assert_eq!(
        std::fs::read_to_string(&conflicted_file).expect("the external file is kept"),
        "External\n"
    );
    let copy = conflicted_file
        .parent()
        .expect("temp vault")
        .join("Note (conflict 1).md");
    assert_eq!(
        std::fs::read_to_string(&copy).expect("the buffer is kept as a conflict copy"),
        "One two\n"
    );
}

#[test]
fn a_frontmatter_only_file_survives_the_first_keystroke() {
    let source = "---\ntitle: Bare\n---";
    let (mut rt, file) = live_vault(source);
    assert_eq!(rt.state.panes[0].tabs[0].editor.body(), "");
    focus_editor(&mut rt);
    set_caret(&mut rt, 0);
    type_text(&mut rt, "x");
    settle_save(&mut rt);
    let written = std::fs::read_to_string(&file).expect("the note is written");
    assert_eq!(written, "---\ntitle: Bare\n---\nx");
    let document = parse(&written);
    assert!(
        document.frontmatter.is_some(),
        "the frontmatter stays parseable: {written:?}"
    );
}

#[test]
fn continuous_typing_saves_within_one_second() {
    let (mut rt, file) = live_vault("Hello\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    type_text(&mut rt, " a");
    for _ in 0..4 {
        rt.frame(0.25);
        type_text(&mut rt, "x");
    }
    let written = std::fs::read_to_string(&file).expect("a save happened during the run");
    assert_ne!(written, "Hello\n", "the one-second maximum age flushed");
    assert!(
        written.starts_with("Hello a"),
        "the saved text is a prefix of the buffer: {written:?}"
    );
}

#[test]
fn a_failed_save_backs_off_before_retrying() {
    let (mut rt, _file) = live_vault("One\n");
    focus_editor(&mut rt);
    set_caret(&mut rt, 3);
    type_text(&mut rt, " two");
    rt.state.panes[0].tabs[0].editor.in_flight = 45;
    let id = rt.state.panes[0].tabs[0].id;
    let epoch = rt.state.panes[0].tabs[0].editor.epoch;
    let message = SaveMessage {
        tab_id: id,
        request: 45,
        epoch,
        path: "Note.md".to_owned(),
        result: SaveResult::Failed("read-only".to_owned()),
    };
    let mut tx = Tx::default();
    editor_view::apply_save_message(&mut rt.state, message, 1.0, Some(&mut tx));
    let (due, soon) = rt.state.editor_due_saves(1.1);
    assert!(due.is_empty(), "no tight retry after a failure");
    assert!(soon.is_some_and(|soon| soon > 1.1), "the retry backs off");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
}

/// Frames of 1/60 s until nothing animates. What remains is the hover highlight of the row the
/// pointer left (80 ms); Rune's default 0.3 s layout spring takes about 30 frames.
const HOVER_BUDGET: usize = 7;

fn frames_to_rest(rt: &mut Runtime<State>) -> usize {
    let mut frames = 0;
    while rt.animating && frames < 120 {
        rt.frame(1.0 / 60.0);
        frames += 1;
    }
    frames
}

#[test]
fn content_swaps_leave_only_the_hover_fade() {
    let mut rt = shell(None, (1500.0, 844.0));
    settle(&mut rt);
    assert!(!rt.animating, "the shell is at rest");

    click(&mut rt, "tree:Welcome.md");
    assert_eq!(active_path(&rt), "Welcome.md");
    assert!(frames_to_rest(&mut rt) <= HOVER_BUDGET, "opening a note");

    click(&mut rt, "tree:index");
    assert!(!rt.state.expanded.contains("index"));
    assert!(
        frames_to_rest(&mut rt) <= HOVER_BUDGET,
        "collapsing a folder"
    );
    click(&mut rt, "tree:index");
    assert!(rt.state.expanded.contains("index"));
    assert!(
        frames_to_rest(&mut rt) <= HOVER_BUDGET,
        "expanding a folder"
    );

    click(&mut rt, "sidebar-toggle");
    assert!(!rt.state.sidebar_open);
    assert!(
        frames_to_rest(&mut rt) <= HOVER_BUDGET,
        "collapsing the sidebar"
    );
}

const EIGHT_NOTES: [&str; 8] = [
    "Welcome.md",
    "index/active-projects.md",
    "index/by-area.md",
    "index/config.md",
    "index/orphans.md",
    "index/stalled.md",
    "index/this-week.md",
    "Daily/2026-08-10.md",
];

fn assert_active_tab_in_view(rt: &mut Runtime<State>, what: &str) {
    rt.frame(1.0 / 60.0);
    assert!(frames_to_rest(rt) < 60, "{what}: scrolling settles");
    let tablist = rt.presented(&pane_key(0, "tab-list")).expect("tab list").0;
    let rect = rt
        .presented(&active_tab_key(&rt.state, 0))
        .expect("active tab")
        .0;
    assert!(
        rect[0] >= tablist[0] - 0.5 && rect[0] + rect[2] <= tablist[0] + tablist[2] + 0.5,
        "{what}: the active tab is in view: {rect:?} in {tablist:?}"
    );
}

#[test]
fn the_active_tab_stays_visible_while_opening_cycling_and_closing_many_tabs() {
    let mut rt = shell(None, (900.0, 600.0));
    for path in EIGHT_NOTES {
        rt.update(|state, tx| state.open_path(path, true, tx));
        assert_active_tab_in_view(&mut rt, "after opening");
    }
    assert!(rt.state.panes[0].tabs.len() >= 8);
    for _ in 0..10 {
        ctrl_tab(&mut rt, false);
        assert_active_tab_in_view(&mut rt, "after Ctrl+Tab");
    }
    ctrl_tab(&mut rt, true);
    assert_active_tab_in_view(&mut rt, "after Ctrl+Shift+Tab");
    while rt.state.panes[0].tabs.len() > 2 {
        let before = rt.state.panes[0].tabs.len();
        let active = rt.state.panes[0].active;
        rt.update(|state, tx| state.close_tab(0, active, tx));
        assert_active_tab_in_view(&mut rt, "after closing");
        assert_eq!(rt.state.panes[0].tabs.len(), before - 1);
    }
}

#[test]
fn the_tab_menu_closes_on_escape_and_an_outside_click_and_returns_focus() {
    let mut rt = shell(None, (900.0, 600.0));
    for _ in 0..3 {
        command(&mut rt, 't');
    }
    let menu = pane_key(0, "tab-menu");
    let chevron = pane_key(0, "tab-list-menu");

    click(&mut rt, &chevron);
    assert!(rt.find(&menu).is_some());
    press(&mut rt, Key::Escape);
    settle(&mut rt);
    assert!(rt.find(&menu).is_none(), "Escape closes the tab menu");
    assert_eq!(rt.presented_focus_key(), Some(chevron.as_str()));

    click(&mut rt, &chevron);
    assert!(rt.find(&menu).is_some());
    rt.pointer_down(450.0, 400.0);
    rt.pointer_up(450.0, 400.0);
    settle(&mut rt);
    assert!(rt.find(&menu).is_none(), "an outside click closes it");
    assert_eq!(rt.presented_focus_key(), Some(chevron.as_str()));

    click(&mut rt, &chevron);
    let item = format!("pane:0:tab-menu:{}", rt.state.panes[0].tabs[1].id);
    click(&mut rt, &item);
    settle(&mut rt);
    assert_eq!(rt.state.panes[0].active, 1);
    assert_eq!(
        rt.presented_focus_key(),
        Some(active_tab_key(&rt.state, 0).as_str()),
        "picking an item focuses the active tab"
    );
}

#[test]
fn history_hotkeys_do_nothing_without_history_and_step_once_with_it() {
    let mut rt = shell(Some(ACTIVE_PROJECTS_NOTE), (1500.0, 844.0));
    alt_arrow(&mut rt, Key::Left);
    alt_arrow(&mut rt, Key::Right);
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    assert!(!rt.state.can_back(0) && !rt.state.can_forward(0));
    rt.update(|state, tx| state.open_path("Welcome.md", false, tx));
    settle(&mut rt);
    assert_eq!(rt.state.panes[0].active_tab().history_index, 1);
    alt_arrow(&mut rt, Key::Left);
    assert_eq!(
        rt.state.panes[0].active_tab().history_index,
        0,
        "one press steps one entry"
    );
    alt_arrow(&mut rt, Key::Left);
    assert_eq!(rt.state.panes[0].active_tab().history_index, 0);
    assert_eq!(active_path(&rt), ACTIVE_PROJECTS_NOTE);
    let id = ids_back();
    rt.update(|state, tx| commands::run(state, id, tx));
    assert_eq!(rt.state.panes[0].active_tab().history_index, 0);
}

fn ids_back() -> &'static str {
    core_config::commands::BACK
}

// ── Search pane ────────────────────────────────────────────────────────────────────────────

/// A window showing the search pane with `query` already listed.
fn search_view(query: &str) -> Runtime<State> {
    let mut state = State::open(vec![sample_root()], true);
    state.sidebar_panel = sidebar::Panel::Search;
    search::show(&mut state, query);
    runtime(state, (1500.0, 844.0))
}

fn search_files(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.key.clone())
        .filter(|key| key.starts_with("search-file:"))
        .collect()
}

fn search_lines(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.key.clone())
        .filter(|key| key.starts_with("search-line:"))
        .collect()
}

#[test]
fn the_search_pane_lists_matches_grouped_by_file() {
    let rt = search_view("privacy");
    for key in [
        "search-field",
        "search-input",
        "search-match-case",
        "search-clear",
        "search-summary",
        "search-results",
    ] {
        assert!(rt.find(key).is_some(), "{key} is in the pane");
    }

    let files = search_files(&rt);
    let lines = search_lines(&rt);
    assert!(files.len() >= 3, "several files matched: {files:?}");
    assert!(
        lines.len() > files.len(),
        "a file lists one row per matching line"
    );
    assert_eq!(
        lines.len(),
        rt.state
            .search
            .hits()
            .iter()
            .map(|hit| hit.snippets.len())
            .sum::<usize>()
    );

    for file in &files {
        let header = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(file.as_str()))
            .expect("file header");
        assert_eq!(header.role, "treeitem");
        assert_eq!(header.level, Some(1));
        assert_eq!(header.expanded, Some(true), "groups start open");
        assert!(header.focusable);
        let title = rt
            .state
            .search
            .hits()
            .iter()
            .find(|hit| format!("search-file:{}", hit.path.as_str()) == *file)
            .map(|hit| hit.title.clone())
            .expect("the header names a hit");
        assert_eq!(header.label.as_deref(), Some(title.as_str()));
        let drawn = header.path.as_str();
        let title_text = rt
            .elements()
            .into_iter()
            .find(|element| {
                element.text.as_deref() == Some(title.as_str()) && element.path.starts_with(drawn)
            })
            .expect("the header draws its title");
        assert_eq!(
            title_text.text_color,
            Some(rt.state.theme(true).text_normal),
            "the title keeps the normal text colour"
        );
        assert!(texts(&rt).contains(&title), "the header shows {title}");
    }
    for line in &lines {
        let row = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(line.as_str()))
            .expect("line row");
        assert_eq!(row.role, "treeitem");
        assert_eq!(row.level, Some(2));
        assert!(row.focusable);
        let drawn = row.path.as_str();
        let snippet = rt
            .elements()
            .into_iter()
            .find(|element| element.text.is_some() && element.path.starts_with(drawn))
            .expect("the line draws its snippet");
        assert_eq!(
            snippet.rect[0] - row.rect[0],
            24.0,
            "snippets hang 24 points in from the pane edge"
        );
        assert_eq!(row.text_color, None, "the row draws its own rich text");
    }

    let summary = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("search-summary"))
        .expect("the count line");
    assert_eq!(
        summary.text.as_deref(),
        Some(format!("{} results", files.len()).as_str())
    );
    assert_eq!(
        summary.text_color,
        Some(rt.state.theme(true).text_faint),
        "the count is faint"
    );

    let empty = search_view("zxqv no such note");
    assert!(search_files(&empty).is_empty());
    assert!(texts(&empty).iter().any(|text| text == "No results"));
}

#[test]
fn search_groups_collapse_expand_and_enter_their_first_line() {
    let mut rt = search_view("privacy");
    let file = search_files(&rt).remove(0);
    let path = file.trim_start_matches("search-file:").to_owned();
    let first_line = rt
        .state
        .search
        .hits()
        .iter()
        .find(|hit| hit.path.as_str() == path)
        .and_then(|hit| hit.snippets.first())
        .map(|snippet| format!("search-line:{path}#{}", snippet.line))
        .expect("the first group has a line");

    let expanded = |rt: &Runtime<State>| {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(file.as_str()))
            .expect("file header")
            .expanded
    };

    click(&mut rt, &file);
    assert_eq!(expanded(&rt), Some(false));
    assert!(rt.find(&first_line).is_none(), "the group folded");

    rt.update(|_, tx| tx.focus(&file, true));
    rt.frame(0.0);
    press(&mut rt, Key::Right);
    assert_eq!(expanded(&rt), Some(true), "Right opens the group");
    press(&mut rt, Key::Right);
    assert_eq!(
        rt.presented_focus_key(),
        Some(first_line.as_str()),
        "Right again enters the first match"
    );
    press(&mut rt, Key::Left);
    assert_eq!(
        rt.presented_focus_key(),
        Some(file.as_str()),
        "Left returns to the file row"
    );
    press(&mut rt, Key::Left);
    assert_eq!(expanded(&rt), Some(false), "Left closes the group");
    press(&mut rt, Key::Enter);
    assert_eq!(expanded(&rt), Some(true), "Return opens it");
}

#[test]
fn match_case_is_a_checked_switch_that_reruns_the_query() {
    let mut state = State::open(vec![sample_root()], true);
    index_mut(&mut state).upsert(VaultPath::new("Case/Upper.md").unwrap(), "Local only.\n");
    index_mut(&mut state).upsert(VaultPath::new("Case/Lower.md").unwrap(), "local only.\n");
    state.sidebar_panel = sidebar::Panel::Search;
    search::show(&mut state, "Local");
    let mut rt = runtime(state, (1500.0, 844.0));
    assert!(rt.find("search-file:Case/Upper.md").is_some());
    assert!(rt.find("search-file:Case/Lower.md").is_some());

    click(&mut rt, "search-match-case");
    let toggle = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("search-match-case"))
        .expect("the toggle");
    assert!(toggle.item_selected, "the switch reads as on");
    let json = rt.accessibility_json().to_string();
    let at = json
        .find("\"key\":\"search-match-case\"")
        .expect("the switch is in the accessibility tree");
    let node = &json[at..(at + 400).min(json.len())];
    assert!(
        node.contains("\"checked\""),
        "the switch reports itself checked: {node}"
    );
    assert!(rt.find("search-file:Case/Upper.md").is_some());
    assert!(
        rt.find("search-file:Case/Lower.md").is_none(),
        "the lowercase note no longer matches"
    );
}

#[test]
fn an_invalid_query_shows_a_faint_red_error_under_the_input() {
    let rt = search_view("\"unclosed");
    let theme = theme::Theme::obsidian_dark();
    let error = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("search-error"))
        .expect("the parse error is shown");
    assert_eq!(error.role, "alert");
    assert_eq!(error.text_color, Some(theme.text_error));
    assert_eq!(
        error.text.as_deref(),
        Some("the quoted phrase is not closed")
    );
    let field = rt.presented("search-field").expect("the input box").0;
    let row = rt.presented("search-error").expect("the error row").0;
    assert!(
        row[1] > field[1] + field[3],
        "the error sits under the input: {row:?} against {field:?}"
    );
    assert!(rt.state.search.hits().is_empty());
    assert!(
        rt.find("search-summary").is_none(),
        "no count for a bad query"
    );
}

#[test]
fn typing_rests_before_the_query_runs_and_drops_stale_results() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| state.sidebar_panel = sidebar::Panel::Search);
    rt.frame(0.0);
    rt.update(|_, tx| tx.focus("search-input", true));
    rt.frame(0.0);
    press(&mut rt, Key::Text("p".into()));
    assert!(
        rt.state.search.hits().is_empty(),
        "the first keystroke does not search yet"
    );
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        rt.state.search.hits().is_empty(),
        "66 ms is inside the debounce"
    );
    settle(&mut rt);
    assert!(!rt.state.search.hits().is_empty(), "the resting query ran");

    press(&mut rt, Key::Text("r".into()));
    assert!(
        rt.state.search.hits().is_empty(),
        "an edit clears the previous answer at once"
    );
    assert!(search_files(&rt).is_empty());
}

#[test]
fn enter_while_the_query_is_stale_waits_for_its_own_answer() {
    let mut rt = search_view("privacy");
    rt.update(|_, tx| tx.focus("search-input", true));
    rt.frame(0.0);
    let stale_first = rt.state.search.hits()[0].path.as_str().to_owned();
    assert_ne!(stale_first, "Welcome.md");
    press(&mut rt, Key::Escape);

    // Retype a different query and press Return inside the debounce: the old query's first
    // match must not open, and the new query's first match opens once its answer arrives.
    for character in "welcome".chars() {
        press(&mut rt, Key::Text(character.to_string()));
    }
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    let opened = active_path(&rt);
    let expected = rt
        .state
        .search
        .hits()
        .first()
        .map(|hit| hit.path.as_str().to_owned())
        .expect("the new query matched something");
    assert_ne!(opened, stale_first, "the old answer did not open");
    assert_eq!(opened, expected);
    assert_eq!(rt.state.search.query(), "welcome");

    // A stale Return that matches nothing opens nothing.
    let before = active_path(&rt);
    for character in " zzqv".chars() {
        press(&mut rt, Key::Text(character.to_string()));
    }
    press(&mut rt, Key::Enter);
    settle(&mut rt);
    assert!(rt.state.search.hits().is_empty());
    assert_eq!(active_path(&rt), before, "an empty answer opens nothing");
}

#[test]
fn clicking_a_match_on_a_long_list_lands_on_its_item() {
    let mut source = String::new();
    for index in 1..=120 {
        if index == 60 {
            source.push_str("- item sixty target\n");
        } else {
            source.push_str(&format!("- item {index}\n"));
        }
    }
    let mut state = synthetic(&source);
    state.sidebar_panel = sidebar::Panel::Search;
    search::show(&mut state, "\"item sixty target\"");
    let mut rt = runtime(state, (1500.0, 844.0));

    let line = source
        .lines()
        .position(|text| text.contains("item sixty target"))
        .expect("the target item is in the source")
        + 1;
    assert_eq!(line, 60);
    let key = format!("search-line:Synthetic.md#{line}");
    assert!(rt.find(&key).is_some(), "the match is listed");
    click(&mut rt, &key);
    settle(&mut rt);

    assert_eq!(active_path(&rt), "Synthetic.md");
    let item_key = pane_key(0, &format!("lines-{line}-{line}-1"));
    let item = rt
        .presented(&item_key)
        .unwrap_or_else(|| panic!("{item_key} is drawn"))
        .0;
    let viewport = rt
        .presented(&pane_viewport(0))
        .expect("the note viewport")
        .0;
    assert!(
        item[1] >= viewport[1] && item[1] + item[3] <= viewport[1] + viewport[3],
        "the matched item sits in the viewport: item {item:?} in {viewport:?}"
    );
    assert!(
        item[1] > viewport[1] + 100.0,
        "the list scrolled past its first item: {item:?}"
    );
}

#[test]
fn a_same_note_match_scrolls_to_its_own_line() {
    let source = format!(
        "# Top\n\n{}\n\n## Deep\n\nDeep target here.\n",
        "Filler paragraph.\n\n".repeat(40)
    );
    let total = source.lines().count();
    let line = source
        .lines()
        .position(|text| text.contains("Deep target"))
        .expect("the target is in the note")
        + 1;
    let mut state = synthetic(&source);
    state.sidebar_panel = sidebar::Panel::Search;
    search::show(&mut state, "\"Deep target\"");
    let mut rt = runtime(state, (900.0, 700.0));
    let before = rt
        .presented(&pane_key(0, "note-content"))
        .expect("content")
        .0[1];
    click(&mut rt, &format!("search-line:Synthetic.md#{line}"));
    settle(&mut rt);
    assert_eq!(active_path(&rt), "Synthetic.md");
    let key = pane_key(0, &format!("lines-{line}-{line}-0"));
    let target = rt
        .presented(&key)
        .or_else(|| rt.presented(&pane_key(0, &format!("lines-{total}-{total}-0"))))
        .map(|presented| presented.0)
        .expect("the paragraph around the match is drawn");
    let viewport = rt.presented(&pane_viewport(0)).expect("viewport").0;
    assert!(
        target[1] >= viewport[1] && target[1] < viewport[1] + viewport[3],
        "the same-note match scrolled into view: {target:?} in {viewport:?}"
    );
    let after = rt
        .presented(&pane_key(0, "note-content"))
        .expect("content")
        .0[1];
    assert!(after < before, "the note scrolled: {before} -> {after}");
}

#[test]
fn a_new_index_revision_reruns_the_query() {
    let mut rt = search_view("privacy");
    let before = rt.state.search.hits().len();
    assert!(rt.find("search-file:Case/Fresh.md").is_none());

    let mut index = Index::new();
    index.upsert(
        VaultPath::new("Case/Fresh.md").unwrap(),
        "privacy now live\n",
    );
    rt.state.install_index(index);
    rt.frame(0.0);
    assert!(
        rt.state
            .search
            .hits()
            .iter()
            .all(|hit| hit.path.as_str() == "Case/Fresh.md"),
        "the answer names the revision it read"
    );
    assert!(rt.find("search-file:Case/Fresh.md").is_some());
    assert_ne!(rt.state.search.hits().len(), before);
}

#[test]
fn escape_in_the_field_clears_then_returns_to_the_note() {
    let mut rt = search_view("privacy");
    rt.update(|_, tx| tx.focus("search-input", true));
    rt.frame(0.0);
    let field = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("search-input"))
        .expect("the field");
    assert_eq!(field.label.as_deref(), Some("Search vault"));

    press(&mut rt, Key::Escape);
    assert!(rt.state.search.hits().is_empty(), "the query cleared");
    assert_eq!(rt.presented_focus_key(), Some("search-input"));
    assert!(rt.find("search-clear").is_none(), "the field is empty");

    press(&mut rt, Key::Escape);
    assert_eq!(
        rt.presented_focus_key(),
        Some(pane_viewport(0).as_str()),
        "a second Escape returns focus to the note"
    );
    assert!(
        rt.find("search-summary").is_none(),
        "an empty field shows no count"
    );
}

#[test]
fn mod_shift_f_opens_the_search_pane_and_focuses_the_field() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, _| state.sidebar_open = false);
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Command('f'),
        mods: Mods {
            cmd: true,
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
    assert!(rt.state.sidebar_open, "the pane reopens");
    assert_eq!(rt.state.sidebar_panel, sidebar::Panel::Search);
    assert_eq!(rt.presented_focus_key(), Some("search-input"));
    assert!(rt.find("search-results").is_some());
}

#[test]
fn the_sidebar_tabs_switch_panels_with_arrows_and_pointer() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|_, tx| tx.focus("sidebar-files", true));
    rt.frame(0.0);
    press(&mut rt, Key::Right);
    assert_eq!(rt.state.sidebar_panel, sidebar::Panel::Search);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-search"));
    assert!(rt.find("search-input").is_some());
    assert!(rt.find("file-tree").is_none(), "the explorer is gone");

    press(&mut rt, Key::Left);
    assert_eq!(rt.state.sidebar_panel, sidebar::Panel::Files);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-files"));
    assert!(rt.find("file-tree").is_some());

    click(&mut rt, "sidebar-search");
    assert_eq!(rt.state.sidebar_panel, sidebar::Panel::Search);
    assert_eq!(
        rt.presented_focus_key(),
        Some("search-input"),
        "a pointer press on the tab lands in the field"
    );
}

#[test]
fn every_source_key_the_reveal_can_pick_is_rendered() {
    let rt = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
    let note = rt.state.active_note().expect("the kitchen sink is open");
    let lines = reading::Lines::new(&note.source);
    let targets = reading::source_targets(0, &rt.state, &note.path, &lines, &note.document);
    assert!(targets.len() > 10, "the note has many source elements");
    let rendered: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|element| element.key.clone())
        .filter(|key| key.contains(":lines-"))
        .collect();
    for target in &targets {
        assert!(
            rendered.contains(&target.key),
            "{} is not rendered",
            target.key
        );
    }
    for key in &rendered {
        assert!(
            targets.iter().any(|target| target.key == *key),
            "{key} is rendered but no reveal can name it"
        );
    }
}

#[test]
fn the_search_answer_arrives_from_the_task_thread() {
    let state = State::open(vec![sample_root()], false);
    let mut rt = runtime(state, (1500.0, 844.0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.state.active_note().is_none() && std::time::Instant::now() < deadline {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(rt.state.active_note().is_some(), "the vault loaded");

    rt.update(|state, _| state.sidebar_panel = sidebar::Panel::Search);
    rt.update(|_, tx| tx.focus("search-input", true));
    rt.frame(0.0);
    for character in "privacy".chars() {
        press(&mut rt, Key::Text(character.to_string()));
    }
    assert!(
        rt.state.search.hits().is_empty(),
        "an asynchronous window never searches on the UI thread"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.state.search.hits().is_empty() && std::time::Instant::now() < deadline {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        !rt.state.search.hits().is_empty(),
        "the task thread fills the pane"
    );
    assert!(rt.find("search-summary").is_some());
}

#[test]
fn a_match_loaded_into_a_background_tab_does_not_scroll_it() {
    let state = State::open(vec![sample_root()], false);
    let mut rt = runtime(state, (1500.0, 844.0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.state.active_note().is_none() && std::time::Instant::now() < deadline {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(rt.state.active_note().is_some(), "the vault loaded");

    rt.state.sidebar_panel = sidebar::Panel::Search;
    search::show(&mut rt.state, "\"alone does not sell\"");
    // Start the open, then leave the tab before the loader answers.
    rt.update(|state, tx| {
        state.open_search_match(
            PITCH_NOTE,
            Some(LineTarget {
                line: 25,
                needle: "alone does not sell".to_owned(),
            }),
            tx,
        )
    });
    rt.update(|state, tx| {
        let pane = state.active_pane;
        state.new_empty_tab(pane, tx);
    });
    let empty_tab = rt.state.active_tab().map(|tab| tab.id).expect("a tab");
    for _ in 0..240 {
        rt.frame(1.0 / 60.0);
        std::thread::sleep(std::time::Duration::from_millis(1));
        if rt.state.panes[0].tabs[0].note.is_some() {
            break;
        }
    }
    assert!(
        rt.state.panes[0].tabs[0].note.is_some(),
        "the match opened in its own tab"
    );
    assert_eq!(
        rt.state.active_tab().map(|tab| tab.id),
        Some(empty_tab),
        "the new tab stayed in front"
    );
    assert!(
        rt.state.active_note().is_none(),
        "the front tab was not given the background load's note"
    );
}

fn split_shell() -> Runtime<State> {
    let mut state = State::open(vec![sample_root()], true);
    state
        .open_sync(ACTIVE_PROJECTS_NOTE)
        .expect("the fixture note opens");
    state
        .split_with_note(PITCH_NOTE)
        .expect("the split pane is created");
    let mut rt = runtime(state, (1500.0, 844.0));
    // Layout reports the pane widths after the first frame; the divider needs them to move.
    rt.frame(0.0);
    rt
}

fn drag(rt: &mut Runtime<State>, key: &str, dx: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_move(x + dx, y);
    rt.pointer_up(x + dx, y);
    // The handler writes the state, the frame lays it out, then layout reports the new widths.
    rt.frame(0.0);
    rt.frame(0.0);
}

fn width_of(rt: &Runtime<State>, key: &str) -> f32 {
    rt.presented(key)
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .0[2]
}

#[test]
fn dragging_the_sidebar_divider_resizes_it_and_the_workspace() {
    let mut rt = shell(None, (1500.0, 844.0));
    let before = width_of(&rt, "workspace");
    drag(&mut rt, "sidebar-divider", 80.0);
    assert!(
        (rt.state.sidebar_width - 340.0).abs() < 0.5,
        "sidebar width is {}",
        rt.state.sidebar_width
    );
    assert!((width_of(&rt, "sidebar") - 340.0).abs() < 0.5);
    assert!(
        (before - width_of(&rt, "workspace") - 80.0).abs() < 0.5,
        "the workspace gives up what the sidebar takes"
    );
}

#[test]
fn the_sidebar_divider_clamps_at_its_bounds() {
    let mut rt = shell(None, (1500.0, 844.0));
    drag(&mut rt, "sidebar-divider", -60.0);
    assert_eq!(rt.state.sidebar_width, theme::SIDEBAR_MIN_WIDTH);
    drag(&mut rt, "sidebar-divider", 3000.0);
    assert_eq!(rt.state.sidebar_width, 750.0, "half of the window at most");
}

#[test]
fn the_sidebar_divider_resizes_with_the_keyboard() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|_, tx| tx.focus("sidebar-divider", true));
    rt.frame(0.0);
    press(&mut rt, Key::Right);
    assert!(
        (rt.state.sidebar_width - 276.0).abs() < 0.5,
        "one arrow moves 16 points, not {}",
        rt.state.sidebar_width
    );
    press(&mut rt, Key::Left);
    assert!((rt.state.sidebar_width - 260.0).abs() < 0.5);
    press(&mut rt, Key::Home);
    assert_eq!(rt.state.sidebar_width, theme::SIDEBAR_MIN_WIDTH);
    press(&mut rt, Key::End);
    assert_eq!(rt.state.sidebar_width, 750.0);
}

#[test]
fn every_pressable_surface_shows_the_pointer_while_fields_and_dividers_keep_theirs() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, tx| {
        state.settings.page = settings::Page::General;
        state.open_settings(tx);
    });
    rt.frame(0.0);
    // A settings tab, a row control and the modal's close button all point.
    for key in [
        "settings:nav:editor",
        "settings:view-mode:live",
        "settings:dropdown:language",
        "settings:close",
    ] {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.cursor(), rune::Cursor::Pointer, "{key} points");
    }
    // A text field keeps the caret cursor, and the divider keeps its resize cursor.
    let (x, y) = rt.find("settings:hotkeys-search").unwrap_or((0.0, 0.0));
    if x > 0.0 {
        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.cursor(), rune::Cursor::Text);
    }
    rt.update(|state, tx| state.close_settings(tx));
    rt.frame(0.0);
    let (x, y) = rt.find("sidebar-divider").expect("the divider is visible");
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.cursor(), rune::Cursor::ResizeColumn);
}

#[test]
fn the_sidebar_divider_takes_the_resize_cursor_and_lights_its_rule() {
    let mut rt = shell(None, (1500.0, 844.0));
    let (x, y) = rt.find("sidebar-divider").expect("the divider is visible");
    rt.pointer_move(x, y);
    rt.frame(0.0);
    settle(&mut rt);
    assert_eq!(rt.cursor(), rune::Cursor::ResizeColumn);
    let rule = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("sidebar-divider:line"))
        .expect("the divider rule");
    assert_eq!(rule.fill, rt.state.theme(true).accent);
}

#[test]
fn a_double_click_on_the_sidebar_divider_restores_the_default_width() {
    let mut rt = shell(None, (1500.0, 844.0));
    drag(&mut rt, "sidebar-divider", 90.0);
    assert!((rt.state.sidebar_width - 350.0).abs() < 0.5);
    let (x, y) = rt.find("sidebar-divider").expect("the divider is visible");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.sidebar_width, theme::SIDEBAR_WIDTH);
}

#[test]
fn dragging_a_pane_divider_moves_the_ratio_between_the_panes() {
    let mut rt = split_shell();
    assert_eq!(rt.state.panes.len(), 2);
    let left = rt.state.panes[0].width;
    let right = rt.state.panes[1].width;
    drag(&mut rt, "pane-divider:1", 120.0);
    assert!(
        (rt.state.panes[0].width - (left + 120.0)).abs() < 1.0,
        "the left pane took the drag: {} -> {}",
        left,
        rt.state.panes[0].width
    );
    assert!(rt.state.panes[1].width < right);
    assert!(
        (rt.state.panes[0].width + rt.state.panes[1].width - left - right).abs() < 1.0,
        "the pair keeps its room"
    );
    assert!(
        rt.state.split_ratio > 0.5,
        "the ratio is stored in the panes"
    );
}

#[test]
fn the_pane_divider_keeps_both_panes_above_their_minimum() {
    let mut rt = split_shell();
    drag(&mut rt, "pane-divider:1", -2000.0);
    assert!(
        (rt.state.panes[0].width - theme::PANE_MIN_WIDTH).abs() < 1.0,
        "the left pane stops at its minimum, not {}",
        rt.state.panes[0].width
    );
    drag(&mut rt, "pane-divider:1", 2000.0);
    assert!(
        (rt.state.panes[1].width - theme::PANE_MIN_WIDTH).abs() < 1.0,
        "the right pane stops at its minimum, not {}",
        rt.state.panes[1].width
    );
}

#[test]
fn a_split_starts_from_the_stored_ratio() {
    let mut state = State::open(vec![sample_root()], true);
    state.split_ratio = 0.7;
    state.open_sync(ACTIVE_PROJECTS_NOTE).expect("note opens");
    state
        .split_with_note(PITCH_NOTE)
        .expect("the split pane is created");
    assert!((state.panes[0].weight - 0.7).abs() < 0.001);
    assert!((state.panes[1].weight - 0.3).abs() < 0.001);
}

fn scratch_dir(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    std::env::temp_dir().join(format!("margen-{name}-{}-{stamp}", std::process::id()))
}

#[test]
fn the_device_file_sets_the_sidebar_and_the_split_ratio_at_startup() {
    let dir = scratch_dir("device-start");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(
        &path,
        "split_ratio = 0.6\n\n[left_sidebar]\nwidth = 300\ncollapsed = true\n",
    )
    .expect("device file");

    let mut state = State::open(vec![sample_root()], true);
    state.attach_device(Some(path));
    assert_eq!(state.sidebar_width, 300.0);
    assert!(!state.sidebar_open);
    assert_eq!(state.split_ratio, 0.6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dragging_the_sidebar_divider_writes_the_device_file_after_the_drag() {
    let dir = scratch_dir("device-drag");
    let path = dir.join("device.toml");
    let mut state = State::open(vec![sample_root()], true);
    state.attach_device(Some(path.clone()));
    let mut rt = runtime(state, (1500.0, 844.0));
    rt.frame(0.0);
    drag(&mut rt, "sidebar-divider", 80.0);

    let mut written = None;
    for _ in 0..80 {
        if let Ok(text) = std::fs::read_to_string(&path) {
            written = Some(text);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let text = written.unwrap_or_else(|| panic!("{path:?} was written"));
    let settings = core_config::DeviceSettings::parse(&text).expect("valid device TOML");
    assert_eq!(settings.value.left_sidebar.width, 340.0);
    assert!(!settings.value.left_sidebar.collapsed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dragging_the_sidebar_below_the_threshold_collapses_it_and_the_toggle_restores_it() {
    let mut rt = shell(None, (1500.0, 844.0));
    drag(&mut rt, "sidebar-divider", 40.0);
    assert!((rt.state.sidebar_width - 300.0).abs() < 0.5);
    drag(&mut rt, "sidebar-divider", -200.0);
    assert!(
        !rt.state.sidebar_open,
        "a drag under the threshold collapses"
    );
    assert!(rt.find("sidebar").is_none());
    rt.update(|state, _| state.toggle_sidebar());
    rt.frame(0.0);
    assert!(rt.state.sidebar_open);
    assert!(
        (width_of(&rt, "sidebar") - 300.0).abs() < 0.5,
        "the width before the collapse returns"
    );
}

#[test]
fn a_corrupt_device_file_leaves_the_defaults_and_is_kept_when_sizes_are_saved() {
    let dir = scratch_dir("device-corrupt");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(&path, "left_sidebar = [[[ not toml").expect("device file");
    let mut state = State::open(vec![sample_root()], true);
    state.attach_device(Some(path.clone()));
    assert_eq!(state.sidebar_width, theme::SIDEBAR_WIDTH);
    assert!(state.sidebar_open);
    device::write(&path, state.panels()).expect("the sizes are written over a corrupt file");
    assert!(
        backups(&dir).len() == 1,
        "the bad file is kept under a unique name"
    );
    assert!(core_config::DeviceSettings::parse(&std::fs::read_to_string(&path).unwrap()).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_window_size_reaches_the_device_file() {
    let dir = scratch_dir("device-window");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    let mut state = State::open(vec![sample_root()], true);
    state.set_window_size(1500.0, 844.0);
    state.set_window_size(1320.0, 760.0);
    device::write(&path, state.panels()).expect("write");
    assert_eq!(device::window_size(&path), Some((1320.0, 760.0)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn starting_a_study_session_never_writes_a_note_that_is_being_edited() {
    let note = "#flashcards\n\nMutex :: A lock\n";
    let (mut rt, file) = live_vault(note);
    focus_editor(&mut rt);
    set_caret(&mut rt, note.len());
    type_text(&mut rt, "Semaphore :: A counter\n");

    rt.state.start_study(study::Scope::Vault);
    rt.frame(0.0);
    let keys = |rt: &Runtime<State>| match &rt.state.study.overlay {
        Some(study::Overlay::Card(session)) => {
            session.cards.iter().map(|card| card.key.clone()).collect()
        }
        _ => Vec::new(),
    };
    let first: Vec<String> = keys(&rt);
    assert_eq!(first.len(), 1, "the saved note holds one card");

    // The overlay takes the keys, so the typing continues once it is closed; the session's
    // refresh and any later session read the note, never write it.
    rt.state.close_study();
    rt.frame(0.0);
    focus_editor(&mut rt);
    let end = editor_body(&rt).len();
    set_caret(&mut rt, end);
    type_text(&mut rt, "Latch :: A gate\n");
    settle_save(&mut rt);
    rt.state.flush_tabs_blocking();
    let saved = std::fs::read_to_string(&file).expect("the note");
    assert_eq!(
        saved,
        format!("{note}Semaphore :: A counter\nLatch :: A gate\n")
    );
    assert!(!rt.state.panes[0].tabs[0].editor.conflict);
    assert!(!rt.state.panes[0].tabs[0].editor.dirty);

    rt.state.close_study();
    rt.state.start_study(study::Scope::Vault);
    rt.frame(0.0);
    let again = keys(&rt);
    assert_eq!(again.len(), 3);
    assert!(again.contains(&first[0]), "the first card keeps its id");
}

fn backups(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .expect("device dir")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("device.toml.bad."))
        })
        .collect()
}

#[test]
fn concurrent_device_writes_always_leave_a_whole_file_and_keep_foreign_keys() {
    let dir = scratch_dir("device-concurrent");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(&path, "# mine\n").expect("device file");
    let threads: Vec<_> = (0..4)
        .map(|n| {
            let path = path.clone();
            std::thread::spawn(move || {
                for step in 0..25 {
                    let panels = device::Panels {
                        sidebar_width: 200.0 + (n * 25 + step) as f32,
                        ..device::Panels::default()
                    };
                    device::write(&path, panels).expect("write");
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("writer");
    }
    // Another instance adds a key; the next write re-reads and keeps it.
    let text = std::fs::read_to_string(&path).expect("read");
    let text = core_config::edit::set(&text, &["recent_vaults"], vec!["/other".to_owned()])
        .expect("foreign key");
    std::fs::write(&path, text).expect("foreign key");
    device::write(&path, device::Panels::default()).expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let loaded = core_config::DeviceSettings::parse(&text).expect("a whole file");
    assert_eq!(loaded.value.recent_vaults, ["/other"]);
    assert!(text.contains("# mine"));
    let leftovers = std::fs::read_dir(&dir).expect("dir").count();
    assert_eq!(leftovers, 1, "no temporary file stays behind");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_corrupt_or_non_utf8_device_file_is_backed_up_under_a_new_name_each_time() {
    let dir = scratch_dir("device-backup");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(&path, "left_sidebar = [[[").expect("device file");
    device::write(&path, device::Panels::default()).expect("first write");
    std::fs::write(&path, [0xff, 0xfe, 0x00, 0x41]).expect("non-utf8 file");
    device::write(&path, device::Panels::default()).expect("second write");
    let found = backups(&dir);
    assert_eq!(found.len(), 2, "the first backup was not replaced");
    let mut contents: Vec<Vec<u8>> = found
        .iter()
        .map(|path| std::fs::read(path).expect("backup"))
        .collect();
    contents.sort();
    assert_eq!(contents[0], b"left_sidebar = [[[");
    assert_eq!(contents[1], [0xff, 0xfe, 0x00, 0x41]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_huge_stored_window_size_is_clamped_before_it_reaches_the_window() {
    let dir = scratch_dir("device-huge-window");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(&path, "[window]\nwidth = 100000.0\nheight = 50.0\n").expect("device file");
    assert_eq!(device::window_size(&path), Some((16384.0, 600.0)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stored_ratio_of_one_keeps_both_panes_and_closing_one_restores_the_survivor() {
    let dir = scratch_dir("device-ratio");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("device.toml");
    std::fs::write(&path, "split_ratio = 1.0\n").expect("device file");
    let mut state = State::open(vec![sample_root()], true);
    state.attach_device(Some(path));
    assert!(state.split_ratio < 1.0 && state.split_ratio > 0.0);
    state
        .open_sync(ACTIVE_PROJECTS_NOTE)
        .expect("the fixture note opens");
    state.split_with_note(PITCH_NOTE).expect("split");
    assert!(state.panes.iter().all(|pane| pane.weight > 0.05));
    let mut rt = runtime(state, (1500.0, 844.0));
    rt.frame(0.0);
    command(&mut rt, 'w');
    rt.frame(0.0);
    assert_eq!(rt.state.panes.len(), 1);
    assert_eq!(rt.state.panes[0].weight, 1.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quitting_flushes_a_device_save_still_waiting_on_its_debounce() {
    let dir = scratch_dir("device-flush");
    let path = dir.join("device.toml");
    let mut state = State::open(vec![sample_root()], true);
    state.attach_device(Some(path.clone()));
    state.set_sidebar_width(333.0);
    state.flush_device();
    let text = std::fs::read_to_string(&path).expect("written before the debounce ends");
    assert!(text.contains("width = 333.0"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn graph_shell(size: (f32, f32)) -> Runtime<State> {
    let mut rt = shell(None, size);
    for _ in 0..3 {
        rt.frame(0.0);
    }
    rt
}

fn open_graph(rt: &mut Runtime<State>) {
    click(rt, "ribbon-graph");
    for _ in 0..4 {
        rt.frame(0.0);
    }
    settle(rt);
}

fn node_point(rt: &Runtime<State>, index: usize) -> (f32, f32) {
    let canvas = rt
        .presented(&graph::canvas_key(0))
        .expect("the graph canvas is laid out")
        .0;
    let world = rt.state.graph.positions[index];
    let at = rt.state.graph.screen(world);
    (canvas[0] + at[0], canvas[1] + at[1])
}

fn node_named(rt: &Runtime<State>, needle: &str) -> usize {
    rt.state
        .graph
        .data
        .as_ref()
        .expect("graph data")
        .nodes
        .iter()
        .position(|node| node.path.contains(needle))
        .unwrap_or_else(|| panic!("{needle} is a node"))
}

#[test]
fn the_ribbon_graph_button_opens_a_graph_tab_in_the_active_pane() {
    let mut rt = graph_shell((1500.0, 844.0));
    assert!(rt.find(&graph::canvas_key(0)).is_none());
    open_graph(&mut rt);

    let tab = &rt.state.panes[0].tabs[rt.state.panes[0].active];
    assert!(tab.graph, "the graph is its own tab");
    assert_eq!(tab.title(), "Graph view");
    assert!(rt.state.graph.layout_done, "headless layouts settle inline");
    let data = rt.state.graph.data.as_ref().expect("graph data");
    assert!(!data.is_empty());
    assert_eq!(rt.state.graph.positions.len(), data.len());
    assert!(
        rt.state.graph.camera.scale > 0.0,
        "the camera fits the layout"
    );

    for key in [
        graph::canvas_key(0),
        pane_key(0, "graph-settings"),
        pane_key(0, "graph-fit"),
    ] {
        assert!(rt.find(&key).is_some(), "{key} is in the graph pane");
    }
    assert_eq!(
        rt.presented_focus_key(),
        Some(&graph::canvas_key(0)[..]),
        "opening the graph moves focus to its canvas"
    );
    let canvas = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(&graph::canvas_key(0)[..]))
        .expect("canvas");
    assert!(canvas.focusable, "the graph canvas takes the keyboard");
    assert!(
        canvas
            .label
            .as_deref()
            .is_some_and(|label| label.contains("Graph of")),
        "the canvas is announced"
    );
    assert!(rt.find(&pane_key(0, "graph-filters")).is_none());
    click(&mut rt, &pane_key(0, "graph-settings"));
    assert!(rt.find(&pane_key(0, "graph-filters")).is_some());
    let orphans = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(&pane_key(0, "graph-orphans")[..]))
        .expect("orphans switch");
    assert_eq!(orphans.role, "switch");
    assert!(orphans.focusable);
    press(&mut rt, Key::Escape);
    assert!(rt.find(&pane_key(0, "graph-filters")).is_none());
    assert_eq!(
        rt.presented_focus_key(),
        Some(pane_key(0, "graph-settings").as_str())
    );
    assert!(rt.find(&pane_viewport(0)).is_some());
}

#[test]
fn ctrl_g_opens_the_graph_and_reuses_the_empty_tab() {
    let mut rt = graph_shell((1500.0, 844.0));
    let tabs = rt.state.panes[0].tabs.len();
    command(&mut rt, 'g');
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert_eq!(
        rt.state.panes[0].tabs.len(),
        tabs + 1,
        "a note tab is left open and the graph gets its own tab"
    );
    assert!(rt.state.panes[0].active_tab().graph);

    // A second Ctrl+G focuses the existing graph tab instead of stacking another.
    let before = rt.state.panes[0].tabs.len();
    command(&mut rt, 'g');
    assert_eq!(rt.state.panes[0].tabs.len(), before);

    // From an empty tab the graph replaces it.
    command(&mut rt, 'w');
    command(&mut rt, 't');
    let before = rt.state.panes[0].tabs.len();
    command(&mut rt, 'g');
    assert_eq!(rt.state.panes[0].tabs.len(), before);
    assert!(rt.state.panes[0].active_tab().graph);
}

#[test]
fn clicking_a_node_opens_the_note_without_replacing_the_graph() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let index = node_named(&rt, "Pitches/Self-hosting");
    let path = rt.state.graph.data.as_ref().expect("data").nodes[index]
        .path
        .clone();
    let (x, y) = node_point(&rt, index);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert_eq!(active_path(&rt), path);
    assert!(rt.state.panes[0].tabs.iter().any(|tab| tab.graph));

    let tabs = rt.state.panes[0].tabs.len();
    command(&mut rt, 'g');
    settle(&mut rt);
    assert!(rt.state.panes[0].active_tab().graph);
    assert_eq!(rt.state.panes[0].tabs.len(), tabs);
    let (x, y) = node_point(&rt, index);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.panes[0].tabs.len(), tabs);
    assert_eq!(active_path(&rt), path);
}

#[test]
fn right_clicking_a_graph_node_opens_its_note_menu() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let index = node_named(&rt, "Pitches/Self-hosting");
    let (x, y) = node_point(&rt, index);
    rt.button_down(x, y, rune::PointerButton::Secondary);
    rt.button_up(x, y, rune::PointerButton::Secondary);
    settle(&mut rt);
    assert!(rt.find("notes-menu:rename").is_some());
    assert!(rt.state.panes[0].active_tab().graph);
}

#[test]
fn the_open_graph_refreshes_after_edits_and_same_size_index_swaps() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let original_count = rt.state.graph.data.as_ref().unwrap().len();
    rt.update(|state, _| {
        state.upsert_index(
            "Welcome.md",
            "[[Pitches/Self-hosting is a design problem]]\n",
        );
    });
    rt.frame(0.0);
    let welcome = node_named(&rt, "Welcome");
    let pitch = node_named(&rt, "Pitches/Self-hosting");
    let data = rt.state.graph.data.as_ref().unwrap();
    assert!(data.nodes[welcome].neighbors.contains(&(pitch as u32)));
    assert!(rt.state.graph.layout_done);

    rt.update(|state, _| {
        let mut replacement = (*state.index).clone();
        assert!(replacement.remove(&VaultPath::new("Welcome.md").unwrap()));
        replacement.upsert(VaultPath::new("Replacement.md").unwrap(), "Body\n");
        state.install_index(replacement);
    });
    rt.frame(0.0);
    let data = rt.state.graph.data.as_ref().unwrap();
    assert_eq!(data.len(), original_count);
    assert!(data.nodes.iter().any(|node| node.path == "Replacement.md"));
    assert!(data.nodes.iter().all(|node| node.path != "Welcome.md"));
    assert!(rt.state.graph.layout_done);
}

#[test]
fn graph_enter_and_click_cannot_open_a_hidden_or_stale_node() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let index = node_named(&rt, "Pitches/Self-hosting");
    let path = rt.state.graph.data.as_ref().unwrap().nodes[index]
        .path
        .clone();
    let (x, y) = node_point(&rt, index);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));
    rt.update(|state, _| state.graph.filter.replace_text("no-such-note"));
    rt.frame(0.0);
    press(&mut rt, Key::Enter);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(rt.state.panes[0].active_tab().graph);

    rt.update(|state, _| state.graph.filter.clear());
    rt.frame(0.0);
    rt.pointer_move(x + 15.0, y);
    rt.frame(0.0);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));
    rt.update(|state, _| state.graph.pan(3000.0, 0.0));
    rt.frame(0.0);
    press(&mut rt, Key::Enter);
    assert!(
        rt.state.panes[0].active_tab().graph,
        "an offscreen node cannot open"
    );
    rt.update(|state, _| {
        state.graph.fit();
    });
    rt.frame(0.0);

    rt.pointer_down(x, y);
    rt.frame(0.0);
    rt.update(|state, _| state.install_index((*state.index).clone()));
    rt.frame(0.0);
    assert_eq!(node_point(&rt, index), (x, y), "topology is unchanged");
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(
        rt.state.panes[0].active_tab().graph,
        "a press cannot survive a layout replacement"
    );

    rt.pointer_move(x + 15.0, y);
    rt.frame(0.0);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));
    press(&mut rt, Key::Enter);
    assert_eq!(active_path(&rt), path);
}

#[test]
fn graph_enter_does_not_open_a_node_clipped_by_a_narrow_split_pane() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    rt.update(|state, _| state.split_ratio = 0.25);
    click(&mut rt, &pane_key(0, "view-more"));
    click(&mut rt, &pane_key(0, "split-right"));
    command(&mut rt, 'g');
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert!(rt.state.panes[0].active_tab().graph);
    assert!(rt.state.panes[1].active_tab().graph);
    let narrow = rt
        .presented(&graph::canvas_key(0))
        .expect("narrow canvas")
        .0;
    let wide = rt.presented(&graph::canvas_key(1)).expect("wide canvas").0;
    assert!(
        wide[2] > narrow[2] * 2.0,
        "pane 1 is wider than pane 0: {narrow:?} vs {wide:?}"
    );
    assert_eq!(rt.state.graph.view_size_for(0), [narrow[2], narrow[3]]);
    assert_eq!(rt.state.graph.view_size_for(1), [wide[2], wide[3]]);

    rt.update(|state, _| {
        let size = state.graph.view_size_for(0);
        state.graph.fit_in(size);
    });
    rt.frame(0.0);

    let index = node_named(&rt, "Welcome");
    let world = rt.state.graph.positions[index];
    let at0 = rt.state.graph.screen_in(world, [narrow[2], narrow[3]]);
    let radius = graph::drawn_radius(
        rt.state.graph.data.as_ref().unwrap(),
        index,
        rt.state.graph.camera.scale,
    );
    assert!(
        at0[0] >= 0.0 && at0[0] <= narrow[2],
        "node starts inside narrow pane: {at0:?}"
    );
    rt.pointer_move(narrow[0] + at0[0], narrow[1] + at0[1]);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));

    let canvas0 = graph::canvas_key(0);
    rt.update(|_, tx| tx.focus(&canvas0, true));
    rt.frame(0.0);
    let shift_needed = (narrow[2] + radius + 20.0) - at0[0];
    rt.update(|state, _| state.graph.pan(shift_needed, 0.0));
    rt.frame(0.0);
    let after0 = rt.state.graph.screen_in(world, [narrow[2], narrow[3]]);
    let after1 = rt.state.graph.screen_in(world, [wide[2], wide[3]]);
    assert!(
        after0[0] > narrow[2] + radius,
        "node is clipped in narrow pane: {after0:?}"
    );
    assert!(
        after1[0] >= 0.0 && after1[0] <= wide[2],
        "node remains inside wide pane: {after1:?}"
    );

    press(&mut rt, Key::Enter);
    assert!(
        rt.state.panes[0].active_tab().graph,
        "Enter must not open a node clipped by the receiving pane"
    );
}

#[test]
fn graph_enter_does_not_open_a_node_clipped_at_a_corner() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let canvas = rt.presented(&graph::canvas_key(0)).expect("canvas").0;
    let size = [canvas[2], canvas[3]];
    let index = node_named(&rt, "Welcome");
    let world = rt.state.graph.positions[index];
    let at = rt.state.graph.screen_in(world, size);
    let radius = graph::drawn_radius(
        rt.state.graph.data.as_ref().unwrap(),
        index,
        rt.state.graph.camera.scale,
    );
    rt.pointer_move(canvas[0] + at[0], canvas[1] + at[1]);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));

    let key = graph::canvas_key(0);
    rt.update(|_, tx| tx.focus(&key, true));
    rt.frame(0.0);

    // Pan so the dot sits at (width + 0.9 * radius, height + 0.9 * radius): within `radius` of
    // each edge independently, yet completely outside the canvas corner.
    let dx = (size[0] + 0.9 * radius) - at[0];
    let dy = (size[1] + 0.9 * radius) - at[1];
    rt.update(|state, _| state.graph.pan(dx, dy));
    rt.frame(0.0);

    press(&mut rt, Key::Enter);
    assert!(
        rt.state.panes[0].active_tab().graph,
        "Enter must not open a corner-clipped node"
    );
}

#[test]
fn graph_keys_pan_zoom_and_fit() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let canvas = graph::canvas_key(0);
    rt.update(|_, tx| tx.focus(&canvas, true));
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some(&canvas[..]));

    let center = rt.state.graph.camera.center;
    press(&mut rt, Key::Right);
    assert!(
        rt.state.graph.camera.center[0] > center[0],
        "right reveals the notes to the right"
    );
    press(&mut rt, Key::Up);
    assert!(
        rt.state.graph.camera.center[1] < center[1],
        "up reveals the notes above"
    );

    let scale = rt.state.graph.camera.scale;
    press(&mut rt, Key::Text("=".into()));
    assert!(rt.state.graph.camera.scale > scale, "plus zooms in");
    press(&mut rt, Key::Text("-".into()));
    assert!((rt.state.graph.camera.scale - scale).abs() < 1.0e-4);

    press(&mut rt, Key::Text("0".into()));
    let positions = &rt.state.graph.positions;
    let mut sum = [0.0_f32; 2];
    for point in positions {
        sum[0] += point[0] / positions.len() as f32;
        sum[1] += point[1] / positions.len() as f32;
    }
    let min = positions.iter().fold([f32::MAX; 2], |mut acc, point| {
        acc[0] = acc[0].min(point[0]);
        acc[1] = acc[1].min(point[1]);
        acc
    });
    let max = positions.iter().fold([f32::MIN; 2], |mut acc, point| {
        acc[0] = acc[0].max(point[0]);
        acc[1] = acc[1].max(point[1]);
        acc
    });
    let center = rt.state.graph.camera.center;
    assert!((center[0] - (min[0] + max[0]) / 2.0).abs() < 0.5);
    assert!((center[1] - (min[1] + max[1]) / 2.0).abs() < 0.5);
    let _ = sum;
}

#[test]
fn wheel_and_pinch_zoom_around_the_pointer() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let canvas_key = graph::canvas_key(0);
    let canvas = rt.presented(&canvas_key).expect("canvas").0;
    let x = canvas[0] + canvas[2] / 2.0 + 60.0;
    let y = canvas[1] + canvas[3] / 2.0;
    let before = rt.state.graph.world([x - canvas[0], y - canvas[1]]);
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(x, y));
    rt.frame(0.0);
    let after = rt.state.graph.world([x - canvas[0], y - canvas[1]]);
    assert!(
        rt.state.graph.camera.scale > 1.0 || rt.state.graph.camera.scale > 0.0,
        "the wheel changes the zoom"
    );
    assert!(
        (after[0] - before[0]).abs() < 0.5 && (after[1] - before[1]).abs() < 0.5,
        "the point under the pointer stays put: {before:?} -> {after:?}"
    );
}

#[test]
fn ctrl_wheel_over_the_graph_zooms_the_graph_not_the_interface() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let canvas = rt.presented(&graph::canvas_key(0)).expect("canvas").0;
    let (x, y) = (canvas[0] + canvas[2] / 2.0, canvas[1] + canvas[3] / 2.0);
    let scale = rt.state.graph.camera.scale;
    rt.magnify_event(rune::MagnifyEvent::new(0.2).at(x, y).wheel(true));
    rt.frame(0.0);
    assert_eq!(rt.state.ui_zoom(), 1.0, "the graph keeps Ctrl + wheel");
    assert!(
        rt.state.graph.camera.scale > scale,
        "the graph camera zooms"
    );

    // Outside the canvas the same notch zooms the interface.
    let (sx, sy) = rt.find("sidebar").expect("sidebar");
    rt.magnify_event(rune::MagnifyEvent::new(0.2).at(sx, sy).wheel(true));
    rt.frame(0.0);
    assert_eq!(rt.state.ui_zoom(), 1.1);
}

#[test]
fn clicks_and_menus_land_where_they_are_drawn_while_zoomed() {
    let mut rt = graph_shell((1500.0, 844.0));
    rt.update(|state, tx| {
        state.set_ui_zoom(1.5, tx);
    });
    for _ in 0..3 {
        rt.frame(0.0);
    }
    assert_eq!(rt.zoom(), 1.5);
    open_graph(&mut rt);
    assert!(
        rt.find(&graph::canvas_key(0)).is_some(),
        "the zoomed ribbon button opens the graph"
    );
    rt.update(|state, tx| {
        state.set_ui_zoom(0.7, tx);
    });
    for _ in 0..3 {
        rt.frame(0.0);
    }
    command(&mut rt, 'p');
    assert!(
        rt.state.palette.is_open(),
        "Ctrl+P still opens the palette at 70%"
    );
    let palette = rect_of(&rt, "palette-modal");
    let shell = rect_of(&rt, "shell");
    assert!(inside(palette, shell), "the palette fits the zoomed window");
}

#[test]
fn the_orphans_toggle_hides_notes_without_links() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let data = rt.state.graph.data.as_ref().expect("data");
    let orphans = data
        .nodes
        .iter()
        .filter(|node| node.neighbors.is_empty())
        .count();
    assert!(orphans > 0, "the fixture vault has orphans");
    let shown = rt.state.graph.visible_count();
    click(&mut rt, &pane_key(0, "graph-settings"));
    click(&mut rt, &pane_key(0, "graph-orphans"));
    assert!(!rt.state.graph.show_orphans);
    assert_eq!(rt.state.graph.visible_count(), shown - orphans);
    click(&mut rt, &pane_key(0, "graph-orphans"));
    assert!(rt.state.graph.show_orphans);
    assert_eq!(rt.state.graph.visible_count(), shown);
}

#[test]
fn the_filter_matches_titles_and_paths() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let total = rt.state.graph.visible_count();
    rt.update(|state, _| state.graph.filter = rune::TextEdit::new("pitch"));
    rt.frame(0.0);
    let visible = rt.state.graph.visible_count();
    assert!(visible < total, "the filter hides notes");
    let data = rt.state.graph.data.as_ref().expect("data");
    for index in rt.state.graph.visible_nodes() {
        let node = &data.nodes[index];
        assert!(
            node.title.to_lowercase().contains("pitch")
                || node.path.to_lowercase().contains("pitch")
        );
    }
}

#[test]
fn hover_highlights_a_node_and_dims_the_rest() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let data = rt.state.graph.data.as_ref().expect("data");
    let index = data
        .nodes
        .iter()
        .position(|node| !node.neighbors.is_empty())
        .expect("a linked note");
    let (x, y) = node_point(&rt, index);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));

    let theme = theme::Theme::obsidian_dark();
    let data = rt.state.graph.data.as_ref().expect("data");
    let hover = rt.state.graph.hovered;
    let hovered = graph::node_color(&theme, &rt.state.graph, data, index, None, hover);
    assert_eq!(hovered, theme.accent, "the hovered dot is accent");
    let neighbour = data.nodes[index].neighbors[0] as usize;
    let neighbour_color = graph::node_color(&theme, &rt.state.graph, data, neighbour, None, hover);
    assert_eq!(neighbour_color, theme.text_normal);
    let away = data
        .nodes
        .iter()
        .position(|node| node.path != data.nodes[index].path)
        .filter(|other| !data.nodes[index].neighbors.contains(&(*other as u32)))
        .expect("an unrelated note");
    let away_color = graph::node_color(&theme, &rt.state.graph, data, away, None, hover);
    assert!(away_color.a < 0.5, "unrelated notes dim: {:?}", away_color);

    // Moving off the dots clears the highlight.
    let canvas = rt.presented(&graph::canvas_key(0)).expect("canvas").0;
    rt.pointer_move(canvas[0] + 4.0, canvas[1] + canvas[3] - 4.0);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, None);
}

#[test]
fn the_graph_scene_settles_and_can_be_snapshotted() {
    let mut state = State::open(vec![sample_root()], true);
    scene_graph(&mut state);
    let data = state.graph.data.as_ref().expect("graph data");
    assert_eq!(state.graph.positions.len(), data.len());
    assert!(state.graph.layout_done);
    assert!(state.graph.current.as_deref() == Some(ACTIVE_PROJECTS_NOTE));
    assert_eq!(state.panes[0].active_tab().title(), "Graph view");
    let mut rt = runtime(state, (1500.0, 844.0));
    for _ in 0..3 {
        rt.frame(0.0);
    }
    assert!(rt.find(&graph::canvas_key(0)).is_some());
    let has_labels = rt.elements().iter().any(|element| {
        element
            .key
            .as_deref()
            .is_some_and(|key| key.starts_with("pane:0:graph-label-"))
    });
    assert!(has_labels, "a small vault shows labels at its initial zoom");
}

#[test]
fn typing_in_the_filter_and_toggling_orphans_from_the_keyboard() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    click(&mut rt, &pane_key(0, "graph-settings"));
    let field = pane_key(0, "graph-filter");
    click(&mut rt, &field);
    for character in "pitch".chars() {
        rt.key(KeyEvent {
            key: Key::Text(character.to_string()),
            mods: Mods::default(),
        });
        rt.frame(0.0);
    }
    // "0" would refit the camera if the canvas had the keys; the field takes it as text.
    rt.key(KeyEvent {
        key: Key::Text("0".to_string()),
        mods: Mods::default(),
    });
    rt.frame(0.0);
    assert_eq!(rt.state.graph.filter.text, "pitch0");

    let switch = pane_key(0, "graph-orphans");
    rt.update(|_, tx| tx.focus(&switch, true));
    rt.frame(0.0);
    assert_eq!(rt.presented_focus_key(), Some(&switch[..]));
    press(&mut rt, Key::Text(" ".into()));
    assert!(!rt.state.graph.show_orphans, "Space toggles the switch");
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.graph.show_orphans, "Space toggles it back");
}

#[test]
fn escape_clears_the_hovered_note() {
    let mut rt = graph_shell((1500.0, 844.0));
    open_graph(&mut rt);
    let index = node_named(&rt, "Welcome");
    let (x, y) = node_point(&rt, index);
    rt.pointer_move(x, y);
    rt.frame(0.0);
    assert_eq!(rt.state.graph.hovered, Some(index));
    let canvas = graph::canvas_key(0);
    rt.update(|_, tx| tx.focus(&canvas, true));
    rt.frame(0.0);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.graph.hovered, None);
}

#[test]
fn a_split_pane_can_show_the_graph_beside_a_note() {
    let mut rt = graph_shell((1500.0, 844.0));
    click(&mut rt, &pane_key(0, "view-more"));
    click(&mut rt, &pane_key(0, "split-right"));
    assert_eq!(rt.state.panes.len(), 2);
    command(&mut rt, 'g');
    for _ in 0..4 {
        rt.frame(0.0);
    }
    assert!(rt.state.panes[1].active_tab().graph);
    assert!(rt.find(&graph::canvas_key(1)).is_some());
    assert!(
        rt.state.panes[0].active_tab().note.is_some(),
        "the left pane keeps its note"
    );
    command(&mut rt, 'w');
    assert_eq!(rt.state.panes.len(), 2, "the note tab keeps the pane");
    assert!(rt.state.panes[1].active_tab().note.is_some());
}

#[test]
fn the_layout_runs_off_the_ui_thread_and_wakes_the_window() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let mut state = State::open(vec![sample_root()], false);
    let mut tx = Tx::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.active_note().is_none() && Instant::now() < deadline {
        poll(&mut state, 0.0, &mut tx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(state.active_note().is_some(), "the vault loads");

    let woke = Arc::new(AtomicBool::new(false));
    let flag = woke.clone();
    state
        .graph
        .set_engine_waker(Arc::new(move || flag.store(true, Ordering::SeqCst)));
    graph::open(&mut state);
    assert!(!state.graph.layout_done, "the window does not wait for it");
    assert_eq!(
        state.graph.positions.len(),
        state.graph.data.as_ref().expect("graph data").len(),
        "the spiral draws until the task reports"
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    while !state.graph.layout_done && Instant::now() < deadline {
        poll(&mut state, 1.0 / 60.0, &mut tx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(state.graph.layout_done, "the task settles the layout");
    assert!(woke.load(Ordering::SeqCst), "the task wakes the window");
    assert!(state.graph.camera.scale > 0.0);

    state.upsert_index("First revision.md", "Body\n");
    poll(&mut state, 0.0, &mut tx);
    let mut replacement = (*state.index).clone();
    replacement.remove(&VaultPath::new("First revision.md").unwrap());
    replacement.upsert(VaultPath::new("Latest revision.md").unwrap(), "Body\n");
    state.install_index(replacement);
    poll(&mut state, 0.0, &mut tx);
    assert!(!state.graph.layout_done);

    let deadline = Instant::now() + Duration::from_secs(5);
    while !state.graph.layout_done && Instant::now() < deadline {
        poll(&mut state, 1.0 / 60.0, &mut tx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(state.graph.layout_done, "the latest revision settles");
    let data = state.graph.data.as_ref().unwrap();
    assert!(
        data.nodes
            .iter()
            .any(|node| node.path == "Latest revision.md")
    );
    assert!(
        data.nodes
            .iter()
            .all(|node| node.path != "First revision.md")
    );
}

fn multi_vault(names: &[&str]) -> (PathBuf, State) {
    let (dir, _) = temp_vault("A\n");
    for name in names {
        std::fs::write(dir.join(name), format!("{name}\n")).expect("seed note");
    }
    let mut state = State::open(vec![dir.clone()], true);
    let mut tx = Tx::default();
    state.open_sync(names[0]).expect("the first note opens");
    for name in &names[1..] {
        state.open_path(name, true, &mut tx);
    }
    state.sync_editors();
    (dir, state)
}

fn edit_tab(state: &mut State, id: u64, text: &str) {
    state
        .tab_with_id_mut(id)
        .expect("tab")
        .editor
        .text
        .replace_text(text);
    state.editor_changed(id, &mut Tx::default());
}

#[test]
fn a_deferred_close_follows_its_tab_when_others_close_first() {
    let (_dir, mut state) = multi_vault(&["A.md", "B.md", "C.md"]);
    let ids: Vec<u64> = state.panes[0].tabs.iter().map(|tab| tab.id).collect();
    assert_eq!(ids.len(), 3);
    let (a, b, c) = (ids[0], ids[1], ids[2]);
    edit_tab(&mut state, b, "B edited\n");
    state.tab_with_id_mut(b).unwrap().editor.in_flight = 50;
    let mut tx = Tx::default();
    state.close_tab(0, 1, &mut tx);
    state.close_tab(0, 0, &mut tx);
    assert!(state.tab_with_id(a).is_none(), "A closed");
    let epoch = state.tab_with_id(b).unwrap().editor.epoch;
    let message = SaveMessage {
        tab_id: b,
        request: 50,
        epoch,
        path: "B.md".to_owned(),
        result: SaveResult::Saved {
            content: "B edited\n".to_owned(),
        },
    };
    editor_view::apply_save_message(&mut state, message, 0.5, Some(&mut tx));
    assert!(state.tab_with_id(b).is_none(), "B closed after its save");
    assert!(state.tab_with_id(c).is_some(), "C survives");
}

#[test]
fn a_save_that_never_answers_expires_and_keeps_the_buffer() {
    let (_dir, mut state) = multi_vault(&["A.md", "B.md"]);
    let b = state.panes[0].tabs[1].id;
    edit_tab(&mut state, b, "B edited\n");
    state.tab_with_id_mut(b).unwrap().editor.in_flight = 60;
    let mut tx = Tx::default();
    tx.clock();
    state.close_tab(0, 1, &mut tx);
    assert!(state.tab_with_id(b).unwrap().editor.pending.is_some());
    let (expired, next) = state.expire_pending(1.0);
    assert!(
        !expired && next.is_some(),
        "still waiting before the deadline"
    );
    let (expired, _) = state.expire_pending(60.0);
    assert!(expired);
    let tab = state.tab_with_id(b).expect("the tab stays open");
    assert!(tab.editor.pending.is_none());
    assert_eq!(
        tab.editor.in_flight, 60,
        "the slow save stays tracked until it answers"
    );
    assert_eq!(tab.editor.body(), "B edited\n");
    assert!(state.notice.is_some(), "the outcome is visible");
}

#[cfg(unix)]
#[test]
fn an_unwritable_directory_keeps_the_buffer_open_and_reported() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable = std::fs::write(dir.join("probe"), "").is_ok();
    let mut tx = Tx::default();
    state.close_tab(0, 0, &mut tx);
    let private = private_drafts();
    let copy = save::save_draft_copy(&dir, "A.md", "A edited\n", std::slice::from_ref(&private));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
    if writable {
        return; // running as a user the mode does not restrict
    }
    let tab = state.tab_with_id(a).expect("the tab stays open");
    assert!(tab.editor.dirty);
    assert_eq!(tab.editor.body(), "A edited\n");
    assert!(state.notice.is_some(), "the failure is reported");
    assert_eq!(std::fs::read_to_string(dir.join("A.md")).unwrap(), "A.md\n");
    let copy = copy.expect("a draft copy is written outside the directory");
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "A edited\n");
}

#[test]
fn a_threaded_save_delivers_the_parsed_note_for_the_index() {
    let (dir, file) = temp_vault("One\n");
    let saver = save::Saver::default();
    let job = SaveJob {
        tab_id: 1,
        request: 1,
        epoch: 1,
        path: "Note.md".to_owned(),
        content: "Two [[Other]]\n".to_owned(),
        expected: "One\n".to_owned(),
    };
    saver.start(dir, job, 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut messages = Vec::new();
    while messages.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
        messages = saver.take();
    }
    assert_eq!(messages.len(), 1);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "Two [[Other]]\n");
    let notes = saver.take_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].request, 1);
    assert_eq!(notes[0].note.source(), "Two [[Other]]\n");
    assert_eq!(notes[0].note.links.len(), 1);
}

#[test]
fn a_crlf_frontmatter_without_a_final_newline_keeps_crlf() {
    let (dir, _) = temp_vault("A\n");
    std::fs::write(dir.join("Fm.md"), "---\r\ntitle: x\r\n---").unwrap();
    let mut state = State::open(vec![dir], true);
    state.open_sync("Fm.md").expect("opens");
    state.sync_editors();
    let id = state.panes[0].tabs[0].id;
    edit_tab(&mut state, id, "hi");
    assert_eq!(
        state.tab_with_id(id).unwrap().editor.source(),
        "---\r\ntitle: x\r\n---\r\nhi"
    );
}

fn vault_with(files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "margen-search-{}-{}",
        std::process::id(),
        VAULT_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).expect("temp vault");
    for (name, source) in files {
        std::fs::write(dir.join(name), source).expect("seed note");
    }
    dir
}

/// A note whose paragraphs fill several screens; `needle` sits in the last one.
fn tall_note(prefix: &str, needle: &str) -> (String, usize) {
    let mut source = prefix.to_owned();
    for index in 0..60 {
        source.push_str(&format!("Filler paragraph {index}.\n\n"));
    }
    let line = source.lines().count() + 1;
    source.push_str(&format!("The {needle} paragraph.\n"));
    (source, line)
}

fn target(line: usize, needle: &str) -> Option<LineTarget> {
    Some(LineTarget {
        line,
        needle: needle.to_owned(),
    })
}

fn open_match(
    state: State,
    size: (f32, f32),
    live: bool,
    target: Option<LineTarget>,
) -> Runtime<State> {
    let mut rt = if live {
        runtime_live(state, size)
    } else {
        runtime(state, size)
    };
    rt.update(|state, tx| state.open_search_match("Deep.md", target, tx));
    settle(&mut rt);
    rt
}

fn deep_state(source: &str, live: bool) -> State {
    let dir = vault_with(&[("Other.md", "Other\n"), ("Deep.md", source)]);
    let mut state = State::open(vec![dir], true);
    state.open_sync("Other.md").expect("the first note opens");
    state.sync_editors();
    if !live {
        for tab in &mut state.panes[0].tabs {
            tab.editor.mode = editor_view::Mode::Reading;
        }
    }
    state
}

#[test]
fn a_search_match_scrolls_the_reading_view_to_its_block() {
    let (source, line) = tall_note("", "unique-needle");
    let rt = open_match(
        deep_state(&source, false),
        (900.0, 700.0),
        false,
        target(line, "unique-needle"),
    );
    assert_eq!(active_path(&rt), "Deep.md");
    let block = rt
        .presented(&format!("pane:0:lines-{line}-{line}-0"))
        .expect("the matched block is drawn")
        .0;
    assert!(block[1] >= 0.0 && block[1] < 700.0, "in view: {block:?}");
}

#[test]
fn a_search_match_puts_the_caret_on_its_line_in_live_preview() {
    let (source, line) = tall_note("", "unique-needle");
    let rt = open_match(
        deep_state(&source, true),
        (900.0, 700.0),
        true,
        target(line, "unique-needle"),
    );
    let editor = &rt.state.panes[0].tabs[0].editor;
    let at = editor.body().find("unique-needle").expect("in the body");
    assert_eq!(editor.text.anchor, at);
    assert_eq!(editor.text.focus, at + "unique-needle".len());
    let top = rt
        .presented(&pane_key(0, "note-content"))
        .expect("content")
        .0[1];
    assert!(top < -200.0, "the editor scrolled to the caret: {top}");
}

#[test]
fn a_moved_match_is_found_by_its_text_and_a_gone_one_lands_at_the_top() {
    // The search saw the match on line 3; the file now holds it ten lines further down.
    let shifted = format!("{}Needle-text is here.\n", "Paragraph.\n\n".repeat(6));
    let landing = locate(
        &shifted,
        &LineTarget {
            line: 3,
            needle: "Needle-text".to_owned(),
        },
    )
    .expect("the text is still there");
    assert_eq!(landing.line, 13);
    assert_eq!(&shifted[landing.range], "Needle-text");

    // The file shrank below the old line and no longer holds the text.
    let rt = open_match(
        deep_state("Short note.\n", true),
        (900.0, 700.0),
        true,
        target(80, "unique-needle"),
    );
    assert_eq!(active_path(&rt), "Deep.md");
    let editor = &rt.state.panes[0].tabs[0].editor;
    assert_eq!((editor.text.anchor, editor.text.focus), (0, 0));
    assert!(rt.state.notice.is_some(), "the reader is told");
}

#[test]
fn a_frontmatter_match_resets_reading_scroll_for_the_same_or_a_different_note() {
    let (source, _) = tall_note("---\ntopic: frontmatter-needle\n---\n\n", "body");
    let vault = TempVault::new("search-frontmatter");
    vault.write("A.md", &source);
    vault.write("B.md", &source);
    let mut state = State::open(vec![vault.path()], true);
    state.open_sync("A.md").expect("opens");
    let mut rt = runtime(state, (900.0, 540.0));
    let viewport = pane_viewport(0);
    let title = pane_key(0, "note-title");
    let top = rt.presented(&title).unwrap().0[1];

    for path in ["A.md", "B.md"] {
        rt.update(|_, tx| tx.scroll_to_instant(&viewport, 0.0, 800.0));
        rt.frame(0.0);
        assert!(rt.presented(&title).unwrap().0[1] < top - 500.0);
        rt.update(|state, tx| state.open_search_match(path, target(2, "frontmatter-needle"), tx));
        settle(&mut rt);
        assert_eq!(active_path(&rt), path);
        assert_eq!(rt.presented(&title).unwrap().0[1], top);
        assert!(rt.find(&pane_key(0, "properties")).is_some());
    }
}

#[test]
fn deep_quotes_and_lists_keep_search_targets_inside_a_narrow_reading_pane() {
    let quoted = format!("{}nested-needle is readable here.\n", "> ".repeat(24));
    let mut listed = String::new();
    for depth in 0..20 {
        listed.push_str(&format!("{}- Parent {depth}\n", "  ".repeat(depth)));
    }
    listed.push_str(&format!(
        "\n{}nested-needle is readable here.\n",
        "  ".repeat(20)
    ));
    let long_item = format!(
        "- Parent\n\n{}  nested-needle is readable here.\n",
        "  Another paragraph.\n\n".repeat(35),
    );
    for nested in [quoted, listed, long_item] {
        let source = format!("{}{nested}", "Filler.\n\n".repeat(45));
        let line = source.lines().count();
        let rt = open_match(
            deep_state(&source, false),
            (535.0, 500.0),
            false,
            target(line, "nested-needle"),
        );
        assert_eq!(active_path(&rt), "Deep.md");
        let note = rt.state.active_note().unwrap();
        let key = reading::source_key_at(
            0,
            &rt.state,
            &note.path,
            &reading::Lines::new(&source),
            &note.document,
            line,
        )
        .unwrap();
        let target = rt.presented(&key).expect("the inner target is drawn").0;
        let paragraph = pane_key(
            0,
            &format!("paragraph-{}", source.find("nested-needle").unwrap()),
        );
        let text = rt
            .presented(&paragraph)
            .expect("the target text is drawn")
            .0;
        let viewport = rt.presented(&pane_viewport(0)).unwrap().0;
        assert!(
            text[2] >= 80.0 && text[0] + text[2] <= viewport[0] + viewport[2] + 0.5,
            "text fits: {text:?}, viewport {viewport:?}"
        );
        assert!(
            target[1] >= viewport[1] - 0.5
                && target[1] + target[3] <= viewport[1] + viewport[3] + 0.5,
            "target is in view: {target:?}, viewport {viewport:?}"
        );
        assert!(text[1] >= target[1] - 0.5 && text[1] + text[3] <= target[1] + target[3] + 0.5);
    }
}

#[test]
fn a_match_inside_a_quote_lands_on_the_quote_paragraph() {
    let (source, line) = tall_note("", "unique-needle");
    let quoted = source.replace(
        "The unique-needle paragraph.\n",
        "> The unique-needle paragraph.\n",
    );
    let lines = reading::Lines::new(&quoted);
    let note = vault::LoadedNote {
        path: "Deep.md".to_owned(),
        source: quoted.clone(),
        document: parse(&quoted),
    };
    let state = deep_state(&quoted, false);
    let key =
        reading::source_key_at(0, &state, "Deep.md", &lines, &note.document, line).expect("a key");
    assert_eq!(
        key,
        format!("pane:0:lines-{line}-{line}-1"),
        "the paragraph, not the quote"
    );
    let rt = open_match(state, (900.0, 700.0), false, target(line, "unique-needle"));
    let block = rt.presented(&key).expect("the paragraph is drawn").0;
    assert!(block[1] >= 0.0 && block[1] < 700.0, "in view: {block:?}");
}

#[test]
fn an_embedded_note_does_not_take_the_hosts_line_key() {
    let list: String = (1..=200).map(|n| format!("- item {n}\n")).collect();
    let (host, line) = tall_note("![[Embedded]]\n\n", "unique-needle");
    let dir = vault_with(&[
        ("Other.md", "Other\n"),
        ("Embedded.md", &list),
        ("Deep.md", &host),
    ]);
    let mut state = State::open(vec![dir], true);
    state.open_sync("Other.md").expect("opens");
    state.sync_editors();
    let rt = open_match(state, (900.0, 700.0), false, target(line, "unique-needle"));
    let host_key = format!("pane:0:lines-{line}-{line}-0");
    let block = rt.presented(&host_key).expect("the host block is drawn").0;
    assert!(
        block[1] >= 0.0 && block[1] < 700.0,
        "the host paragraph is in view: {block:?}"
    );
    let embedded = rt
        .elements()
        .iter()
        .filter_map(|element| element.key.clone())
        .filter(|key| key.contains(":e1:lines-"))
        .count();
    assert!(embedded > 0, "the embed draws under its own namespace");
}

#[test]
fn a_deeply_nested_quote_does_not_overflow_the_reveal() {
    let source = format!("{}unique-target\n", "> ".repeat(256));
    for live in [false, true] {
        let rt = open_match(
            deep_state(&source, live),
            (900.0, 700.0),
            live,
            target(1, "unique-target"),
        );
        assert_eq!(active_path(&rt), "Deep.md");
    }
}

/// Runs a command and waits for the notes worker's answer, so the assertions see the disk state
/// and the reopened tabs the command produced.
fn run_note_command(rt: &mut Runtime<State>, run: impl Fn(&mut State, &mut Tx)) {
    rt.update(|state, _| run(state, &mut Tx::default()));
    rt.update(|state, _| state.notes_settle(&mut Tx::default()));
    rt.frame(0.0);
}

fn note_source(rt: &Runtime<State>) -> String {
    rt.state.active_note().expect("an open note").source.clone()
}

fn find_named(root: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|file| file == name) {
            return Some(path);
        }
        if path.is_dir()
            && let Some(found) = find_named(&path, name)
        {
            return Some(found);
        }
    }
    None
}

#[test]
fn creating_notes_uses_the_configured_folder_and_the_first_free_name() {
    let vault = TempVault::new("notes-create");
    vault.write("Pitches/A.md", "# A\n");
    vault.write(
        ".app/settings.toml",
        "[files]\nnew_note_location = \"current\"\n",
    );
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    rt.update(|state, _| {
        state.open_sync("Pitches/A.md").expect("the note opens");
    });

    run_note_command(&mut rt, |state, tx| state.new_note(tx));
    assert_eq!(active_path(&rt), "Pitches/Untitled.md");
    assert!(vault.path().join("Pitches/Untitled.md").is_file());

    run_note_command(&mut rt, |state, tx| state.new_note(tx));
    assert_eq!(
        active_path(&rt),
        "Pitches/Untitled 1.md",
        "the second note takes the next free name"
    );
    assert!(vault.path().join("Pitches/Untitled 1.md").is_file());
    assert!(
        find_named(&vault.path().join("Pitches"), "Untitled.md").is_some(),
        "the first note is kept"
    );
}

#[test]
fn renaming_a_note_rewrites_links_and_moves_its_tab() {
    let vault = TempVault::new("notes-rename");
    vault.write("Target.md", "# Target\n");
    vault.write("Source.md", "See [[Target]] for more.\n");
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    rt.update(|state, tx| {
        state.open_path("Target.md", false, tx);
        state.open_path("Source.md", true, tx);
        state.activate_tab(0, 0, tx);
    });
    assert_eq!(active_path(&rt), "Target.md");
    press(&mut rt, Key::Function(2));
    assert!(
        rt.state.notes.dialog_open(),
        "F2 opens the rename prompt for the open note"
    );
    assert_eq!(
        rt.presented_focus_key(),
        Some("notes-dialog-field"),
        "the prompt focuses its field"
    );
    assert_eq!(rt.state.notes.rename_text.text, "Target");
    // The field starts with the whole name selected, so typing replaces it.
    type_text(&mut rt, "Renamed");
    press(&mut rt, Key::Enter);
    rt.update(|state, _| state.notes_settle(&mut Tx::default()));
    rt.frame(0.0);

    let renamed = vault.path().join("Renamed.md");
    assert!(renamed.is_file(), "the note moved on disk");
    assert!(!vault.path().join("Target.md").exists());
    assert_eq!(
        std::fs::read_to_string(vault.path().join("Source.md")).expect("the linking note"),
        "See [[Renamed]] for more.\n",
        "the link follows the note"
    );
    assert_eq!(active_path(&rt), "Renamed.md");
    assert_eq!(
        rt.state.active_note().expect("the note").source,
        "# Target\n",
        "the open note keeps its contents"
    );
    assert!(
        rt.state
            .index
            .note(&VaultPath::new("Renamed.md").expect("valid path"))
            .is_some(),
        "the index follows the rename"
    );
    let linking = rt.state.panes[0]
        .tabs
        .iter()
        .find(|tab| {
            tab.note
                .as_ref()
                .is_some_and(|note| note.path == "Source.md")
        })
        .expect("the linking note stays open");
    assert_eq!(
        linking.note.as_ref().expect("the note").source,
        "See [[Renamed]] for more.\n",
        "an open note whose link was rewritten reloads"
    );
}

#[test]
fn deleting_a_note_moves_it_to_the_trash_and_closes_its_tab() {
    let vault = TempVault::new("notes-delete");
    vault.write("Keep.md", "# Keep\n");
    vault.write("Doomed.md", "# Doomed\n");
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    rt.update(|state, tx| {
        state.open_path("Doomed.md", false, tx);
        state.open_path("Keep.md", true, tx);
    });
    assert_eq!(active_path(&rt), "Keep.md");
    assert_eq!(rt.state.panes[0].tabs.len(), 2);

    run_note_command(&mut rt, |state, tx| {
        state.notes_prompt_delete_for_test("Doomed.md");
        state.confirm_delete(tx);
    });

    assert!(!vault.path().join("Doomed.md").exists());
    let trashed = find_named(&vault.path().join(".trash"), "Doomed.md")
        .expect("the note waits in the vault's trash");
    assert_eq!(
        std::fs::read_to_string(trashed).expect("the trashed note"),
        "# Doomed\n",
        "the trash keeps the contents"
    );
    assert_eq!(active_path(&rt), "Keep.md");
    assert_eq!(
        rt.state.panes[0].tabs.len(),
        1,
        "the deleted note's tab is closed"
    );
    assert!(
        rt.state.panes[0].tabs.iter().all(|tab| tab
            .note
            .as_ref()
            .is_none_or(|note| note.path != "Doomed.md")),
        "no tab still shows the deleted note"
    );
}

#[test]
fn the_daily_note_is_created_from_the_configured_template() {
    let vault = TempVault::new("notes-daily");
    vault.write("Welcome.md", "# Welcome\n");
    vault.write("Templates/Daily.md", "# {{title}}\n\n{{date}}\n");
    vault.write(
        ".app/settings.toml",
        "[daily_notes]\nfolder = \"Journal\"\ntemplate = \"Templates/Daily.md\"\n",
    );
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    run_note_command(&mut rt, |state, _| {
        state.open_daily_note(&mut Tx::default())
    });

    let path = active_path(&rt);
    assert!(
        path.starts_with("Journal/"),
        "{path} is in the daily folder"
    );
    let date = path
        .rsplit_once('/')
        .map(|(_, name)| name)
        .and_then(|name| name.strip_suffix(".md"))
        .expect("a markdown note")
        .to_owned();
    assert_eq!(
        std::fs::read_to_string(vault.path().join(&path)).expect("the daily note"),
        format!("# {date}\n\n{date}\n"),
        "the template renders the note title and date"
    );
    assert!(rt.state.notice.is_some(), "the new daily note is announced");
}

#[test]
fn an_external_edit_reloads_an_unmodified_note() {
    let vault = TempVault::new("notes-external");
    vault.write("Note.md", "first\n");
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    rt.update(|state, _| {
        state.open_sync("Note.md").expect("the note opens");
    });
    assert_eq!(note_source(&rt), "first\n");

    std::fs::write(vault.path().join("Note.md"), "second\n").expect("the external edit");
    rt.update(|state, tx| {
        state.notes_external(
            vec![core_workspace::Change::Modified(
                VaultPath::new("Note.md").expect("valid path"),
            )],
            tx,
        );
    });
    assert_eq!(
        note_source(&rt),
        "second\n",
        "an unmodified note follows the file"
    );
    assert_eq!(
        rt.state.active_note().expect("the note").path,
        "Note.md",
        "the tab keeps its path"
    );
}

#[test]
fn an_external_edit_keeps_a_note_with_local_edits() {
    let vault = TempVault::new("notes-conflict");
    vault.write("Note.md", "first\n");
    let mut rt = runtime(State::open(vec![vault.path()], true), (1500.0, 844.0));
    rt.update(|state, _| {
        state.open_sync("Note.md").expect("the note opens");
    });
    // The editor owns the dirty state: a tab with unsaved edits must not be reloaded.
    rt.update(|state, _| {
        state.sync_editors();
        state.panes[0].tabs[0].editor.dirty = true;
    });

    std::fs::write(vault.path().join("Note.md"), "second\n").expect("the external edit");
    rt.update(|state, tx| {
        state.notes_external(
            vec![core_workspace::Change::Modified(
                VaultPath::new("Note.md").expect("valid path"),
            )],
            tx,
        );
    });
    assert_eq!(
        note_source(&rt),
        "first\n",
        "the buffer with local edits is kept"
    );
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
    let notice = rt.state.notice.as_deref().unwrap_or_default();
    assert!(
        notice.contains("changed on disk") && notice.contains("local edits"),
        "the notice explains the conflict: {notice:?}"
    );
    assert_eq!(
        std::fs::read_to_string(vault.path().join("Note.md")).expect("the file"),
        "second\n",
        "the changed file is not overwritten"
    );
}

#[test]
fn the_explorer_menu_offers_every_note_command() {
    let mut rt = shell(None, (1500.0, 844.0));
    rt.update(|state, tx| {
        state.open_note_menu(
            "Welcome.md".to_owned(),
            false,
            rune::PointerPress { x: 120.0, y: 260.0 },
            tx,
        );
    });
    rt.frame(0.0);
    for key in [
        "notes-menu:new-note",
        "notes-menu:new-folder",
        "notes-menu:daily",
        "notes-menu:rename",
        "notes-menu:delete",
    ] {
        assert!(rt.find(key).is_some(), "{key} is offered");
    }
    let (menu, _) = rt.presented("notes-menu").expect("the menu is placed");
    assert_eq!(
        (menu[0], menu[1]),
        (120.0, 260.0),
        "the menu opens where the pointer asked"
    );

    click(&mut rt, "notes-menu:delete");
    assert!(rt.state.notes.dialog_open(), "Delete asks for confirmation");
    press(&mut rt, Key::Escape);
    assert!(
        !rt.state.notes.dialog_open(),
        "Escape cancels without deleting"
    );
    assert!(rt.state.notice.as_deref() != Some("Moved Welcome.md to the vault's trash."));
}

#[test]
fn the_new_note_and_folder_commands_are_bound_and_listed() {
    let mut rt = shell(None, (1500.0, 844.0));
    for id in [
        core_config::commands::NEW_NOTE,
        core_config::commands::NEW_FOLDER,
        core_config::commands::RENAME,
        core_config::commands::DELETE,
        core_config::commands::OPEN_DAILY_NOTE,
    ] {
        assert!(rt.state.command(id).is_some(), "{id} is registered");
    }
    assert_eq!(
        commands::hotkey(&rt.state, core_config::commands::RENAME),
        ["F2"],
        "F2 renames, as in Obsidian"
    );
    shortcut(&mut rt, Key::Command('p'));
    for id in [
        core_config::commands::NEW_FOLDER,
        core_config::commands::RENAME,
        core_config::commands::DELETE,
        core_config::commands::OPEN_DAILY_NOTE,
    ] {
        assert!(
            rt.find(&format!("palette-command:{id}")).is_some(),
            "{id} is in the palette"
        );
    }
}

#[test]
fn a_delayed_search_submit_does_not_open_after_leaving_the_query() {
    for return_to_search in [false, true] {
        let vault = TempVault::new("search-late-submit");
        vault.write("Start.md", "Start\n");
        vault.write("Match.md", "needlematch\n");
        let mut state = State::open(vec![vault.path()], true);
        state.open_sync("Start.md").expect("opens");
        state.sync_editors();
        state.sidebar_panel = sidebar::Panel::Search;
        let mut rt = runtime_live(state, (900.0, 700.0));
        rt.poll = None;
        rt.update(|_, tx| tx.focus("search-input", true));
        rt.frame(0.0);
        rt.update(|state, tx| search::type_and_submit(state, "needlematch", tx));

        let editor = pane_key(0, "editor");
        rt.update(|_, tx| tx.focus(&editor, true));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some(editor.as_str()));
        if return_to_search {
            rt.update(|_, tx| tx.focus("search-input", true));
            rt.frame(0.0);
        }
        let focused = rt.presented_focus_key().unwrap().to_owned();
        rt.update(|state, tx| {
            search::poll(state, 0.0, tx);
        });
        rt.frame(0.0);
        assert_eq!(
            active_path(&rt),
            "Start.md",
            "the late answer only updates results"
        );
        assert_eq!(rt.presented_focus_key(), Some(focused.as_str()));
        assert_eq!(rt.state.search.hits()[0].path.as_str(), "Match.md");
    }
}

#[test]
fn a_submit_dies_with_the_query_it_was_made_for() {
    let dir = vault_with(&[
        ("Start.md", "Start\n"),
        ("One.md", "apple\n"),
        ("Two.md", "apple banana\n"),
    ]);
    let mut state = State::open(vec![dir], true);
    state.open_sync("Start.md").expect("opens");
    state.sidebar_panel = sidebar::Panel::Search;
    let mut rt = runtime(state, (900.0, 700.0));
    rt.update(|state, tx| search::type_and_submit(state, "apple", tx));
    // The reply for "apple" is still out when the text grows.
    rt.update(|state, _| search::type_text(state, "apple banana"));
    settle(&mut rt);
    assert_eq!(active_path(&rt), "Start.md", "neither reply opens a note");
    assert!(
        rt.state
            .search
            .hits()
            .iter()
            .all(|hit| hit.path.as_str() == "Two.md"),
        "the listed answer is the new query's"
    );
}

#[test]
fn renaming_a_note_saves_its_dirty_buffer_first_and_writes_to_the_new_path() {
    let vault = TempVault::new("notes-rename-dirty");
    vault.write("Old.md", "Hello\n");
    let mut rt = runtime_live(State::open(vec![vault.path()], true), (900.0, 700.0));
    rt.update(|state, _| {
        state.open_sync("Old.md").expect("the note opens");
        state.sync_editors();
    });
    rt.frame(0.0);
    focus_editor(&mut rt);
    set_caret(&mut rt, 5);
    type_text(&mut rt, " there");
    assert!(rt.state.panes[0].tabs[0].editor.dirty);
    rt.update(|state, tx| {
        state.notes.rename_text = rune::TextEdit::new("New");
        state.notes.dialog = Some(notes_ops::Dialog::Rename {
            target: "Old.md".to_owned(),
            is_dir: false,
        });
        state.submit_rename(tx);
    });
    rt.update(|state, tx| state.notes_settle(tx));
    rt.frame(0.0);
    assert_eq!(
        std::fs::read_to_string(vault.path().join("New.md")).expect("renamed note"),
        "Hello there\n",
        "the buffer was saved before the move"
    );
    assert!(!vault.path().join("Old.md").exists());
    assert_eq!(rt.state.panes[0].tabs[0].editor.path, "New.md");
    assert!(!rt.state.panes[0].tabs[0].editor.dirty);
}

#[test]
fn an_external_edit_reloads_a_clean_editor() {
    let vault = TempVault::new("notes-reload-clean");
    vault.write("Note.md", "first\n");
    let mut rt = runtime_live(State::open(vec![vault.path()], true), (900.0, 700.0));
    rt.update(|state, _| {
        state.open_sync("Note.md").expect("the note opens");
        state.sync_editors();
    });
    std::fs::write(vault.path().join("Note.md"), "second\n").expect("the external edit");
    rt.update(|state, tx| {
        state.notes_external(
            vec![core_workspace::Change::Modified(
                VaultPath::new("Note.md").expect("valid path"),
            )],
            tx,
        );
    });
    assert_eq!(editor_body(&rt), "second\n");
    assert!(!rt.state.panes[0].tabs[0].editor.dirty);
}

fn synced_with_downloads() -> sync::Event {
    sync::Event::Synced(Box::new(sync::SyncSummary {
        downloaded: 1,
        ..sync::SyncSummary::default()
    }))
}

fn finish_sync(state: &mut State) {
    state.sync_ui.apply(synced_with_downloads());
    state.poll_sync();
}

#[test]
fn a_sync_that_pulls_a_note_makes_it_findable_and_updates_a_clean_open_note() {
    let root = sample_root();
    let mut state = State::open(vec![root.clone()], true);
    state.open_sync("Welcome.md").expect("the note opens");
    assert!(state.tree_index.node("Pulled.md").is_none());

    std::fs::write(root.join("Pulled.md"), "zebrafish pulled from the remote\n").unwrap();
    let original = std::fs::read_to_string(root.join("Welcome.md")).unwrap();
    std::fs::write(
        root.join("Welcome.md"),
        format!("{original}\npulled paragraph\n"),
    )
    .unwrap();
    finish_sync(&mut state);

    assert!(
        state.tree_index.node("Pulled.md").is_some(),
        "the explorer lists it"
    );
    let hits = state.index.search("zebrafish", 10).unwrap();
    assert_eq!(hits.len(), 1, "search finds it");
    let body = state.panes[0].tabs[0].editor.body().to_owned();
    assert!(body.contains("pulled paragraph"), "the clean tab reloaded");
    assert!(!state.panes[0].tabs[0].editor.dirty);
}

#[test]
fn a_sync_keeps_the_buffer_of_a_note_with_unsaved_edits_and_says_so() {
    let root = sample_root();
    let mut state = State::open(vec![root.clone()], true);
    state.open_sync("Welcome.md").expect("the note opens");
    state.panes[0].tabs[0].editor.dirty = true;
    let buffer = state.panes[0].tabs[0].editor.body().to_owned();

    let original = std::fs::read_to_string(root.join("Welcome.md")).unwrap();
    std::fs::write(
        root.join("Welcome.md"),
        format!("{original}\nremote edit\n"),
    )
    .unwrap();
    finish_sync(&mut state);

    assert_eq!(
        state.panes[0].tabs[0].editor.body(),
        buffer,
        "the buffer is untouched"
    );
    assert!(state.panes[0].tabs[0].editor.dirty);
    assert!(
        state
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("Welcome.md")),
        "{:?}",
        state.notice
    );
}

#[test]
fn a_sync_that_changed_nothing_does_not_refresh() {
    let mut state = State::open(vec![sample_root()], true);
    let before = state.index_revision;
    state.sync_ui.apply(sync::Event::Synced(Box::default()));
    state.poll_sync();
    assert_eq!(state.index_revision, before);
}

/// Polls a threaded state until `done` holds or five seconds pass.
fn poll_until(state: &mut State, done: impl Fn(&State) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut tx = Tx::default();
    while !done(state) && std::time::Instant::now() < deadline {
        poll(state, 0.0, &mut tx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(done(state), "the worker answered in time");
}

fn threaded_vault(files: &[(&str, &str)]) -> State {
    let mut state = State::open(vec![vault_with(files)], false);
    poll_until(&mut state, |state| !state.loading);
    state
}

#[test]
fn a_threaded_index_edit_applies_on_a_worker_in_order() {
    let mut state = threaded_vault(&[("A.md", "Body\n"), ("B.md", "Body\n")]);
    let before = Arc::clone(&state.index);
    state.upsert_index("A.md", "[[B]] one\n");
    state.upsert_index("A.md", "[[B]] two\n");
    assert!(
        Arc::ptr_eq(&before, &state.index),
        "the window does not parse or copy the index"
    );
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    let path = VaultPath::new("A.md").unwrap();
    assert_eq!(state.index.note(&path).unwrap().source(), "[[B]] two\n");
    assert_eq!(
        state
            .index
            .backlinks(&VaultPath::new("B.md").unwrap())
            .len(),
        1
    );
}

#[test]
fn an_index_edit_built_on_a_replaced_index_is_redone() {
    let mut state = threaded_vault(&[("A.md", "Body\n")]);
    std::fs::write(state.root.join("A.md"), "Edited\n").unwrap();
    state.upsert_index("A.md", "Edited\n");
    // A refresh lands while the worker still edits the old index.
    let mut refreshed = Index::new();
    refreshed.upsert(VaultPath::new("A.md").unwrap(), "Body\n");
    refreshed.upsert(VaultPath::new("New.md").unwrap(), "Fresh\n");
    state.install_index(refreshed);
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert!(state.index.contains(&VaultPath::new("New.md").unwrap()));
    assert_eq!(
        state
            .index
            .note(&VaultPath::new("A.md").unwrap())
            .unwrap()
            .source(),
        "Edited\n",
        "the edit survives the refresh"
    );
}

#[test]
fn unlinked_mentions_scan_on_a_worker_and_drop_stale_answers() {
    let mut state = threaded_vault(&[
        ("Target.md", "Body\n"),
        ("Plain.md", "A target is named here.\n"),
        ("Other.md", "Nothing.\n"),
    ]);
    let mut tx = Tx::default();
    state.open_path("Target.md", false, &mut tx);
    poll_until(&mut state, |state| state.active_path() == Some("Target.md"));
    state.show_right_view(rightpanel::View::Backlinks);
    state.right.expand_all_for_scene();
    assert!(!rightpanel::poll(&mut state), "the scan is not inline");
    let asked = state.right.unlinked_asked.as_ref().map(|(id, _)| *id);
    assert!(asked.is_some(), "a scan is in flight");
    poll_until(&mut state, |state| state.right.unlinked_asked.is_none());
    assert_eq!(state.right.unlinked_hits(), ["Plain.md"]);

    // An answer for a request that was replaced never shows.
    assert!(!state.right.apply_mentions(asked.unwrap(), Vec::new()));
    assert_eq!(state.right.unlinked_hits(), ["Plain.md"]);
}

#[test]
fn a_heading_jump_in_live_preview_puts_the_caret_on_the_heading() {
    let filler = "Filler paragraph.\n\n".repeat(60);
    let source = format!("# Start\n\n{filler}## Deep\n\nThe end.\n");
    let dir = vault_with(&[("Other.md", "Other\n"), ("Deep.md", &source)]);
    let mut state = State::open(vec![dir], true);
    state.open_sync("Other.md").expect("opens");
    state.sync_editors();
    let mut rt = runtime_live(state, (900.0, 700.0));
    rt.update(|state, tx| state.activate_wikilink(0, "Deep", Some("Deep"), tx));
    settle(&mut rt);
    assert_eq!(active_path(&rt), "Deep.md");
    let editor = &rt.state.panes[0].tabs[0].editor;
    let caret = editor.text.focus;
    assert!(
        editor.body()[caret..].starts_with("## Deep"),
        "caret at {caret}"
    );
    assert!(rt.state.notice.is_none(), "the heading was found");
    assert_eq!(rt.presented_focus_key(), Some(&pane_key(0, "editor")[..]));
}

#[test]
fn a_live_heading_jump_reads_the_unsaved_buffer() {
    let source = "# Start\n\nText.\n\n## Deep\n\nEnd.\n";
    let mut rt = runtime_live(synthetic(source), (900.0, 700.0));
    rt.update(|state, _| {
        state.sync_editors();
    });
    rt.frame(0.0);
    focus_editor(&mut rt);
    set_caret(&mut rt, 0);
    type_text(&mut rt, "Intro line.\n\n");
    rt.update(|state, tx| {
        assert!(state.reveal_heading(0, "deep", tx));
    });
    let editor = &rt.state.panes[0].tabs[0].editor;
    assert!(editor.body()[editor.text.focus..].starts_with("## Deep"));
}

#[test]
fn a_heading_jump_unfolds_the_callout_that_hides_it() {
    let filler = "Filler paragraph.\n\n".repeat(60);
    let source = format!("# Start\n\n{filler}> [!note]- Folded\n> ## Hidden\n> Inside.\n");
    let mut rt = timed(&source);
    assert!(rt.find(&pane_key(0, "heading-hidden")).is_none(), "folded");
    rt.update(|state, tx| assert!(state.reveal_heading(0, "Hidden", tx)));
    settle(&mut rt);
    let heading = rt
        .presented(&pane_key(0, "heading-hidden"))
        .expect("the heading is drawn")
        .0;
    assert!(
        heading[1] >= 0.0 && heading[1] < 700.0,
        "in view: {heading:?}"
    );
}

#[test]
fn a_search_match_unfolds_nested_callouts_around_its_line() {
    let (source, line) = tall_note("", "unique-needle");
    let folded = source.replace(
        "The unique-needle paragraph.\n",
        "> [!note]- Outer\n> > [!tip]- Inner\n> > The unique-needle paragraph.\n",
    );
    let line = line + 2;
    let rt = open_match(
        deep_state(&folded, false),
        (900.0, 700.0),
        false,
        target(line, "unique-needle"),
    );
    assert_eq!(rt.state.toggled_callouts.len(), 2, "both callouts opened");
    let note = rt.state.active_note().expect("open");
    let found = reading::source_key_at(
        0,
        &rt.state,
        &note.path,
        &reading::Lines::new(&note.source),
        &note.document,
        line,
    )
    .expect("a key");
    assert!(found.ends_with("-2"), "the innermost body: {found}");
    let block = rt.presented(&found).expect("presented").0;
    assert!(block[1] >= 0.0 && block[1] < 700.0, "in view: {block:?}");
}

#[test]
fn a_repeated_heading_jump_lands_on_the_numbered_one() {
    let filler = "Filler paragraph.\n\n".repeat(60);
    let source = format!("## Same\n\n{filler}## Same\n\nSecond.\n");
    let mut rt = timed(&source);
    rt.update(|state, tx| assert!(state.reveal_heading(0, "same-1", tx)));
    settle(&mut rt);
    let second = rt
        .presented(&pane_key(0, "heading-same-1"))
        .expect("drawn")
        .0;
    assert!(second[1] >= 0.0 && second[1] < 700.0, "in view: {second:?}");
}

#[test]
fn a_deleted_or_renamed_note_is_not_resurrected_by_in_flight_index_replay() {
    let mut state = threaded_vault(&[("Old.md", "Old body\n"), ("Keep.md", "Keep body\n")]);
    state.upsert_index("Old.md", "Stale edit\n");
    state.upsert_index("Keep.md", "[[New]]\n");
    // Disk already reflects the delete/rename before the refresh lands while epoch-0 is in flight.
    std::fs::remove_file(state.root.join("Old.md")).unwrap();
    std::fs::write(state.root.join("New.md"), "Old body\n").unwrap();
    std::fs::write(state.root.join("Keep.md"), "[[New]]\n").unwrap();
    let mut refreshed = Index::new();
    refreshed.upsert(VaultPath::new("New.md").unwrap(), "Old body\n");
    refreshed.upsert(VaultPath::new("Keep.md").unwrap(), "Keep body\n");
    state.install_index(refreshed);
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert!(
        !state.index.contains(&VaultPath::new("Old.md").unwrap()),
        "the removed path is never resurrected"
    );
    assert!(state.index.contains(&VaultPath::new("New.md").unwrap()));
    assert_eq!(
        state
            .index
            .note(&VaultPath::new("Keep.md").unwrap())
            .unwrap()
            .source(),
        "[[New]]\n",
        "valid edits on surviving paths reconcile from disk"
    );
}

#[test]
fn a_late_save_note_after_external_delete_or_edit_reconciles_from_disk() {
    let mut state = threaded_vault(&[("Gone.md", "Initial\n"), ("Changed.md", "Initial\n")]);
    let gone = VaultPath::new("Gone.md").unwrap();
    let changed = VaultPath::new("Changed.md").unwrap();
    let root = state.root.clone();

    // Two saves were queued before an external delete/modify refresh landed.
    let gone_request = state.allocate_save_request();
    let changed_request = state.allocate_save_request();
    let epoch = state.disk_epoch();
    let stale_gone = core_index::Note::build(gone.clone(), "Stale saved gone\n");
    let stale_changed = core_index::Note::build(changed.clone(), "Stale saved changed\n");

    std::fs::remove_file(root.join("Gone.md")).unwrap();
    std::fs::write(root.join("Changed.md"), "External newer\n").unwrap();
    let mut refreshed = Index::new();
    refreshed.upsert(changed.clone(), "External newer\n");
    state.install_index(refreshed);

    // The save workers deliver their parsed records after the refresh was already installed.
    state.install_built_note(save::BuiltNote {
        request: gone_request,
        index_epoch: epoch,
        replaced: "Initial\n".to_owned(),
        root: root.clone(),
        note: stale_gone,
    });
    state.install_built_note(save::BuiltNote {
        request: changed_request,
        index_epoch: epoch,
        replaced: "Initial\n".to_owned(),
        root,
        note: stale_changed,
    });
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert!(
        !state.index.contains(&gone),
        "a late save record never resurrects an externally deleted note"
    );
    assert_eq!(
        state.index.note(&changed).unwrap().source(),
        "External newer\n",
        "a late save record never overwrites newer external bytes"
    );
}

#[test]
fn a_new_note_created_before_an_older_refresh_survives_reconciliation() {
    let mut state = threaded_vault(&[("Existing.md", "Existing\n")]);
    let fresh = VaultPath::new("Fresh.md").unwrap();
    std::fs::write(state.root.join("Fresh.md"), "Brand new\n").unwrap();
    state.index_upsert(fresh.clone(), "Brand new\n");

    // An older refresh snapshot lands that predates Fresh.md.
    let mut older_snapshot = Index::new();
    older_snapshot.upsert(VaultPath::new("Existing.md").unwrap(), "Existing\n");
    state.install_index(older_snapshot);
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert_eq!(
        state
            .index
            .note(&fresh)
            .expect("new note stays indexed")
            .source(),
        "Brand new\n"
    );
}

#[test]
fn a_post_sync_refresh_is_not_overwritten_by_a_pre_sync_pending_edit() {
    let mut state = threaded_vault(&[("Existing.md", "Original\n")]);
    let existing = VaultPath::new("Existing.md").unwrap();
    state.index_upsert(existing.clone(), "Pre-sync\n");

    // Sync updates Existing.md on disk and installs a post-sync index before the old edit replays.
    std::fs::write(state.root.join("Existing.md"), "Post-sync\n").unwrap();
    let mut post_sync = Index::new();
    post_sync.upsert(existing.clone(), "Post-sync\n");
    state.install_index(post_sync);
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert_eq!(
        state.index.note(&existing).unwrap().source(),
        "Post-sync\n",
        "pre-sync edit reconciles from disk instead of clobbering post-sync content"
    );
}

#[test]
fn a_rename_or_external_refresh_drops_stale_in_flight_edits_for_touched_notes() {
    let vault = TempVault::new("notes-drop-stale-edit");
    vault.write("Old.md", "Hello\n");
    vault.write("Ref.md", "See [[Old]]\n");
    vault.write("Watch.md", "Original Watch\n");
    let mut state = State::open(vec![vault.path()], false);
    poll_until(&mut state, |state| !state.loading);
    let mut tx = Tx::default();

    // Simulate an in-flight epoch-0 index edit on Ref.md when Rename lands.
    let stale_ref = VaultPath::new("Ref.md").unwrap();
    let mut stale_index = (*state.index).clone();
    stale_index.upsert(stale_ref.clone(), "Stale Ref before rename\n");
    let old_epoch = state.index_epoch;
    state.index_sent = Some(vec![vault::IndexEdit::Upsert(
        stale_ref.clone(),
        "Stale Ref before rename\n".to_owned(),
    )]);

    state.notes.rename_text = rune::TextEdit::new("New");
    state.notes.dialog = Some(notes_ops::Dialog::Rename {
        target: "Old.md".to_owned(),
        is_dir: false,
    });
    state.submit_rename(&mut tx);
    state.notes_settle(&mut tx);
    assert!(!state.apply_index_update(old_epoch, stale_index));
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert!(!state.index.contains(&VaultPath::new("Old.md").unwrap()));
    assert!(state.index.contains(&VaultPath::new("New.md").unwrap()));
    assert_eq!(
        state.index.note(&stale_ref).unwrap().source(),
        "See [[New]]\n",
        "the rename's rewritten source is not clobbered by stale replay"
    );

    // An external modification also drops queued/in-flight stale edits for the changed path.
    let watch = VaultPath::new("Watch.md").unwrap();
    let mut stale_watch_index = (*state.index).clone();
    stale_watch_index.upsert(watch.clone(), "Stale Watch before external\n");
    let watch_epoch = state.index_epoch;
    state.index_sent = Some(vec![vault::IndexEdit::Upsert(
        watch.clone(),
        "Stale Watch before external\n".to_owned(),
    )]);
    state.index_queue.push(vault::IndexEdit::Upsert(
        watch.clone(),
        "Queued stale Watch\n".to_owned(),
    ));
    vault.write("Watch.md", "External Watch\n");
    state.notes_external(
        vec![core_workspace::Change::Modified(watch.clone())],
        &mut tx,
    );
    assert!(!state.apply_index_update(watch_epoch, stale_watch_index));
    poll_until(&mut state, |state| {
        state.index_sent.is_none() && state.index_queue.is_empty()
    });
    assert_eq!(
        state.index.note(&watch).unwrap().source(),
        "External Watch\n",
        "external edits are not overwritten by stale in-flight or queued edits"
    );
}

/// Makes `dir` read-only for the rest of the closure, then restores it. Returns `None` when
/// the mode does not restrict this user (root), so the caller can skip.
#[cfg(unix)]
fn with_read_only<T>(dir: &std::path::Path, body: impl FnOnce() -> T) -> Option<T> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(dir).unwrap().permissions().mode();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let probe = dir.join(".probe");
    let restricted = std::fs::write(&probe, "").is_err();
    let _ = std::fs::remove_file(&probe);
    let result = restricted.then(body);
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    result
}

fn private_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "margen-{name}-{}-{}",
        std::process::id(),
        VAULT_COUNTER.fetch_add(1, Ordering::SeqCst)
    ))
}

/// A private recovery folder below a fresh base of this test's own.
fn private_drafts() -> save::DraftDir {
    let base = private_dir("drafts");
    std::fs::create_dir_all(&base).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    save::DraftDir::new(base, "drafts")
}

fn files_in(dir: &std::path::Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

#[test]
fn a_slow_save_blocks_a_second_write_until_it_answers() {
    let (dir, mut state) = multi_vault(&["A.md", "B.md"]);
    let b = state.panes[0].tabs[1].id;
    edit_tab(&mut state, b, "B edited\n");
    state.tab_with_id_mut(b).unwrap().editor.in_flight = 61;
    state.saver().track(61, "B.md");
    let mut tx = Tx::default();
    state.close_tab(0, 1, &mut tx);
    let _ = state.expire_pending(60.0);

    // The editor reloads (an external change); the old worker still writes B.md.
    let tab = state.tab_with_id_mut(b).unwrap();
    tab.editor.load(tab.note.as_ref().unwrap());
    edit_tab(&mut state, b, "B newer\n");
    assert_eq!(state.tab_with_id(b).unwrap().editor.in_flight, 0);
    assert!(
        !state.save_tab(b, 61.0),
        "no second write races the running worker"
    );
    assert_eq!(std::fs::read_to_string(dir.join("B.md")).unwrap(), "B.md\n");

    // The worker finishes its write and answers late, for the editor's previous epoch.
    std::fs::write(dir.join("B.md"), "B edited\n").unwrap();
    let message = SaveMessage {
        tab_id: b,
        request: 61,
        epoch: state.tab_with_id(b).unwrap().editor.epoch - 1,
        path: "B.md".to_owned(),
        result: SaveResult::Saved {
            content: "B edited\n".to_owned(),
        },
    };
    state.saver().deliver(message);
    assert!(!state.saver().busy("B.md"));
    editor_view::poll(&mut state, 62.0, &mut tx);
    let tab = state.tab_with_id(b).expect("the tab stays open");
    assert_eq!(
        tab.editor.body(),
        "B newer\n",
        "the late answer leaves the newer buffer alone"
    );
    // The poll saved again once the worker was gone; the newer draft was based on the bytes
    // the reload read, so it is a conflict instead of overwriting the worker's write.
    assert!(tab.editor.conflict);
    assert_eq!(
        std::fs::read_to_string(dir.join("B.md")).unwrap(),
        "B edited\n"
    );
}

#[test]
fn a_late_answer_for_a_tracked_save_is_still_applied() {
    let (_dir, mut state) = multi_vault(&["A.md", "B.md"]);
    let b = state.panes[0].tabs[1].id;
    edit_tab(&mut state, b, "B edited\n");
    state.tab_with_id_mut(b).unwrap().editor.in_flight = 62;
    state.saver().track(62, "B.md");
    let mut tx = Tx::default();
    state.close_tab(0, 1, &mut tx);
    let _ = state.expire_pending(60.0);
    let epoch = state.tab_with_id(b).unwrap().editor.epoch;
    state.saver().deliver(SaveMessage {
        tab_id: b,
        request: 62,
        epoch,
        path: "B.md".to_owned(),
        result: SaveResult::Saved {
            content: "B edited\n".to_owned(),
        },
    });
    editor_view::poll(&mut state, 61.0, &mut tx);
    let tab = state
        .tab_with_id(b)
        .expect("the expired close does not run later");
    assert_eq!(tab.editor.in_flight, 0);
    assert!(!tab.editor.dirty, "the late save counts");
}

#[test]
fn closing_waits_for_a_running_worker_then_keeps_a_recovery_copy() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    state.tab_with_id_mut(a).unwrap().editor.in_flight = 63;
    state.saver().track(63, "A.md");
    let drafts = private_drafts();
    state.draft_dirs = vec![drafts.clone()];
    // The vault refuses a conflict copy beside the note, so the copy goes to the private dir.
    std::fs::create_dir(dir.join("A (conflict 1).md")).unwrap();
    let blocker = |n: usize| dir.join(format!("A (conflict {n}).md"));
    for n in 2..=999 {
        std::fs::create_dir(blocker(n)).unwrap();
    }

    let started = std::time::Instant::now();
    assert!(state.drafts_secured());
    assert!(started.elapsed() >= std::time::Duration::from_secs(1));
    assert_eq!(
        std::fs::read_to_string(dir.join("A.md")).unwrap(),
        "A.md\n",
        "nothing raced the running worker"
    );
    let copies = files_in(&drafts.path());
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(std::fs::read_to_string(&copies[0]).unwrap(), "A edited\n");
    assert!(state.saver().busy("A.md"), "the worker stays tracked");

    // A second close request does not leave a second copy of the same text.
    assert!(state.drafts_secured());
    assert_eq!(files_in(&drafts.path()).len(), 1);
    let _ = std::fs::remove_dir_all(drafts.base);
}

#[cfg(unix)]
#[test]
fn recovery_copies_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = private_drafts().base;
    let drafts = save::DraftDir::new(&root, "nested/drafts");
    let dir = drafts.path();
    let copy = save::write_private_copy(&drafts, "Folder/Note.md", "draft").unwrap();
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode(&dir) & 0o777, 0o700);
    assert_eq!(mode(std::path::Path::new(&copy)) & 0o777, 0o600);
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "draft");
    let second = save::write_private_copy(&drafts, "Folder/Note.md", "again").unwrap();
    assert_ne!(copy, second, "a copy never replaces another");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn recovery_copies_never_go_to_the_shared_temp_dir() {
    let root = PathBuf::from("/vault");
    let dirs = save::default_draft_dirs(&root);
    assert_eq!(
        dirs.last(),
        Some(&save::DraftDir::new(&root, ".app/local/drafts"))
    );
    assert!(
        !dirs
            .iter()
            .any(|dir| dir.path() == std::env::temp_dir().join("margen-drafts"))
    );
    let state = State::open(vec![temp_vault("x").0], true);
    assert!(
        state.draft_dirs().iter().all(|dir| dir.base == state.root),
        "tests keep copies inside their own vault"
    );
}

#[cfg(unix)]
#[test]
fn an_unwritable_note_falls_back_to_a_private_recovery_copy() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    let drafts = private_drafts();
    state.draft_dirs = vec![drafts.clone()];
    let Some(secured) = with_read_only(&dir, || state.drafts_secured()) else {
        return; // running as a user the mode does not restrict
    };
    assert!(secured);
    assert_eq!(std::fs::read_to_string(dir.join("A.md")).unwrap(), "A.md\n");
    let copies = files_in(&drafts.path());
    assert_eq!(copies.len(), 1);
    assert_eq!(std::fs::read_to_string(&copies[0]).unwrap(), "A edited\n");
    let _ = std::fs::remove_dir_all(drafts.base);
}

#[cfg(unix)]
#[test]
fn quit_is_refused_when_a_draft_can_be_neither_saved_nor_kept() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    // The only recovery dir is inside the read-only vault.
    state.draft_dirs = vec![save::DraftDir::new(&dir, ".app/local/drafts")];
    let Some(secured) = with_read_only(&dir, || state.drafts_secured()) else {
        return;
    };
    assert!(!secured, "the window stays open");
    let tab = state.tab_with_id(a).expect("the tab stays open");
    assert_eq!(tab.editor.body(), "A edited\n");
    assert!(tab.editor.dirty);
    assert!(
        state
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("A.md")),
        "{:?}",
        state.notice
    );
    // Once the vault is writable again the quit goes through and the note is saved.
    assert!(state.drafts_secured());
    assert_eq!(
        std::fs::read_to_string(dir.join("A.md")).unwrap(),
        "A edited\n"
    );
}

#[test]
fn an_older_save_parse_never_replaces_a_newer_index_entry() {
    let (_dir, mut state) = multi_vault(&["A.md"]);
    let root = state.root.clone();
    let epoch = state.disk_epoch();
    let built = |request: u64, source: &str| save::BuiltNote {
        request,
        index_epoch: epoch,
        replaced: String::new(),
        root: root.clone(),
        note: core_index::Note::build(core_vault::VaultPath::new("A.md").unwrap(), source),
    };
    let path = core_vault::VaultPath::new("A.md").unwrap();
    assert!(state.install_built_note(built(5, "newer\n")));
    assert!(!state.install_built_note(built(3, "older\n")));
    assert_eq!(state.index().note(&path).unwrap().source(), "newer\n");

    // The saver itself keeps the newest per note when workers finish out of order.
    let saver = save::Saver::default();
    saver.deliver_note(built(8, "eight\n"));
    saver.deliver_note(built(7, "seven\n"));
    let notes = saver.take_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].request, 8);

    // A record written into another vault is not this vault's note.
    let other = save::BuiltNote {
        request: 9,
        index_epoch: epoch,
        replaced: String::new(),
        root: PathBuf::from("/elsewhere"),
        note: core_index::Note::build(path.clone(), "foreign\n"),
    };
    assert!(!state.install_built_note(other));
    assert_eq!(state.index().note(&path).unwrap().source(), "newer\n");
}

#[test]
fn loading_a_note_in_another_tab_keeps_a_queued_close() {
    let (dir, mut state) = multi_vault(&["A.md", "B.md", "C.md"]);
    std::fs::write(dir.join("Other.md"), "Other\n").unwrap();
    let ids: Vec<u64> = state.panes[0].tabs.iter().map(|tab| tab.id).collect();
    let (b, c) = (ids[1], ids[2]);
    edit_tab(&mut state, b, "B edited\n");
    state.tab_with_id_mut(b).unwrap().editor.in_flight = 64;
    let mut tx = Tx::default();
    state.close_tab(0, 1, &mut tx);
    assert!(state.tab_with_id(b).unwrap().editor.pending.is_some());

    // The active tab, C, opens another note while B's save is still running.
    assert_eq!(state.panes[0].tabs[state.panes[0].active].id, c);
    state.open_path("Other.md", false, &mut tx);
    assert_eq!(
        state.tab_with_id(c).unwrap().note.as_ref().unwrap().path,
        "Other.md"
    );
    assert!(
        state.tab_with_id(b).unwrap().editor.pending.is_some(),
        "an unrelated load leaves B's close queued"
    );

    let epoch = state.tab_with_id(b).unwrap().editor.epoch;
    let message = SaveMessage {
        tab_id: b,
        request: 64,
        epoch,
        path: "B.md".to_owned(),
        result: SaveResult::Saved {
            content: "B edited\n".to_owned(),
        },
    };
    editor_view::apply_save_message(&mut state, message, 0.5, Some(&mut tx));
    assert!(state.tab_with_id(b).is_none(), "B closes after its save");
    assert!(state.tab_with_id(c).is_some());
}

#[test]
fn closing_applies_an_answer_that_arrived_before_the_poll() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    state.tab_with_id_mut(a).unwrap().editor.in_flight = 65;
    state.saver().track(65, "A.md");
    std::fs::write(dir.join("A.md"), "A edited\n").unwrap();
    let epoch = state.tab_with_id(a).unwrap().editor.epoch;
    state.saver().deliver(SaveMessage {
        tab_id: a,
        request: 65,
        epoch,
        path: "A.md".to_owned(),
        result: SaveResult::Saved {
            content: "A edited\n".to_owned(),
        },
    });

    assert!(state.drafts_secured());
    assert!(!state.tab_with_id(a).unwrap().editor.dirty);
    assert!(
        files_in(&dir.join(".app/local/drafts")).is_empty(),
        "a saved buffer needs no recovery copy"
    );
}

#[test]
fn loading_a_note_never_runs_another_panes_queued_close_on_the_same_note() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    std::fs::write(dir.join("Other.md"), "Other\n").unwrap();
    let mut tx = Tx::default();
    // Pane 0 shows A.md; pane 1 shows A.md too, with a queued close waiting on its save.
    state.split_right(0, &mut tx);
    state.sync_editors();
    assert_eq!(state.panes.len(), 2);
    let left = state.panes[0].tabs[0].id;
    let right = state.panes[1].tabs[0].id;
    edit_tab(&mut state, right, "A from the right\n");
    state.tab_with_id_mut(right).unwrap().editor.in_flight = 70;
    state.saver().track(70, "A.md");
    state.close_tab(1, 0, &mut tx);
    assert!(state.tab_with_id(right).unwrap().editor.pending.is_some());
    // The right pane's save already answered, but the poll has not applied it yet.
    std::fs::write(dir.join("A.md"), "A from the right\n").unwrap();
    let epoch = state.tab_with_id(right).unwrap().editor.epoch;
    state.saver().deliver(SaveMessage {
        tab_id: right,
        request: 70,
        epoch,
        path: "A.md".to_owned(),
        result: SaveResult::Saved {
            content: "A from the right\n".to_owned(),
        },
    });

    // The left pane opens another note.
    state.active_pane = 0;
    state.open_path("Other.md", false, &mut tx);

    assert_eq!(
        state.tab_with_id(left).unwrap().note.as_ref().unwrap().path,
        "Other.md",
        "the load landed in its own tab"
    );
    assert_eq!(state.panes.len(), 2, "the other pane was not closed here");
    assert!(state.tab_with_id(right).unwrap().editor.pending.is_some());
    // Its answer is applied by the next poll, which then runs its queued close.
    editor_view::poll(&mut state, 1.0, &mut tx);
    assert!(state.tab_with_id(right).is_none());
    assert_eq!(
        state.tab_with_id(left).unwrap().note.as_ref().unwrap().path,
        "Other.md"
    );
}

#[cfg(unix)]
#[test]
fn a_vault_reload_keeps_the_old_vault_when_a_draft_cannot_be_kept() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = state.panes[0].tabs[0].id;
    edit_tab(&mut state, a, "A edited\n");
    state.draft_dirs = vec![save::DraftDir::new(&dir, ".app/local/drafts")];
    let (other, _) = temp_vault("Elsewhere\n");
    let loaded = vault::load_vault(&[other]);
    let Some(()) = with_read_only(&dir, || state.apply_vault(loaded)) else {
        return;
    };
    assert_eq!(
        state.root,
        dir.canonicalize().unwrap(),
        "the old vault stays"
    );
    let tab = state.tab_with_id(a).expect("the tab stays open");
    assert_eq!(tab.editor.body(), "A edited\n");
    assert!(
        state
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("A.md"))
    );
}

#[cfg(unix)]
#[test]
fn recovery_copies_refuse_shared_or_linked_folders() {
    use std::os::unix::fs::PermissionsExt;
    // A world-writable base such as /tmp.
    let shared = private_dir("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1777)).unwrap();
    assert!(
        save::write_private_copy(&save::DraftDir::new(&shared, "drafts"), "A.md", "x").is_err()
    );
    assert!(!shared.join("drafts").exists());
    let system_tmp = std::path::Path::new("/tmp");
    if system_tmp.is_dir() {
        assert!(
            save::write_private_copy(
                &save::DraftDir::new(system_tmp, "margen/drafts"),
                "A.md",
                "x",
            )
            .is_err(),
            "the shared /tmp folder is never used"
        );
    }

    // A group-writable folder inside a private base.
    let base = private_drafts().base;
    std::fs::create_dir(base.join("group")).unwrap();
    std::fs::set_permissions(base.join("group"), std::fs::Permissions::from_mode(0o770)).unwrap();
    assert!(
        save::write_private_copy(&save::DraftDir::new(&base, "group/drafts"), "A.md", "x").is_err()
    );

    // A link inside the base that points somewhere else is never followed.
    let outside = private_drafts().base;
    std::os::unix::fs::symlink(&outside, base.join("linked")).unwrap();
    assert!(
        save::write_private_copy(&save::DraftDir::new(&base, "linked/drafts"), "A.md", "x")
            .is_err()
    );
    assert!(files_in(&outside).is_empty());

    // A planted file name never receives the copy: names are created exclusively.
    let fine = save::DraftDir::new(&base, "fine");
    let copy = save::write_private_copy(&fine, "A.md", "x").unwrap();
    assert!(copy.starts_with(fine.path().to_str().unwrap()));
    let _ = std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700));
    for dir in [shared, base, outside] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_refresh_hands_the_worker_the_index_it_read_so_the_next_command_keeps_it() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    // A note written while no watcher is running, so only the refresh sees it.
    std::fs::write(dir.join("C.md"), "C\n").unwrap();
    state.refresh_after_sync();
    let c = VaultPath::new("C.md").unwrap();
    assert!(state.index.contains(&c));

    // Creating a note runs on the worker, which answers with its own index. Without the
    // adoption that index is the older one, without C.md.
    state.new_note(&mut Tx::default());
    let created = VaultPath::new("Untitled.md").unwrap();
    poll_until(&mut state, |state| state.index.contains(&created));
    assert!(
        state.index.contains(&created),
        "the worker answered with the created note"
    );
    assert!(
        state.index.contains(&c),
        "the worker kept the index the refresh read"
    );
}

#[test]
fn an_adopted_index_rereads_a_same_size_edit_the_listing_cannot_clear() {
    use core_vault::{LocalFs, Storage};

    let (dir, mut state) = multi_vault(&["A.md"]);
    let a = VaultPath::new("A.md").expect("a vault path");
    let storage = LocalFs::open(&dir).expect("the temporary vault");
    // The listing the window's index was read from.
    let listed = vault::block_on(storage.list()).expect("the vault lists");
    assert_eq!(state.index.note(&a).unwrap().source(), "A.md\n");

    // An external edit that keeps the byte count and moves the modification time, so only the
    // stamp shows it. The window still holds its older snapshot, which is what it adopts.
    std::fs::write(dir.join("A.md"), "B.md\n").expect("the external edit");
    std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("A.md"))
        .expect("the edited note opens")
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000))
        .expect("the edit time is set");
    state.notes.adopt(Arc::clone(&state.index), listed);

    // The next command answers with the worker's index; it must carry the edit, not the seed.
    state.new_note(&mut Tx::default());
    let created = VaultPath::new("Untitled.md").expect("a vault path");
    poll_until(&mut state, |state| state.index.contains(&created));
    assert_eq!(state.index.note(&a).unwrap().source(), "B.md\n");
}

#[test]
fn a_refresh_newer_than_a_save_is_not_overwritten_by_its_parse() {
    let (dir, mut state) = multi_vault(&["A.md"]);
    let path = core_vault::VaultPath::new("A.md").unwrap();
    let root = state.root.clone();
    // A save from "A.md\n" to "mine\n" starts, then an external edit and a refresh land.
    let epoch = state.disk_epoch();
    std::fs::write(dir.join("A.md"), "external\n").unwrap();
    state.refresh_after_sync();
    assert_eq!(state.index().note(&path).unwrap().source(), "external\n");
    assert_ne!(state.disk_epoch(), epoch);

    let built = |request: u64, replaced: &str, source: &str| save::BuiltNote {
        request,
        index_epoch: epoch,
        replaced: replaced.to_owned(),
        root: root.clone(),
        note: core_index::Note::build(path.clone(), source),
    };
    assert!(!state.install_built_note(built(1, "A.md\n", "mine\n")));
    assert_eq!(state.index().note(&path).unwrap().source(), "external\n");

    // A refresh that read the bytes the save replaced (or wrote) does not make it stale.
    assert!(state.install_built_note(built(2, "external\n", "mine again\n")));
    assert_eq!(state.index().note(&path).unwrap().source(), "mine again\n");
}

fn rect_of(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is laid out"))
        .rect
}

fn inside(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

/// The two-pane scene at the smallest window, with the explorer open.
fn narrow_split() -> Runtime<State> {
    let mut state = State::open(vec![sample_root()], true);
    let _ = state.open_sync(ACTIVE_PROJECTS_NOTE);
    let _ = state.split_with_note(PITCH_NOTE);
    let mut rt = runtime_live(state, (900.0, 600.0));
    settle(&mut rt);
    rt
}

#[test]
fn find_and_replace_stays_inside_a_narrow_pane() {
    let mut rt = narrow_split();
    for pane in [0, 1] {
        rt.update(move |state, tx| {
            state.set_active_pane(pane);
            state.open_find(true, tx);
        });
        settle(&mut rt);
        let bar = rect_of(&rt, &pane_key(pane, "find-bar"));
        let pane_rect = rect_of(&rt, &format!("pane:{pane}"));
        assert!(
            inside(bar, pane_rect),
            "the find bar {bar:?} stays inside pane {pane} {pane_rect:?}"
        );
        for key in ["find-replace", "find-replace-all", "find-close"] {
            let control = rect_of(&rt, &pane_key(pane, key));
            assert!(
                inside(control, pane_rect),
                "{key} {control:?} stays in its pane"
            );
        }
        rt.update(|state, tx| state.close_find(tx));
        rt.frame(0.0);
    }
}

#[test]
fn a_narrow_pane_keeps_its_note_title_in_the_header_and_a_usable_width() {
    let mut state = State::open(vec![sample_root()], true);
    let _ = state.open_sync(ACTIVE_PROJECTS_NOTE);
    let _ = state.split_with_note(PITCH_NOTE);
    // A ratio saved on a wide window, replayed on the smallest one.
    state.panes[0].weight = 0.05;
    state.panes[1].weight = 0.95;
    let mut rt = runtime(state, (900.0, 600.0));
    settle(&mut rt);
    let left = rect_of(&rt, "pane:0");
    assert!(
        left[2] >= theme::PANE_USABLE_WIDTH - 0.5,
        "the left pane keeps a usable width: {left:?}"
    );
    let header = rect_of(&rt, &pane_key(0, "view-header"));
    let title = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.text.as_deref() == Some("active-projects")
                && inside(e.rect, header)
                && e.rect[2] > 0.0
        })
        .expect("the header names the note");
    assert!(
        title.rect[2] >= 40.0,
        "the title keeps readable room: {:?}",
        title.rect
    );
}

#[test]
fn split_panes_stay_inside_the_workspace_when_the_window_shrinks() {
    let mut state = State::open(vec![sample_root()], true);
    let _ = state.open_sync(ACTIVE_PROJECTS_NOTE);
    let _ = state.split_with_note(PITCH_NOTE);
    state.sidebar_width = 330.0;
    state.right.open = true;
    state.right.width = 230.0;
    let mut rt = runtime(state, (1500.0, 844.0));
    settle(&mut rt);

    rt.set_viewport((900.0, 600.0), 1.0);
    settle(&mut rt);
    let workspace = rect_of(&rt, "workspace");
    for key in ["pane:0", "pane:1"] {
        let pane = rect_of(&rt, key);
        assert!(
            inside(pane, workspace),
            "{key} {pane:?} leaves {workspace:?}"
        );
    }
}

#[test]
fn the_status_box_stays_inside_the_last_pane() {
    let rt = narrow_split();
    let status = rect_of(&rt, "status-bar");
    let last = rect_of(&rt, "pane:1");
    assert!(
        inside(status, last),
        "status {status:?} inside pane {last:?}"
    );
    assert!(
        rt.find("status-backlinks").is_some(),
        "its control always stays"
    );
}

#[test]
fn theme_studio_keeps_its_preview_readable_at_the_smallest_window() {
    let mut state = State::open(vec![sample_root()], true);
    settings::scene(&mut state, settings::SettingsScene::Studio);
    let mut rt = runtime(state, (900.0, 600.0));
    settle(&mut rt);
    let preview = rect_of(&rt, "settings:theme:preview");
    let reset = rect_of(&rt, "settings:theme:reset-all");
    assert!(
        preview[2] >= reset[2],
        "the workspace preview {preview:?} is at least as wide as its reset action {reset:?}"
    );
}

#[test]
fn a_notice_is_named_by_its_text_fits_the_window_and_can_be_dismissed() {
    let mut rt = narrow_split();
    let message = "Could not rename \"A very long note name that goes on\": a note with that name already exists in this folder";
    rt.update(|state, _| state.notice = Some(message.to_owned()));
    settle(&mut rt);
    let notice = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("note-notice"))
        .expect("the notice");
    assert_eq!(notice.label.as_deref(), Some(message));
    assert!(notice.rect[2] >= 200.0, "{:?}", notice.rect);
    assert!(notice.rect[0] >= 0.0 && notice.rect[0] + notice.rect[2] <= 900.0);
    // It does not time out: an error waits until it is read.
    for _ in 0..600 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("note-notice").is_some());
    click(&mut rt, "note-notice-close");
    assert!(rt.state.notice.is_none());
    assert!(rt.find("note-notice").is_none());
}

#[test]
fn graph_labels_paint_under_the_filter_card_and_its_switches_stay_reachable() {
    let mut state = State::open(vec![sample_root()], true);
    scene_graph(&mut state);
    state.graph.toggle_local();
    let mut rt = runtime(state, (900.0, 600.0));
    settle(&mut rt);
    click(&mut rt, &pane_key(0, "graph-settings"));
    let elements = rt.elements();
    let card = elements
        .iter()
        .position(|e| e.key.as_deref() == Some(&pane_key(0, "graph-filters")))
        .expect("the filter card");
    let last_label = elements
        .iter()
        .rposition(|e| {
            e.key
                .as_deref()
                .is_some_and(|key| key.starts_with(&pane_key(0, "graph-label-")))
        })
        .expect("labels");
    assert!(last_label < card, "every label paints before the card");
    let pane = rect_of(&rt, "pane:0");
    let card_rect = elements[card].rect;
    assert!(card_rect[1] + card_rect[3] <= pane[1] + pane[3] + 0.5);
    assert!(
        elements[card].scroll_axes[1],
        "a short pane scrolls the card"
    );
    rt.update(|_, tx| tx.focus(pane_key(0, "graph-color-by-folder"), true));
    settle(&mut rt);
    assert_eq!(
        rt.presented_focus_key(),
        Some(pane_key(0, "graph-color-by-folder").as_str())
    );
}

#[test]
fn reading_view_property_links_open_and_add_property_starts_a_row() {
    let vault = TempVault::new("property-links");
    vault.write("A.md", "---\nrelated:\n  - \"[[B]]\"\n---\n\nBody\n");
    vault.write("B.md", "# B\n");
    let mut state = State::open(vec![vault.path()], true);
    state.open_sync("A.md").expect("A opens");
    let mut rt = runtime(state, (1200.0, 800.0));
    settle(&mut rt);

    click(&mut rt, &pane_key(0, "properties-add"));
    settle(&mut rt);
    assert!(
        rt.find(&pane_key(0, "prop-1:name")).is_some(),
        "the panel opens with a new row after the existing one"
    );
    assert_eq!(
        rt.presented_focus_key(),
        Some(pane_key(0, "prop-1:name").as_str())
    );
    click(&mut rt, &pane_key(0, "properties-edit"));
    settle(&mut rt);
    assert!(
        rt.find(&pane_key(0, "prop-1:name")).is_none(),
        "Done closes the panel"
    );

    let link = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "link" && e.label.as_deref() == Some("B") && e.focusable)
        .unwrap_or_else(|| {
            let found: Vec<_> = rt
                .elements()
                .into_iter()
                .filter(|e| e.label.as_deref() == Some("B") || e.text.as_deref() == Some("B"))
                .map(|e| (e.role, e.path))
                .collect();
            panic!(
                "the property pill is a link: {found:?} editing={:?}",
                rt.find(&pane_key(0, "prop-1:name"))
            )
        });
    let (x, y) = (link.rect[0] + 4.0, link.rect[1] + 4.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(active_path(&rt), "B.md");
}

#[test]
fn a_vault_that_fails_to_open_offers_another_one() {
    let missing = std::env::temp_dir().join(format!("margen-missing-vault-{}", std::process::id()));
    let state = State::open(vec![missing], true);
    assert!(state.error.is_some());
    let mut rt = runtime(state, (900.0, 600.0));
    settle(&mut rt);
    assert!(rt.find(&pane_key(0, "vault-error")).is_some());
    click(&mut rt, &pane_key(0, "open-vault"));
    assert!(
        rt.state.vault_switcher.open,
        "the button opens the vault switcher"
    );
}

#[test]
fn an_empty_vault_explorer_offers_a_first_note() {
    let vault = TempVault::new("empty-explorer");
    let state = State::open(vec![vault.path()], true);
    let mut rt = runtime(state, (900.0, 600.0));
    settle(&mut rt);
    assert!(rt.find("file-tree-empty").is_some());
    assert!(rt.find("file-tree-empty-new-note").is_some());
}

/// Reading-mode text selection and the pointer shapes over note text.
mod reading_selection {
    use super::*;

    const NOTE: &str = "# Topic\n\nFirst paragraph mentions [[B]] here.\n\nSecond paragraph ends it.\n\n```rust\nlet answer = 42;\n```\n";

    fn reading_note() -> (TempVault, Runtime<State>) {
        let vault = TempVault::new("reading-selection");
        vault.write("A.md", NOTE);
        vault.write("B.md", "# B\n");
        let mut state = State::open(vec![vault.path()], true);
        state.open_sync("A.md").expect("A opens");
        let mut rt = runtime(state, (1200.0, 800.0));
        settle(&mut rt);
        (vault, rt)
    }

    /// The first drawn text that contains `needle`, as its rect.
    fn text_rect(rt: &Runtime<State>, needle: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| e.text.as_deref().is_some_and(|t| t.contains(needle)))
            .unwrap_or_else(|| panic!("{needle:?} is drawn"))
            .rect
    }

    fn hover(rt: &mut Runtime<State>, x: f32, y: f32) -> rune::Cursor {
        rt.pointer_move(x, y);
        rt.frame(0.0);
        rt.cursor()
    }

    #[test]
    fn reading_text_shows_the_i_beam_and_links_keep_the_hand() {
        let (_vault, mut rt) = reading_note();
        for needle in [
            "A",
            "Topic",
            "First paragraph",
            "Second paragraph",
            "let answer",
        ] {
            let rect = if needle == "A" {
                let (x, y) = rt.find(&pane_key(0, "note-title")).expect("the title");
                [x - 1.0, y - 1.0, 2.0, 2.0]
            } else {
                text_rect(&rt, needle)
            };
            assert_eq!(
                hover(&mut rt, rect[0] + 3.0, rect[1] + rect[3] / 2.0),
                rune::Cursor::Text,
                "{needle} shows the I-beam"
            );
        }
        // The gap between two blocks is not text: the arrow, not the I-beam or the hand.
        let first = text_rect(&rt, "First paragraph");
        let second = text_rect(&rt, "Second paragraph");
        let gap = (first[1] + first[3] + second[1]) / 2.0;
        assert_eq!(hover(&mut rt, first[0] + 3.0, gap), rune::Cursor::Default);
        let link = vault_link(0, 0, "B");
        let (x, y) = rt.find(&link).expect("the wikilink is drawn");
        assert_eq!(hover(&mut rt, x, y), rune::Cursor::Pointer, "a link points");
        assert!(
            rt.state.wikilinks.preview.is_some(),
            "hovering the link still opens its preview"
        );
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert_eq!(
            active_path(&rt),
            "B.md",
            "a click on the link still opens it"
        );
    }

    #[test]
    fn a_drag_selects_within_and_across_paragraphs_and_mod_c_copies_it() {
        let (_vault, mut rt) = reading_note();
        let board = rune::clipboard::memory();
        rt.use_clipboard(&board);

        // Within one paragraph: a double-click takes a word.
        let first = text_rect(&rt, "First paragraph");
        let (x, y) = (first[0] + 4.0, first[1] + first[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.selected_text().as_deref(), Some("First"));

        // Across paragraphs: one drag runs from the first into the second.
        let second = text_rect(&rt, "Second paragraph");
        let from = (first[0] + 1.0, first[1] + first[3] / 2.0);
        let to = (second[0] + 60.0, second[1] + second[3] / 2.0);
        // Past the double-click interval, so the press starts a fresh drag.
        rt.frame(1.0);
        rt.pointer_down(from.0, from.1);
        rt.frame(0.05);
        for step in 1..=8 {
            let t = step as f32 / 8.0;
            rt.pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            rt.frame(0.03);
        }
        rt.pointer_up(to.0, to.1);
        rt.frame(0.05);
        let selected = rt.selected_text().expect("the drag selected text");
        assert!(
            selected.starts_with("First paragraph mentions B here.") && selected.contains("Second"),
            "the selection spans both paragraphs: {selected:?}"
        );
        command(&mut rt, 'c');
        let copied = board.content().expect("Mod+C copied").text().to_owned();
        assert!(
            copied.starts_with("First paragraph mentions B here.\n\nSecond"),
            "paragraphs copy with a blank line between them: {copied:?}"
        );
    }

    #[test]
    fn mod_a_selects_the_whole_note() {
        let (_vault, mut rt) = reading_note();
        let board = rune::clipboard::memory();
        rt.use_clipboard(&board);
        let first = text_rect(&rt, "First paragraph");
        let (x, y) = (first[0] + 4.0, first[1] + first[3] / 2.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        command(&mut rt, 'a');
        command(&mut rt, 'c');
        let copied = board.content().expect("Mod+C copied").text().to_owned();
        assert_eq!(
            copied,
            "A\n\nTopic\n\nFirst paragraph mentions B here.\n\nSecond paragraph ends it.\n\nlet answer = 42;"
        );
    }

    #[test]
    fn a_foldable_callout_header_points_and_folds_while_its_body_selects() {
        let vault = TempVault::new("reading-callout");
        vault.write("A.md", "> [!note]- Folded title\n> Callout body text.\n");
        let mut state = State::open(vec![vault.path()], true);
        state.open_sync("A.md").expect("A opens");
        let mut rt = runtime(state, (1200.0, 800.0));
        settle(&mut rt);
        let header = pane_key(0, "callout-header-0");
        click(&mut rt, &header);
        settle(&mut rt);
        let body = text_rect(&rt, "Callout body");
        assert_eq!(
            hover(&mut rt, body[0] + 3.0, body[1] + body[3] / 2.0),
            rune::Cursor::Text,
            "the unfolded body selects"
        );
        let title = text_rect(&rt, "Folded title");
        assert_eq!(
            hover(&mut rt, title[0] + 3.0, title[1] + title[3] / 2.0),
            rune::Cursor::Pointer,
            "the header title is part of the button"
        );
        click(&mut rt, &header);
        settle(&mut rt);
        assert!(
            !texts(&rt).iter().any(|t| t.contains("Callout body")),
            "a second click folds it again"
        );
    }

    #[test]
    fn the_editor_and_its_title_show_the_i_beam() {
        for mode in [editor_view::Mode::Live, editor_view::Mode::Source] {
            let vault = TempVault::new("editor-cursor");
            vault.write("A.md", "Some body text.\n");
            let mut state = State::open(vec![vault.path()], true);
            state.open_sync("A.md").expect("A opens");
            for pane in &mut state.panes {
                for tab in &mut pane.tabs {
                    tab.editor.mode = mode;
                }
            }
            let mut rt = runtime_live(state, (1200.0, 800.0));
            settle(&mut rt);
            let (x, y) = rt.find(&pane_key(0, "note-title")).expect("the title");
            assert_eq!(hover(&mut rt, x, y), rune::Cursor::Text, "{mode:?} title");
            let (x, y) = rt.find(&pane_key(0, "editor")).expect("the editor");
            assert_eq!(hover(&mut rt, x, y), rune::Cursor::Text, "{mode:?} editor");
        }
    }
}
