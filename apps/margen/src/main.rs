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

use core_index::Index;
use core_vault::{VaultPath, VaultTree};
use rune::{AppSpec, Cx, El, Key, KeyEvent, Mods, Tx, Waker, el, row};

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
    pub notice: Option<String>,
    pub loading: bool,
    pub sidebar_open: bool,
    index: Index,
    tree_index: TreeIndex,
    root: PathBuf,
    sync: bool,
    requests: u64,
    pending_reset_scroll: bool,
    pending_heading: Option<String>,
    loader: Loader,
}

impl State {
    pub fn open(candidates: Vec<PathBuf>, sync: bool) -> Self {
        let loader = Loader::default();
        let mut state = Self {
            tree: VaultTree::default(),
            open: None,
            expanded: HashSet::new(),
            toggled_callouts: HashSet::new(),
            error: None,
            notice: None,
            loading: true,
            sidebar_open: true,
            index: Index::new(),
            tree_index: TreeIndex::default(),
            root: PathBuf::new(),
            sync,
            requests: 0,
            pending_reset_scroll: false,
            pending_heading: None,
            loader,
        };
        if sync {
            let loaded = vault::load_vault(&candidates);
            state.apply_vault(loaded);
        } else {
            state.loader.start_vault(candidates);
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
            notice: None,
            loading: false,
            sidebar_open: true,
            index: Index::new(),
            tree_index: TreeIndex::default(),
            root: PathBuf::new(),
            sync: true,
            requests: 0,
            pending_reset_scroll: false,
            pending_heading: None,
            loader: Loader::default(),
        }
    }

