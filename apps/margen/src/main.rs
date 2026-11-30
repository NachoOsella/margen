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
mod tests {
    use super::*;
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
                alt: true,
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
        state.panes[0].tabs[0].history = vec![path.to_owned()];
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
        for key in [
            pane_key(0, "new-tab"),
            active_close_key(&rt.state, 0),
            pane_key(0, "view-more"),
        ] {
            let control = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(&key[..]))
                .unwrap_or_else(|| panic!("{key} is in the shell"));
            assert!(control.focusable, "{key} is actionable");
        }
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
        click(&mut rt, "vault:Self-hosting is a design problem");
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

        let left_tab = active_tab_key(&rt.state, 0);
        click(&mut rt, &left_tab);
        assert_eq!(rt.state.active_pane, 0);
        let right_tab = active_tab_key(&rt.state, 1);
        click(&mut rt, &right_tab);
        assert_eq!(rt.state.active_pane, 1);

        command(&mut rt, 'w');
        assert_eq!(rt.state.panes.len(), 1);
        assert_eq!(rt.state.active_pane, 0);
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
            .find("url:https://ollama.com")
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
        let rt = timed(source);
        assert!(
            texts(&rt)
                .iter()
                .any(|text| text.contains("Welcome and only B"))
        );
        assert!(rt.find("vault:Welcome").is_some());
        assert!(rt.find("vault:index/by-area").is_some());
    }

    #[test]
    fn list_property_items_keep_mixed_inline_links() {
        let source =
            "---\nrelated:\n  - \"[[Welcome]] and [[index/by-area|only B]]\"\n---\n\nBody.\n";
        let rt = timed(source);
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
        let mut kitchen = shell(Some(KITCHEN_SINK_NOTE), (1500.0, 844.0));
        assert!(
            kitchen.find("vault:Welcome\u{1f}Folders").is_some(),
            "cross-note heading link"
        );
        click(&mut kitchen, "vault:Welcome\u{1f}Folders");
        assert_eq!(active_path(&kitchen), "Welcome.md");
        assert!(kitchen.find(&pane_key(0, "heading-folders")).is_some());

        let filler = "Filler paragraph.\n\n".repeat(60);
        let source = format!("# Start\n\n[[#Deep]]\n\n{filler}## Deep\n\nThe end.\n");
        let mut rt = timed(&source);
        let (x, y) = rt.find("vault:\u{1f}Deep").expect("same-note heading link");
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
        let source = format!(
            "# A\n\n[[Pitches/Local LLMs make note-taking private again#Missing]]\n\n{filler}"
        );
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
        assert_eq!(active_path(&relative), "Welcome.md");
        let encoded = open("vault:Pitches/Local LLMs make note-taking private again.md");
        assert_eq!(active_path(&encoded), PITCH_NOTE);
        let heading = open("vault:Welcome.md\u{1f}Folders");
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

        assert!(rt.find("vault:Archive/Folder/Local.md").is_none());
        assert!(rt.find("vault:Folder/Local.md").is_none());
        assert!(rt.find("vault:A?B.md").is_some());
        let missing = "missing:./Folder/Local.md";
        assert!(rt.find(missing).is_some());
        click(&mut rt, missing);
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
        click(&mut rt, "vault:Self-hosting is a design problem");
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
}
