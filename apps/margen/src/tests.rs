//! Headless regression tests for the Margen shell.

use crate::*;

use core_markdown::parse;
use rune::{Env, Key, KeyEvent, Mods, PointerButton, Runtime};

fn sample_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault")
}

fn shell(note: Option<&str>, size: (f32, f32)) -> Runtime<State> {
    let mut state = State::open(vec![sample_root()], true);
    if let Some(note) = note {
        state.open_sync(note).expect("the fixture note opens");
    }
    runtime(state, size)
}

fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.on_key = Some(on_key);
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

fn synthetic_at(path: &str, source: &str) -> State {
    let mut state = State::open(vec![sample_root()], true);
    state
        .index
        .upsert(VaultPath::new(path).expect("valid path"), source);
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
    assert_eq!(title.text_style.as_ref().expect("title style").size, 26.0);
    assert!(
        elements.iter().any(|element| element.key.as_deref()
            == Some("tree:index/active-projects.md")
            && element.fill == theme::Theme::obsidian_dark().item_active),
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
    for key in [
        pane_key(0, "reading-mode"),
        "help".to_owned(),
        pane_key(0, "back"),
        pane_key(0, "forward"),
    ] {
        let control = elements
            .iter()
            .find(|element| element.key.as_deref() == Some(&key[..]))
            .unwrap_or_else(|| panic!("{key} is in the shell"));
        assert!(!control.focusable, "{key} is inert or has no history");
    }
    for key in [pane_key(0, "new-tab"), pane_key(0, "view-more")] {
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
    assert!(texts(&kitchen).iter().any(|text| text.contains("E = mc^2")));
    assert!(
        texts(&kitchen)
            .iter()
            .any(|text| text.contains("\\int_0^1"))
    );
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
    let mut kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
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
    state
        .index
        .upsert(VaultPath::new("Archive/Folder/Local.md").unwrap(), "");
    state.index.upsert(VaultPath::new("A?B.md").unwrap(), "");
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
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("sidebar-toggle"));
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