    pub fn open_sync(&mut self, path: &str) -> Result<(), String> {
        let note = vault::load_note(&self.root, path);
        self.apply_note(note)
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

    /// Open a wikilink from the current note, optionally landing on a heading.
    pub fn open_wikilink(&mut self, target: &str, heading: Option<&str>, tx: &mut Tx) {
        let Some(source) = self.open.as_ref().map(|note| note.path.clone()) else {
            return;
        };
        if target.is_empty() {
            if let Some(heading) = heading {
                self.reveal_heading(heading, tx);
            }
            return;
        }
        let Some(path) = self.resolve_link(&source, target) else {
            return;
        };
        if path == source {
            if let Some(heading) = heading {
                self.reveal_heading(heading, tx);
            }
            return;
        }
        self.pending_heading = heading.map(str::to_owned);
        if self.sync {
            if self.open_sync(&path).is_ok() {
                self.apply_open_requests(tx);
            }
        } else {
            self.request_open(&path);
        }
    }

    pub fn resolve_link(&self, source: &str, target: &str) -> Option<String> {
        let source = VaultPath::new(source).ok()?;
        self.index
            .resolve(&source, target)
            .map(|path| path.as_str().to_owned())
    }

    /// Whether `path` names an indexed note exactly. Markdown links use this after normalizing
    /// the destination; wiki links keep the more permissive `resolve_link`.
    pub fn exact_note(&self, path: &str) -> Option<String> {
        let path = VaultPath::new(path).ok()?;
        self.index.contains(&path).then(|| path.as_str().to_owned())
    }

    pub fn show_notice(&mut self, message: String) {
        self.notice = Some(message);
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

    /// Apply the scroll changes that follow a successful note open. Called by handlers after a
    /// synchronous open and by `poll` after an asynchronous one.
    pub fn apply_open_requests(&mut self, tx: &mut Tx) {
        if let Some(heading) = self.pending_heading.take()
            && self.reveal_heading(&heading, tx)
        {
            self.pending_reset_scroll = false;
            return;
        }
        if std::mem::take(&mut self.pending_reset_scroll) {
            tx.scroll_to_instant("note-viewport", 0.0, 0.0);
        }
    }

    fn reveal_heading(&mut self, fragment: &str, tx: &mut Tx) -> bool {
        let Some(note) = &self.open else {
            return false;
        };
        let Some(heading) = core_markdown::headings(&note.document)
            .into_iter()
            .find(|heading| {
                heading.id.eq_ignore_ascii_case(fragment)
                    || heading.text().eq_ignore_ascii_case(fragment)
            })
        else {
            return false;
        };
        if heading.id.is_empty() {
            return false;
        }
        tx.scroll_into_view_in("note-viewport", format!("heading-{}", heading.id));
        true
    }

    fn set_open(&mut self, note: LoadedNote) {
        let path = note.path.clone();
        let different = self
            .open
            .as_ref()
            .is_some_and(|previous| previous.path != path);
        self.open = Some(note);
        self.error = None;
        self.notice = None;
        self.loading = false;
        self.expand_ancestors(&path);
        if different {
            self.pending_reset_scroll = true;
        }
    }

    fn expand_ancestors(&mut self, path: &str) {
        for folder in vault::ancestors(path) {
            self.expanded.insert(folder);
        }
    }

    fn apply_note(&mut self, result: Result<LoadedNote, String>) -> Result<(), String> {
        match result {
            Ok(note) => {
                self.set_open(note);
                Ok(())
            }
            Err(error) => {
                self.notice = Some(error.clone());
                self.pending_heading = None;
                self.pending_reset_scroll = false;
                Err(error)
            }
        }
    }

    fn apply_vault(&mut self, loaded: Result<vault::LoadedVault, String>) {
        match loaded {
            Ok(vault) => {
                self.root = vault.root;
                self.tree = vault.tree;
                self.tree_index = vault.tree_index;
                self.index = vault.index;
                self.expanded.clear();
                self.toggled_callouts.clear();
                self.notice = None;
                self.loading = false;
                match vault.note {
                    Some(note) => self.set_open(note),
                    None => {
                        self.open = None;
                        self.error = vault.note_error;
                    }
                }
                self.pending_reset_scroll = false;
                self.pending_heading = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.loading = false;
            }
        }
    }

    fn apply_message(&mut self, message: LoadMessage, tx: &mut Tx) -> bool {
        match message {
            LoadMessage::Vault(loaded) => {
                self.apply_vault(*loaded);
                true
            }
            LoadMessage::Note { request, result } => {
                if request != self.requests {
                    return false;
                }
                let _ = self.apply_note(result);
                self.apply_open_requests(tx);
                true
            }
        }
    }

    fn meta(&self, path: &str) -> Option<&NodeMeta> {
        self.tree_index.node(path)
    }
}

fn vault_candidates() -> Result<Vec<PathBuf>, String> {
    if let Some(argument) = rune::extra_args().iter().find(|arg| !arg.starts_with('-')) {
        return Ok(vec![PathBuf::from(argument)]);
    }
    if cfg!(debug_assertions) {
        return Ok(vec![
            PathBuf::from("fixtures/sample-vault"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault"),
        ]);
    }
    Err("usage: margen <vault-dir>".to_owned())
}

fn init() -> State {
    match vault_candidates() {
        Ok(candidates) => State::open(candidates, rune::is_headless()),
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
            .child(sidebar::view(&theme, state))
            .child(el().w(1.0).h_full().fill(theme.border));
    } else {
        shell = shell.child(ribbon::view(&theme, false));
    }
    shell.child(workspace::view(&theme, state))
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return false;
    }
    let Some(focused) = tx
        .focused()
        .and_then(|key| key.strip_prefix("tree:"))
        .map(str::to_owned)
    else {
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
                tx.focus(format!("tree:{parent}"), true);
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
                tx.focus(format!("tree:{child}"), true);
            }
            true
        }
        _ => false,
    }
}

fn poll(state: &mut State, _: f64, tx: &mut Tx) -> bool {
    let messages = state.loader.take();
    let mut changed = false;
    for message in messages {
        changed |= state.apply_message(message, tx);
    }
    changed
}

fn scene_pitches(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
}

