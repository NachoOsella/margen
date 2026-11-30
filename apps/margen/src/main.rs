//! Margen's window: the vault explorer, the reading view and the shell around them.
//!
//! `margen [VAULT_DIR]` opens a vault. In debug builds an omitted folder falls back to
//! `fixtures/sample-vault` relative to the workspace; release builds require the argument.
//! `cargo run -p margen` opens the window. Debug builds also accept Rune's headless flags, so
//! `cargo run -p margen -- --snap target/snap.png` renders the same view without a window.

#![forbid(unsafe_code)]

mod icons;
mod reading;
mod ribbon;
mod sidebar;
mod statusbar;
mod table;
mod theme;
mod vault;
mod widgets;
mod workspace;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use core_vault::VaultTree;
use rune::{AppSpec, Cx, El, Key, KeyEvent, Mods, Tx, Waker, row};

use crate::vault::{LoadMessage, LoadedNote, Loader, NodeMeta, TreeIndex};

pub const PITCH_NOTE: &str = "Pitches/Local LLMs make note-taking private again.md";
pub const KITCHEN_SINK_NOTE: &str = "System & Maintenance/Markdown kitchen sink.md";
pub const ACTIVE_PROJECTS_NOTE: &str = "index/active-projects.md";

pub struct State {
    pub tree: VaultTree,
    pub open: Option<LoadedNote>,
    pub expanded: HashSet<String>,
    pub toggled_callouts: HashSet<String>,
    pub error: Option<String>,
    pub loading: bool,
    pub sidebar_open: bool,
    index: TreeIndex,
    root: PathBuf,
    sync: bool,
    requests: u64,
    loader: Loader,
}

impl State {
    pub fn open(root: PathBuf, sync: bool) -> Self {
        let loader = Loader::default();
        let mut state = Self {
            tree: VaultTree::default(),
            open: None,
            expanded: HashSet::new(),
            toggled_callouts: HashSet::new(),
            error: None,
            loading: true,
            sidebar_open: true,
            index: TreeIndex::default(),
            root,
            sync,
            requests: 0,
            loader,
        };
        if sync {
            let loaded = vault::load_vault(&state.root);
            state.apply_vault(loaded);
        } else {
            state.loader.start_vault(state.root.clone());
        }
        state
    }

    pub fn failed(error: String) -> Self {
        Self {
            tree: VaultTree::default(),
            open: None,
            expanded: HashSet::new(),
            toggled_callouts: HashSet::new(),
            error: Some(error),
            loading: false,
            sidebar_open: true,
            index: TreeIndex::default(),
            root: PathBuf::new(),
            sync: true,
            requests: 0,
            loader: Loader::default(),
        }
    }

    pub fn open_sync(&mut self, path: &str) -> Result<(), String> {
        let note = vault::load_note(&self.root, path)?;
        self.set_open(note);
        Ok(())
    }

    pub fn request_open(&mut self, path: &str) {
        if self.sync {
            let _ = self.open_sync(path);
            return;
        }
        self.requests += 1;
        self.loader
            .start_note(self.root.clone(), self.requests, path.to_owned());
    }

    pub fn open_wikilink(&mut self, target: &str) {
        if let Some(path) = self.resolve_link(target) {
            self.request_open(&path);
        }
    }

    pub fn resolve_link(&self, target: &str) -> Option<String> {
        self.index.resolve(target)
    }

    pub fn toggle_folder(&mut self, path: &str) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
    }

    pub fn toggle_callout(&mut self, key: String) {
        if !self.toggled_callouts.remove(&key) {
            self.toggled_callouts.insert(key);
        }
    }

    fn set_open(&mut self, note: LoadedNote) {
        let path = note.path.clone();
        self.open = Some(note);
        self.error = None;
        self.loading = false;
        self.expand_ancestors(&path);
    }

    fn expand_ancestors(&mut self, path: &str) {
        for folder in vault::ancestors(path) {
            self.expanded.insert(folder);
        }
    }

    fn apply_vault(&mut self, loaded: Result<vault::LoadedVault, String>) {
        match loaded {
            Ok(vault) => {
                self.tree = vault.tree;
                self.index = vault::build_index(&self.tree);
                self.expanded.clear();
                self.toggled_callouts.clear();
                self.loading = false;
                match vault.note {
                    Some(note) => self.set_open(note),
                    None => {
                        self.open = None;
                        self.error = vault.note_error;
                    }
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.loading = false;
            }
        }
    }

    fn apply_message(&mut self, message: LoadMessage) -> bool {
        match message {
            LoadMessage::Vault(loaded) => {
                self.apply_vault(loaded);
                true
            }
            LoadMessage::Note { request, result } => {
                if request != self.requests {
                    return false;
                }
                match result {
                    Ok(note) => self.set_open(note),
                    Err(error) => self.error = Some(error),
                }
                true
            }
        }
    }

    fn meta(&self, path: &str) -> Option<&NodeMeta> {
        self.index.node(path)
    }
}

