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
        let Ok(path) = VaultPath::new(&note.path) else {
            return false;
        };
        let Some(indexed) = self.index.note(&path) else {
            return false;
        };
        let id = indexed
            .headings
            .iter()
            .find(|heading| {
                heading.id.eq_ignore_ascii_case(fragment)
                    || heading.text.eq_ignore_ascii_case(fragment)
            })
            .map(|heading| heading.id.clone())
            .unwrap_or_else(|| core_markdown::slugify(fragment));
        if id.is_empty() {
            return false;
        }
        tx.scroll_into_view_in("note-viewport", format!("heading-{id}"));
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
