//! Margen's window: the vault explorer, tabbed reading panes and the shell around them.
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

use crate::vault::{LoadMessage, LoadedNote, Loader, TreeIndex};

pub const PITCH_NOTE: &str = "Pitches/Local LLMs make note-taking private again.md";
pub const KITCHEN_SINK_NOTE: &str = "System & Maintenance/Markdown kitchen sink.md";
pub const ACTIVE_PROJECTS_NOTE: &str = "index/active-projects.md";

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenKind {
    Replace,
    NewTab,
    History,
}

struct PendingOpen {
    heading: Option<String>,
    push_history: bool,
}

pub struct Tab {
    pub id: u64,
    pub note: Option<LoadedNote>,
    pub history: Vec<String>,
    pub history_index: usize,
    request: u64,
    pending: Option<PendingOpen>,
}

impl Tab {
    fn empty(id: u64) -> Self {
        Self {
            id,
            note: None,
            history: Vec::new(),
            history_index: 0,
            request: 0,
            pending: None,
        }
    }

    pub fn title(&self) -> String {
        self.note
            .as_ref()
            .map(|note| vault::note_title(&note.path))
            .unwrap_or_else(|| "New tab".to_owned())
    }

    pub fn can_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }
}

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len().saturating_sub(1))]
    }
}

pub struct State {
    pub panes: Vec<Pane>,
    pub active_pane: usize,
    pub more_menu: Option<usize>,
    pub tree: VaultTree,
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
    next_tab_id: u64,
    next_request: u64,
    loader: Loader,
}

impl State {
    pub fn open(candidates: Vec<PathBuf>, sync: bool) -> Self {
        let loader = Loader::default();
        let mut state = Self {
            panes: vec![Pane {
                tabs: vec![Tab::empty(0)],
                active: 0,
            }],
            active_pane: 0,
            more_menu: None,
            tree: VaultTree::default(),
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
            next_tab_id: 0,
            next_request: 0,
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
            panes: vec![Pane {
                tabs: vec![Tab::empty(0)],
                active: 0,
            }],
            active_pane: 0,
            more_menu: None,
            tree: VaultTree::default(),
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
            next_tab_id: 0,
            next_request: 0,
            loader: Loader::default(),
        }
    }

    pub fn active_note(&self) -> Option<&LoadedNote> {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .and_then(|tab| tab.note.as_ref())
    }

    pub fn active_path(&self) -> Option<&str> {
        self.active_note().map(|note| note.path.as_str())
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
    }

    pub fn pane_note(&self, pane: usize) -> Option<&LoadedNote> {
        self.panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .and_then(|tab| tab.note.as_ref())
    }

    pub fn set_active_pane(&mut self, pane: usize) {
        if pane < self.panes.len() {
            self.active_pane = pane;
        }
    }