fn vault_root() -> Result<PathBuf, String> {
    if let Some(argument) = rune::extra_args().iter().find(|arg| !arg.starts_with('-')) {
        return Ok(PathBuf::from(argument));
    }
    if cfg!(debug_assertions) {
        let local = PathBuf::from("fixtures/sample-vault");
        if local.is_dir() {
            return Ok(local);
        }
        // `cargo run` normally starts at the workspace root; this covers launching the debug
        // binary from elsewhere.
        return Ok(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault"));
    }
    Err("usage: margen <vault-dir>".to_owned())
}

fn init() -> State {
    match vault_root() {
        Ok(root) => State::open(root, rune::is_headless()),
        Err(error) => State::failed(error),
    }
}

fn view(state: &State, cx: &mut Cx<State>) -> El {
    let theme = theme::Theme::obsidian_dark();
    cx.focus_ring(2.0, 2.0, theme.accent);
    let mut shell = row().w_full().h_full().fill(theme.bg_primary);
    if state.sidebar_open {
        shell = shell
            .child(ribbon::view(&theme, true))
            .child(sidebar::view(&theme, state));
    } else {
        shell = shell.child(ribbon::view(&theme, false));
    }
    shell.child(workspace::view(&theme, state))
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return false;
    }
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return false;
    };
    let Some(meta) = state.meta(&focused) else {
        return false;
    };
    let is_dir = meta.is_dir;
    let parent = meta.parent.clone();
    let first_child = meta.first_child.clone();
    match event.key {
        Key::Left => {
            if is_dir && state.expanded.remove(&focused) {
                return true;
            }
            if let Some(parent) = parent {
                tx.focus(parent, true);
            }
            true
        }
        Key::Right => {
            if !is_dir {
                return false;
            }
            if state.expanded.insert(focused) {
                return true;
            }
            if let Some(child) = first_child {
                tx.focus(child, true);
            }
            true
        }
        _ => false,
    }
}

fn poll(state: &mut State, _: f64, _: &mut Tx) -> bool {
    let messages = state.loader.take();
    let mut changed = false;
    for message in messages {
        changed |= state.apply_message(message);
    }
    changed
}

fn scene_pitches(state: &mut State) {
    let _ = state.open_sync(PITCH_NOTE);
}

fn scene_kitchen_sink(state: &mut State) {
    let _ = state.open_sync(KITCHEN_SINK_NOTE);
}