fn scene_kitchen_sink(state: &mut State) {
    if !state.sync {
        return;
    }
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
    use core_markdown::parse;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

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

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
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

    fn synthetic(source: &str) -> State {
        synthetic_at("Synthetic.md", source)
    }

    fn synthetic_at(path: &str, source: &str) -> State {
        let mut state = State::open(vec![sample_root()], true);
        state
            .index
            .upsert(VaultPath::new(path).expect("valid path"), source);
        state.open = Some(LoadedNote {
            path: path.to_owned(),
            source: source.to_owned(),
            document: parse(source),
        });
        state.expanded.clear();
        state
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
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("2026-07-13\nLegend:"))
        );

        assert!(texts(&rt).iter().any(|text| text == "active-projects"));
        assert!(texts(&rt).iter().any(|text| text.ends_with("words")));
        assert!(texts(&rt).iter().any(|text| text.ends_with("characters")));

        let elements = rt.elements();
        let title = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("note-title"))
            .expect("inline title");
        assert_eq!(title.text_style.as_ref().expect("title style").size, 28.0);
        assert!(
            elements.iter().any(|element| element.key.as_deref()
                == Some("tree:index/active-projects.md")
                && element.fill == theme::Theme::obsidian_dark().item_active),
            "the active file is highlighted"
        );
        let tab = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("tab-open-note"))
            .expect("open tab");
        assert!(tab.item_selected, "the open tab is selected");
        assert_eq!(tab.label.as_deref(), Some("active-projects"));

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
        rt.update(|_, tx| tx.focus("note-viewport", true));
        rt.frame(0.0);
        press(&mut rt, Key::PageDown);
        assert!(
            rt.presented("note-content").expect("note content").0[1] < 0.0,
            "the dashboard scrolled away"
        );

        click(&mut rt, "tree:Pitches");
        settle(&mut rt);
        click(
            &mut rt,
            "tree:Pitches/Local LLMs make note-taking private again.md",
        );
        settle(&mut rt);
        assert_eq!(
            rt.state.open.as_ref().expect("pitch opened").path,
            PITCH_NOTE
        );
        let top = rt.presented("note-content").expect("note content").0[1];
        assert!(
            (top - 92.0).abs() < 2.0,
            "a different note starts at the top: {top}"
        );
    }

    #[test]
    fn pitches_note_renders_properties_links_and_the_body() {
        let mut rt = shell(Some(PITCH_NOTE), (1500.0, 844.0));
        assert!(rt.find("properties").is_some());
        assert!(texts(&rt).iter().any(|text| text == "Properties"));
        assert!(texts(&rt).iter().any(|text| text == "+ Add property"));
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
        let elements = rt.elements();
        let tab = elements
            .iter()
            .find(|element| element.key.as_deref() == Some("tab-open-note"))
            .expect("open tab");
        assert_eq!(
            tab.label.as_deref(),
            Some("Local LLMs make note-taking private again")
        );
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
        let (x, y) = rt
            .find("url:https://ollama.com")
            .expect("external links are activatable");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    #[test]
    fn kitchen_sink_renders_every_reading_construct() {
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
                .any(|text| text.contains("Keep the parser and the reading view in step"))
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
        let rt = runtime(synthetic(source), (900.0, 700.0));
        assert!(rt.find("vault:Welcome").is_some());
        assert!(rt.find("vault:\u{0001f}Lists").is_some());
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("See Welcome and Lists"))
        );
    }

    #[test]
    fn mixed_property_links_render_as_inline_links() {
        let source = "---\nrelated: \"[[Welcome]] and [[index/by-area|only B]]\"\n---\n\nBody.\n";
        let rt = runtime(synthetic(source), (900.0, 700.0));
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("Welcome and only B"))
        );
        assert!(rt.find("vault:Welcome").is_some());
        assert!(rt.find("vault:index/by-area").is_some());
    }

    #[test]
    fn heading_links_scroll_to_the_heading() {
        let kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
        assert!(
            kitchen.find("vault:Welcome\u{1f}Folders").is_some(),
            "cross-note heading link"
        );
        let mut kitchen = kitchen;
        click(&mut kitchen, "vault:Welcome\u{1f}Folders");
        assert_eq!(
            kitchen.state.open.as_ref().expect("welcome opened").path,
            "Welcome.md"
        );
        assert!(kitchen.find("heading-folders").is_some());

        let filler = "Filler paragraph.\n\n".repeat(60);
        let source = format!("# Start\n\n[[#Deep]]\n\n{filler}## Deep\n\nThe end.\n");
        let mut rt = runtime(synthetic(&source), (900.0, 700.0));
        let (x, y) = rt.find("vault:\u{1f}Deep").expect("same-note heading link");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        let title = rt.presented("note-title").expect("note title").0;
        let heading = rt.presented("heading-deep").expect("target heading").0;
        assert!(title[1] < 80.0, "the note scrolled down");
        assert!(
            heading[1] >= 80.0 && heading[1] < 700.0,
            "the target heading is visible: {heading:?}"
        );
    }

    #[test]
    fn a_failed_note_open_keeps_the_note_and_shows_a_notice_outside_the_scroller() {
        let mut rt = shell(None, (1500.0, 844.0));
        let before = rt.state.open.as_ref().expect("open note").path.clone();
        rt.update(|state, _| state.request_open("Missing note.md"));
        rt.frame(0.0);
        assert_eq!(rt.state.open.as_ref().expect("still open").path, before);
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
        assert!(texts(&rt).iter().any(|text| text == "active-projects"));

        click(&mut rt, "tree:Welcome.md");
        assert!(rt.state.notice.is_none());
        assert!(rt.find("note-notice").is_none());
    }

    #[test]
    fn relative_wikilinks_resolve_against_the_source_folder() {
        let mut state = State::open(vec![sample_root()], true);
        state
            .index
            .upsert(VaultPath::new("Folder/Source.md").unwrap(), "[[./Config]]");
        state
            .index
            .upsert(VaultPath::new("Folder/Config.md").unwrap(), "");
        state.index.upsert(VaultPath::new("Config.md").unwrap(), "");
        assert_eq!(
            state
                .resolve_link("Folder/Source.md", "./Config")
                .as_deref(),
            Some("Folder/Config.md")
        );
        assert_eq!(
            state.resolve_link("Other.md", "Config.md").as_deref(),
            Some("Config.md")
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
            Some("tree:index/active-projects.md"),
            "Right on an expanded folder enters its first child"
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
        assert_eq!(
            rt.state.open.as_ref().expect("opened note").path,
            "index/by-area.md"
        );

        press(&mut rt, Key::Left);
        assert_eq!(
            rt.presented_focus_key(),
            Some("tree:index"),
            "Left on a file moves to its parent folder"
        );

        let (x, y) = rt
            .find("tree:index/this-week.md")
            .expect("this-week is visible");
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
        let last = rt.presented("tree:Welcome.md").expect("last tree row").0;
        let sidebar = rt.presented("sidebar").expect("sidebar").0;
        assert!(
            last[1] + last[3] > sidebar[1] + sidebar[3],
            "the tree content extends below the sidebar viewport"
        );

        rt.update(|_, tx| tx.focus("note-viewport", true));
        rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some("note-viewport"));

        let before_note = rt.presented("note-content").expect("note content").0[1];
        let before_tree = rt.presented("tree:Pitches").expect("pitches folder").0[1];
        press(&mut rt, Key::PageDown);
        let after_note = rt.presented("note-content").expect("note content").0[1];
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
        while state.open.is_none() && Instant::now() < deadline {
            poll(&mut state, 0.0, &mut tx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            state.open.is_some(),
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
            state.open.is_none(),
            "an async state is not opened on the UI thread by a scene"
        );
    }

    #[test]
    fn a_missing_heading_after_paging_scrolls_the_opened_note_to_the_top() {
        let filler = "Filler paragraph.\n\n".repeat(60);
        let source = format!(
            "# A\n\n[[Pitches/Local LLMs make note-taking private again#Missing]]\n\n{filler}"
        );
        let mut rt = runtime(synthetic(&source), (900.0, 700.0));
        rt.update(|_, tx| tx.focus("note-viewport", true));
        rt.frame(0.0);
        press(&mut rt, Key::PageDown);
        assert!(
            rt.presented("note-content").expect("note content").0[1] < 0.0,
            "the first note scrolled away"
        );

        rt.update(|state, tx| {
            state.open_wikilink(
                "Pitches/Local LLMs make note-taking private again",
                Some("Missing"),
                tx,
            );
        });
        settle(&mut rt);
        assert_eq!(
            rt.state.open.as_ref().expect("pitch opened").path,
            PITCH_NOTE
        );
        let top = rt.presented("note-content").expect("note content").0[1];
        assert!(
            (top - 92.0).abs() < 2.0,
            "a missing heading resets the new note to the top: {top}"
        );
    }

    #[test]
    fn relative_markdown_links_open_vault_notes() {
        let source = "[Relative](../Welcome.md)\n\n\
            [Encoded](../Pitches/Local%20LLMs%20make%20note-taking%20private%20again.md)\n\n\
            [Heading](../Welcome.md#Folders)\n\n\
            [External](https://ollama.com)\n\n\
            [Mail](mailto:notes@example.com)\n\n\
            [Odd](obsidian://open?vault=Margen)";
        let inspect = runtime(synthetic_at("index/Synthetic.md", source), (900.0, 700.0));
        assert!(inspect.find("vault:Welcome.md").is_some());
        assert!(
            inspect
                .find("vault:Pitches/Local LLMs make note-taking private again.md")
                .is_some()
        );
        assert!(inspect.find("vault:Welcome.md\u{1f}Folders").is_some());
        assert!(inspect.find("url:https://ollama.com").is_some());
        assert!(inspect.find("url:mailto:notes@example.com").is_some());
        assert!(inspect.find("url:obsidian://open?vault=Margen").is_none());

        let open = |key: &str| {
            let mut rt = runtime(synthetic_at("index/Synthetic.md", source), (900.0, 700.0));
            click(&mut rt, key);
            rt
        };
        let relative = open("vault:Welcome.md");
        assert_eq!(
            relative.state.open.as_ref().expect("relative target").path,
            "Welcome.md"
        );
        let encoded = open("vault:Pitches/Local LLMs make note-taking private again.md");
        assert_eq!(
            encoded.state.open.as_ref().expect("encoded target").path,
            PITCH_NOTE
        );
        let heading = open("vault:Welcome.md\u{1f}Folders");
        assert_eq!(
            heading.state.open.as_ref().expect("heading target").path,
            "Welcome.md"
        );
        assert!(heading.find("heading-folders").is_some());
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

        assert!(rt.find("vault:Archive/Folder/Local.md").is_none());
        assert!(rt.find("vault:Folder/Local.md").is_none());
        assert!(rt.find("vault:A?B.md").is_some());

        let missing = "missing:./Folder/Local.md";
        assert!(rt.find(missing).is_some());
        click(&mut rt, missing);
        assert_eq!(
            rt.state.open.as_ref().expect("current note kept").path,
            "Source.md"
        );
        assert!(rt.state.notice.is_some());
        assert!(rt.find("note-notice").is_some());
    }

    #[test]
    fn list_property_items_keep_mixed_inline_links() {
        let source =
            "---\nrelated:\n  - \"[[Welcome]] and [[index/by-area|only B]]\"\n---\n\nBody.\n";
        let rt = runtime(synthetic(source), (900.0, 700.0));
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("Welcome and only B"))
        );
        assert!(rt.find("vault:Welcome").is_some());
        assert!(rt.find("vault:index/by-area").is_some());
    }
}
