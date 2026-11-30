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