    pub fn toggle_more(&mut self, pane: usize) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        self.more_menu = if self.more_menu == Some(pane) {
            None
        } else {
            Some(pane)
        };
    }

    pub fn close_more(&mut self) {
        self.more_menu = None;
    }

    pub fn open_sync(&mut self, path: &str) -> Result<(), String> {
        let pane = self.active_pane;
        let tab_index = self.panes[pane].active;
        self.panes[pane].tabs[tab_index].pending = Some(PendingOpen {
            heading: None,
            push_history: true,
        });
        let result = vault::load_note(&self.root, path);
        self.apply_note_result(pane, tab_index, result, None)
    }

    pub fn open_path(&mut self, path: &str, new_tab: bool, tx: &mut Tx) {
        let pane = self.active_pane;
        let kind = if new_tab {
            OpenKind::NewTab
        } else {
            OpenKind::Replace
        };
        self.navigate(pane, path, None, kind, tx);
    }

    pub fn open_wikilink(
        &mut self,
        pane: usize,
        target: &str,
        heading: Option<&str>,
        tx: &mut Tx,
        new_tab: bool,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        let Some(source) = self.pane_note(pane).map(|note| note.path.clone()) else {
            return;
        };
        if target.is_empty() {
            if let Some(heading) = heading {
                self.reveal_heading(pane, heading, tx);
            }
            if new_tab {
                self.navigate(pane, &source, heading, OpenKind::NewTab, tx);
            }
            return;
        }
        let Some(path) = self.resolve_link(&source, target) else {
            return;
        };
        if path == source {
            if let Some(heading) = heading {
                self.reveal_heading(pane, heading, tx);
            }
            if new_tab {
                self.navigate(pane, &path, heading, OpenKind::NewTab, tx);
            }
            return;
        }
        let kind = if new_tab {
            OpenKind::NewTab
        } else {
            OpenKind::Replace
        };
        self.navigate(pane, &path, heading, kind, tx);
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

    pub fn can_back(&self, pane: usize) -> bool {
        self.panes
            .get(pane)
            .is_some_and(|pane| pane.active_tab().can_back())
    }

    pub fn can_forward(&self, pane: usize) -> bool {
        self.panes
            .get(pane)
            .is_some_and(|pane| pane.active_tab().can_forward())
    }

    pub fn go_back(&mut self, pane: usize, tx: &mut Tx) {
        self.step_history(pane, -1, tx);
    }

    pub fn go_forward(&mut self, pane: usize, tx: &mut Tx) {
        self.step_history(pane, 1, tx);
    }

    fn step_history(&mut self, pane: usize, delta: isize, tx: &mut Tx) {
        let Some(pane_state) = self.panes.get(pane) else {
            return;
        };
        let tab_index = pane_state.active;
        let Some(tab) = pane_state.tabs.get(tab_index) else {
            return;
        };
        let Some(next) = tab.history_index.checked_add_signed(delta) else {
            return;
        };
        if next >= tab.history.len() {
            return;
        }
        let path = tab.history[next].clone();
        self.panes[pane].tabs[tab_index].history_index = next;
        self.active_pane = pane;
        self.navigate(pane, &path, None, OpenKind::History, tx);
        tx.focus(pane_viewport(pane), true);
    }

    pub fn new_empty_tab(&mut self, pane: usize, tx: &mut Tx) {
        if pane >= self.panes.len() {
            return;
        }
        let id = self.allocate_tab_id();
        self.active_pane = pane;
        self.more_menu = None;
        self.panes[pane].tabs.push(Tab::empty(id));
        self.panes[pane].active = self.panes[pane].tabs.len() - 1;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
    }

    pub fn activate_tab(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if pane >= self.panes.len() || index >= self.panes[pane].tabs.len() {
            return;
        }
        self.active_pane = pane;
        self.panes[pane].active = index;
        self.more_menu = None;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
    }

    pub fn cycle_tab(&mut self, pane: usize, delta: isize, tx: &mut Tx) {
        let Some(pane_state) = self.panes.get(pane) else {
            return;
        };
        if pane_state.tabs.is_empty() {
            return;
        }
        let len = pane_state.tabs.len() as isize;
        let index = (pane_state.active as isize + delta).rem_euclid(len) as usize;
        self.active_pane = pane;
        self.panes[pane].active = index;
        self.more_menu = None;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
    }

    pub fn close_active_tab(&mut self, tx: &mut Tx) {
        let pane = self.active_pane;
        let index = self.panes[pane].active;
        self.close_tab(pane, index, tx);
    }

    pub fn close_tab(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if pane >= self.panes.len() || index >= self.panes[pane].tabs.len() {
            return;
        }
        self.more_menu = None;
        if self.panes[pane].tabs.len() > 1 {
            let was_active = self.panes[pane].active == index;
            self.panes[pane].tabs.remove(index);
            if self.panes[pane].active > index {
                self.panes[pane].active -= 1;
            } else if was_active || self.panes[pane].active >= self.panes[pane].tabs.len() {
                self.panes[pane].active = index.min(self.panes[pane].tabs.len() - 1);
            }
            if pane == self.active_pane {
                tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
                tx.focus(pane_viewport(pane), true);
            }
            return;
        }
        if self.panes.len() > 1 {
            self.panes.remove(pane);
            if self.active_pane > pane {
                self.active_pane -= 1;
            } else if self.active_pane == pane {
                self.active_pane = pane.min(self.panes.len() - 1);
            }
            let active = self.active_pane;
            tx.scroll_to_instant(pane_viewport(active), 0.0, 0.0);
            tx.focus(pane_viewport(active), true);
            return;
        }
        let id = self.allocate_tab_id();
        self.panes[pane].tabs.clear();
        self.panes[pane].tabs.push(Tab::empty(id));
        self.panes[pane].active = 0;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
    }

    pub fn split_right(&mut self, pane: usize, tx: &mut Tx) {
        if pane >= self.panes.len() {
            return;
        }
        let path = self.panes[pane]
            .active_tab()
            .note
            .as_ref()
            .map(|note| note.path.clone());
        self.split_pane(pane, path.as_deref(), tx);
    }

    fn split_pane(&mut self, pane: usize, path: Option<&str>, tx: &mut Tx) {
        let id = self.allocate_tab_id();
        let at = (pane + 1).min(self.panes.len());
        self.panes.insert(
            at,
            Pane {
                tabs: vec![Tab::empty(id)],
                active: 0,
            },
        );
        self.active_pane = at;
        self.more_menu = None;
        if let Some(path) = path {
            self.navigate(at, path, None, OpenKind::Replace, tx);
        } else {
            tx.scroll_to_instant(pane_viewport(at), 0.0, 0.0);
            tx.focus(pane_viewport(at), true);
        }
    }

    pub fn split_with_note(&mut self, path: &str) -> Result<(), String> {
        let at = self.active_pane + 1;
        let mut tx = Tx::default();
        self.split_pane(self.active_pane, Some(path), &mut tx);
        if self.active_pane == at {
            Ok(())
        } else {
            Err("the split pane was not created".to_owned())
        }
    }

    fn navigate(
        &mut self,
        pane: usize,
        path: &str,
        heading: Option<&str>,
        kind: OpenKind,
        tx: &mut Tx,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        self.more_menu = None;
        let tab_index = match kind {
            OpenKind::NewTab => {
                let id = self.allocate_tab_id();
                self.panes[pane].tabs.push(Tab::empty(id));
                self.panes[pane].active = self.panes[pane].tabs.len() - 1;
                self.panes[pane].active
            }
            _ => self.panes[pane].active,
        };
        if kind == OpenKind::Replace
            && self.panes[pane].tabs[tab_index]
                .note
                .as_ref()
                .is_some_and(|note| note.path == path)
        {
            if let Some(heading) = heading {
                self.reveal_heading(pane, heading, tx);
            }
            return;
        }
        self.panes[pane].tabs[tab_index].pending = Some(PendingOpen {
            heading: heading.map(str::to_owned),
            push_history: kind != OpenKind::History,
        });
        if self.sync {
            let result = vault::load_note(&self.root, path);
            let _ = self.apply_note_result(pane, tab_index, result, Some(tx));
        } else {
            self.next_request += 1;
            let request = self.next_request;
            self.panes[pane].tabs[tab_index].request = request;
            self.loader
                .start_note(self.root.clone(), request, path.to_owned());
        }
    }

    fn apply_note_result(
        &mut self,
        pane: usize,
        tab_index: usize,
        result: Result<LoadedNote, String>,
        tx: Option<&mut Tx>,
    ) -> Result<(), String> {
        if pane >= self.panes.len() || tab_index >= self.panes[pane].tabs.len() {
            return Err("the tab was closed".to_owned());
        }
        let note = match result {
            Ok(note) => note,
            Err(error) => {
                let tab = &mut self.panes[pane].tabs[tab_index];
                tab.pending = None;
                tab.request = 0;
                self.notice = Some(error.clone());
                return Err(error);
            }
        };
        let path = note.path.clone();
        let pane_active = self.active_pane == pane && self.panes[pane].active == tab_index;
        let old_path = self.panes[pane].tabs[tab_index]
            .note
            .as_ref()
            .map(|note| note.path.clone());
        let pending = self.panes[pane].tabs[tab_index].pending.take();
        let tab = &mut self.panes[pane].tabs[tab_index];
        tab.note = Some(note);
        tab.request = 0;
        let push_history = pending.as_ref().is_some_and(|pending| pending.push_history);
        if push_history {
            if tab.history.is_empty() {
                tab.history.push(path.clone());
                tab.history_index = 0;
            } else if tab.history.get(tab.history_index).map(String::as_str) != Some(path.as_str())
            {
                tab.history.truncate(tab.history_index + 1);
                tab.history.push(path.clone());
                tab.history_index = tab.history.len() - 1;
            }
        } else if tab.history.is_empty() {
            tab.history.push(path.clone());
            tab.history_index = 0;
        }
        self.error = None;
        self.notice = None;
        self.loading = false;
        if pane_active {
            self.expand_ancestors(&path);
            if let Some(tx) = tx {
                let different = old_path.as_deref() != Some(path.as_str());
                let heading = pending.and_then(|pending| pending.heading);
                self.apply_open_requests(pane, heading.as_deref(), different, tx);
            }
        }
        Ok(())
    }

    fn apply_open_requests(
        &mut self,
        pane: usize,
        heading: Option<&str>,
        different: bool,
        tx: &mut Tx,
    ) {
        if let Some(heading) = heading
            && self.reveal_heading(pane, heading, tx)
        {
            return;
        }
        if different {
            tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        }
    }

    fn reveal_heading(&mut self, pane: usize, fragment: &str, tx: &mut Tx) -> bool {
        let Some(note) = self.pane_note(pane) else {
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
        tx.scroll_into_view_in(
            pane_viewport(pane),
            format!("pane:{pane}:heading-{}", heading.id),
        );
        true
    }

    fn expand_ancestors(&mut self, path: &str) {
        for folder in vault::ancestors(path) {
            self.expanded.insert(folder);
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
                self.error = vault.note_error;
                let id = self.allocate_tab_id();
                let mut tab = Tab::empty(id);
                if let Some(note) = vault.note {
                    let path = note.path.clone();
                    tab.note = Some(note);
                    tab.history.push(path);
                }
                self.panes = vec![Pane {
                    tabs: vec![tab],
                    active: 0,
                }];
                self.active_pane = 0;
                self.more_menu = None;
                if let Some(path) = self.active_path().map(str::to_owned) {
                    self.expand_ancestors(&path);
                }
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
                let found = self
                    .panes
                    .iter()
                    .enumerate()
                    .find_map(|(pane, pane_state)| {
                        pane_state
                            .tabs
                            .iter()
                            .position(|tab| tab.request == request)
                            .map(|tab| (pane, tab))
                    });
                let Some((pane, tab)) = found else {
                    return false;
                };
                let _ = self.apply_note_result(pane, tab, result, Some(tx));
                true
            }
        }
    }

    fn allocate_tab_id(&mut self) -> u64 {
        self.next_tab_id += 1;
        self.next_tab_id
    }
}