fn main() {
    rune::run(AppSpec {
        min_size: Some((900.0, 600.0)),
        setup: Some(|state: &mut State, waker: Waker| state.loader.set_waker(waker)),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("pitches", scene_pitches),
            ("kitchen-sink", scene_kitchen_sink),
        ],
        ..AppSpec::new("Margen", (1500.0, 844.0), init, view)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn sample_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault")
    }

    fn shell(note: Option<&str>, size: (f32, f32)) -> Runtime<State> {
        let mut state = State::open(sample_root(), true);
        if let Some(note) = note {
            state.open_sync(note).expect("the fixture note opens");
        }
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

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    #[test]
    fn the_shell_loads_the_vault_and_opens_the_active_dashboard() {
        let rt = shell(None, (1500.0, 844.0));
        for key in [
            "ribbon",
            "sidebar",
            "file-tree",
            "tab-open-note",
            "note-content",
            "status-bar",
        ] {
            let (rect, _) = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key} is laid out"));
            assert!(rect[2] > 0.0 && rect[3] > 0.0, "{key} has a visible size");
        }

        let note = rt.state.open.as_ref().expect("active projects opened");
        assert_eq!(note.path, ACTIVE_PROJECTS_NOTE);
        let expanded: HashSet<String> = ["index".to_owned()].into_iter().collect();
        assert_eq!(
            rt.state.expanded, expanded,
            "only the open note's ancestors open"
        );
        assert!(texts(&rt).iter().any(|text| text == "PDF"));
        assert!(texts(&rt).iter().any(|text| text == "active-projects"));
        assert!(texts(&rt).iter().any(|text| text.ends_with("words")));
        assert!(texts(&rt).iter().any(|text| text.ends_with("characters")));

        let elements = rt.elements();
        assert!(
            elements.iter().any(
                |element| element.key.as_deref() == Some(ACTIVE_PROJECTS_NOTE)
                    && element.fill == theme::Theme::obsidian_dark().item_active
            ),
            "the active file is highlighted"
        );
        let tab = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("tab-open-note"))
            .expect("open tab");
        assert!(tab.item_selected, "the open tab is selected");
        assert_eq!(tab.label.as_deref(), Some("active-projects"));

        let missing = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("New tab"))
            .is_none();
        assert!(
            missing,
            "the disabled new-tab placeholder is not a phantom key"
        );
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
        for key in ["new-tab", "tab-close", "nav-back", "reading-mode", "help"] {
            let control = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} is in the shell"));
            assert!(
                !control.focusable,
                "{key} is inert and out of the Tab order"
            );
        }
        let panel = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("note-viewport"))
            .expect("note viewport");
        assert!(panel.focusable);
        assert_eq!(panel.role, "tabpanel");
    }

    #[test]
    fn pitches_note_renders_six_properties_and_the_body() {
        let rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
        assert!(rt.find("properties").is_some());
        assert!(texts(&rt).iter().any(|text| text == "Properties"));
        let properties = rt
            .elements()
            .iter()
            .filter(|element| {
                element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("property-"))
            })
            .count();
        assert_eq!(properties, 6, "the pitch has six frontmatter properties");
        assert!(texts(&rt).iter().any(|text| text == "6 properties"));
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text == "Local LLMs make note-taking private again")
        );
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("For three years the smartest features"))
        );
    }

    #[test]
    fn kitchen_sink_and_neighbour_notes_render_every_reading_construct() {
        let kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
        assert!(kitchen.find("embed-margen-diagram.png").is_some());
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

        let tasks = shell(Some("index/this-week.md"), (1500.0, 844.0));
        assert!(
            tasks
                .elements()
                .iter()
                .any(|element| element.role == "checkbox"),
            "task items render checkboxes"
        );

        let code = shell(Some("index/SKILL.md"), (1500.0, 844.0));
        assert!(
            texts(&code)
                .iter()
                .any(|text| text.contains("rg -l '^status:"))
        );
    }

    #[test]
    fn clicking_a_wikilink_opens_the_target_note() {
        let mut rt = shell(None, (1500.0, 844.0));
        let (x, y) = rt
            .find("vault:Self-hosting is a design problem")
            .expect("the table links to the self-hosting pitch");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let note = rt.state.open.as_ref().expect("the linked note opened");
        assert_eq!(note.path, "Pitches/Self-hosting is a design problem.md");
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

        rt.update(|_, tx| tx.focus("index", true));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some("index"));

        press(&mut rt, Key::Left);
        assert!(!rt.state.expanded.contains("index"));
        assert!(rt.find("index/by-area.md").is_none());

        press(&mut rt, Key::Right);
        assert!(rt.state.expanded.contains("index"));
        assert!(rt.find("index/by-area.md").is_some());

        press(&mut rt, Key::Right);
        assert_eq!(
            rt.presented_focus_key(),
            Some("index/active-projects.md"),
            "Right on an expanded folder enters its first child"
        );

        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("index/by-area.md"));
        press(&mut rt, Key::Up);
        assert_eq!(rt.presented_focus_key(), Some("index/active-projects.md"));
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert_eq!(
            rt.state.open.as_ref().expect("opened note").path,
            "index/by-area.md"
        );

        press(&mut rt, Key::Left);
        assert_eq!(
            rt.presented_focus_key(),
            Some("index"),
            "Left on a file moves to its parent folder"
        );

        let (x, y) = rt.find("index/this-week.md").expect("this-week is visible");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(
            rt.state.open.as_ref().expect("clicked note").path,
            "index/this-week.md"
        );
    }

    #[test]
    fn keyboard_toggle_collapses_and_reopens_with_focus_moving_between_toggles() {
        let mut rt = shell(None, (1500.0, 844.0));
        press(&mut rt, Key::Tab);
        press(&mut rt, Key::Tab);
        assert_eq!(rt.presented_focus_key(), Some("sidebar-toggle"));

        press(&mut rt, Key::Text(" ".into()));
        assert!(!rt.state.sidebar_open);
        assert_eq!(
            rt.presented_focus_key(),
            Some("sidebar-rail-toggle"),
            "focus moves to the always-visible ribbon toggle"
        );

        press(&mut rt, Key::Text(" ".into()));
        assert!(rt.state.sidebar_open);
        assert_eq!(
            rt.presented_focus_key(),
            Some("sidebar-toggle"),
            "reopening returns focus to the sidebar header"
        );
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
        let note = rt.presented("note-content").expect("note content").0;
        let viewport = rt.presented("note-viewport").expect("note viewport").0;
        assert!(note[3] > viewport[3], "the note overflows its viewport");
        let last = rt.presented("Welcome.md").expect("last tree row").0;
        let sidebar = rt.presented("sidebar").expect("sidebar").0;
        assert!(
            last[1] + last[3] > sidebar[1] + sidebar[3],
            "the tree content extends below the sidebar viewport"
        );

        rt.update(|_, tx| tx.focus("note-viewport", true));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some("note-viewport"));

        let before_note = rt.presented("note-content").expect("note content").0[1];
        let before_tree = rt.presented("Pitches").expect("pitches folder").0[1];
        press(&mut rt, Key::PageDown);
        let after_note = rt.presented("note-content").expect("note content").0[1];
        let after_tree = rt.presented("Pitches").expect("pitches folder").0[1];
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
    fn background_loader_fills_the_vault_and_wakes_the_window() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let mut state = State::open(sample_root(), false);
        let woke = Arc::new(AtomicBool::new(false));
        let flag = woke.clone();
        state
            .loader
            .set_waker(Arc::new(move || flag.store(true, Ordering::SeqCst)));
        let mut tx = Tx::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.open.is_none() && Instant::now() < deadline {
            poll(&mut state, 0.0, &mut tx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            state.open.is_some(),
            "the task thread loads the default note"
        );
        assert!(woke.load(Ordering::SeqCst), "the loader wakes the window");
    }
}