pub fn pane_viewport(pane: usize) -> String {
    format!("pane:{pane}:note-viewport")
}

pub fn pane_key(pane: usize, suffix: &str) -> String {
    format!("pane:{pane}:{suffix}")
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

fn primary(mask: Mods) -> bool {
    mask.cmd || mask.ctrl
}

fn shortcut(event: &KeyEvent, character: char) -> bool {
    if event.is_command(character) {
        return true;
    }
    event.mods.ctrl
        && !event.mods.cmd
        && matches!(&event.key, Key::Text(text) if text.eq_ignore_ascii_case(&character.to_string()))
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape && state.more_menu.is_some() {
        state.close_more();
        return true;
    }
    if shortcut(event, 'w') {
        state.close_active_tab(tx);
        return true;
    }
    if shortcut(event, 't') {
        let pane = state.active_pane;
        state.new_empty_tab(pane, tx);
        return true;
    }
    if primary(event.mods) && !event.mods.alt && event.key == Key::Tab {
        let delta = if event.mods.shift { -1 } else { 1 };
        let pane = state.active_pane;
        state.cycle_tab(pane, delta, tx);
        return true;
    }
    if event.mods.alt && event.key == Key::Left {
        let pane = state.active_pane;
        state.go_back(pane, tx);
        return true;
    }
    if event.mods.alt && event.key == Key::Right {
        let pane = state.active_pane;
        state.go_forward(pane, tx);
        return true;
    }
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
    let Some(meta) = state.tree_index.node(&focused) else {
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

fn scene_split(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(ACTIVE_PROJECTS_NOTE);
    let _ = state.split_with_note(PITCH_NOTE);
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
            ("split", scene_split),
        ],
        ..AppSpec::new("Margen", (1500.0, 844.0), init, view)
    });
}

#[cfg(test)]
mod tests;
