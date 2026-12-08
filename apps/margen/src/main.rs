//! Margen's window: the vault explorer, tabbed reading panes and the shell around them.
//!
//! `margen [VAULT_DIR]` opens a vault. In debug builds an omitted folder falls back to
//! `fixtures/sample-vault` relative to the workspace; release builds require the argument.
//! `cargo run -p margen` opens the window. Debug builds also accept Rune's headless flags, so
//! `cargo run -p margen -- --snap target/snap.png` renders the same view without a window.

#![forbid(unsafe_code)]

mod ai;
mod bookmarks;
mod commands;
mod device;
mod editor_view;
mod embeds;
mod find;
mod graph;
mod help;
mod hotkeys;
mod i18n;
mod icons;
mod link_complete;
mod list_marks;
mod mermaid;
mod motion;
mod notes_ops;
mod palette;
mod pdf;
mod properties;
mod reading;
mod ribbon;
mod rightpanel;
mod save;
mod search;
mod settings;
mod sidebar;
mod splitter;
mod statusbar;
mod study;
mod sync;
mod tab_menu;
mod table;
mod templates;
mod theme;
mod trash_ui;
mod vault;
mod vault_switcher;
mod vim;
mod widgets;
mod wikilinks;
mod workspace;
mod zen;
mod zoom;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use core_config::{Chord, DeviceSettings, Key as BindingKey, Keybindings, Modifiers};
use core_index::{Index, QuickMatch};
use core_vault::{VaultPath, VaultTree};
use rune::{AppSpec, Cursor, Cx, El, Key, KeyEvent, Mods, Tx, Waker, col, row};

use crate::commands::Command;
use crate::hotkeys::{Hotkeys, Press};
use crate::palette::{Entry, Mode, Palette};
use crate::vault::{LoadMessage, LoadedNote, Loader, TreeIndex};

pub const PITCH_NOTE: &str = "Pitches/Local LLMs make note-taking private again.md";
pub const KITCHEN_SINK_NOTE: &str = "System & Maintenance/Markdown kitchen sink.md";
pub const ACTIVE_PROJECTS_NOTE: &str = "index/active-projects.md";
/// The read-only reference PDF the sample vault ships, for the viewer and preview scenes.
pub const REFERENCE_PDF: &str = "REF_color-theory-fundamentals.pdf";

/// The persisted split ratio stays inside this margin of either edge, so no pane starts empty.
const SPLIT_RATIO_MIN: f32 = 0.1;
/// How many recently opened notes the switcher's empty query lists first.
const RECENT_NOTES: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenKind {
    Replace,
    NewTab,
    History(usize),
}

#[derive(Clone)]
pub struct HistoryEntry {
    pub path: String,
    pub heading: Option<String>,
    pub scroll: f32,
}

/// What a tab should do once its buffer is safely on disk. A close or a note switch waits for the
/// save in flight instead of dropping the draft.
pub(crate) enum PendingAction {
    Close,
    Navigate {
        path: String,
        heading: Option<String>,
        kind: OpenKind,
        restore_scroll: Option<f32>,
        line: Option<LineTarget>,
    },
}

/// Where a search match sits: its 1-based source line when the search ran and the text that
/// matched there. The line can be stale by the time the note opens, so the text anchors it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineTarget {
    pub line: usize,
    pub needle: String,
}

/// A [`LineTarget`] found in the source that is actually open.
struct Landing {
    line: usize,
    /// Bytes of the match in the whole source.
    range: std::ops::Range<usize>,
}

/// The line of `source` that holds `target.needle`, nearest to the line the search reported. A
/// shorter or edited file moves the line, so it is clamped first and then searched outward. `None`
/// when the text is gone.
fn locate(source: &str, target: &LineTarget) -> Option<Landing> {
    let lines = reading::Lines::new(source);
    let count = lines.count();
    let bounds = |line: usize| {
        let start = lines.start(line)?;
        let end = lines.start(line + 1).unwrap_or(source.len());
        Some(start..end)
    };
    let in_line = |line: usize| {
        let bounds = bounds(line)?;
        let text = &source[bounds.clone()];
        let at = if target.needle.is_empty() {
            0
        } else {
            text.find(&target.needle).or_else(|| {
                text.to_ascii_lowercase()
                    .find(&target.needle.to_ascii_lowercase())
            })?
        };
        let start = bounds.start + at;
        Some(Landing {
            line,
            range: start..start + target.needle.len(),
        })
    };
    if target.needle.is_empty() {
        return (target.line >= 1 && target.line <= count)
            .then(|| in_line(target.line))
            .flatten();
    }
    let origin = target.line.clamp(1, count);
    (0..count).find_map(|distance| {
        in_line(origin + distance).or_else(|| origin.checked_sub(distance).and_then(in_line))
    })
}

struct PendingOpen {
    heading: Option<String>,
    line: Option<LineTarget>,
    push_history: bool,
    history_step: Option<usize>,
    restore_scroll: Option<f32>,
}

struct PendingView {
    heading: Option<String>,
    line: Option<usize>,
    scroll: Option<f32>,
    reset: bool,
}

pub struct Tab {
    pub id: u64,
    /// A graph tab draws the vault's link graph instead of a note.
    pub graph: bool,
    pub note: Option<LoadedNote>,
    /// A PDF tab draws a document instead of a note; `note` is then `None`.
    pub pdf: Option<pdf::Doc>,
    pub editor: editor_view::EditorTab,
    pub history: Vec<HistoryEntry>,
    pub history_index: usize,
    pub scroll: f32,
    request: u64,
    pending: Option<PendingOpen>,
    pending_view: Option<PendingView>,
}

impl Tab {
    fn empty(id: u64) -> Self {
        Self {
            id,
            graph: false,
            note: None,
            pdf: None,
            editor: editor_view::EditorTab::empty(),
            history: Vec::new(),
            history_index: 0,
            scroll: 0.0,
            request: 0,
            pending: None,
            pending_view: None,
        }
    }

    pub fn title(&self) -> String {
        if self.graph {
            return i18n::t(i18n::Msg::GraphView).to_owned();
        }
        if let Some(pdf) = &self.pdf {
            return pdf.title();
        }
        self.note
            .as_ref()
            .map(|note| vault::note_title(&note.path))
            .unwrap_or_else(|| i18n::t(i18n::Msg::NewTab).to_owned())
    }

    /// The vault file the tab shows, whether it is a note or a PDF.
    pub fn file_path(&self) -> Option<&str> {
        self.pdf
            .as_ref()
            .map(|doc| doc.path.as_str())
            .or_else(|| self.note.as_ref().map(|note| note.path.as_str()))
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
    pub scroll_live: Arc<Mutex<f32>>,
    pub tab_list_width: f32,
    /// Share of the pane row, so a divider between panes holds a ratio rather than pixels.
    pub weight: f32,
    /// The width layout gave this pane, in points; the divider reads it to compute the ratio.
    pub width: f32,
    /// The height layout gave the note viewport, in points: what Vim pages by.
    pub height: f32,
}

impl Pane {
    fn new(tab: Tab) -> Self {
        Self {
            tabs: vec![tab],
            active: 0,
            scroll_live: Arc::new(Mutex::new(0.0)),
            tab_list_width: 0.0,
            weight: 1.0,
            width: 0.0,
            height: 0.0,
        }
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len().saturating_sub(1))]
    }
}

pub struct State {
    pub panes: Vec<Pane>,
    pub active_pane: usize,
    pub more_menu: Option<usize>,
    pub tab_menu: Option<usize>,
    pub graph: graph::GraphState,
    /// Zen mode: the note alone, with the panels it hid remembered.
    pub zen: zen::ZenState,
    /// Whether the shortcuts and flashcard-syntax reference is on screen.
    pub help_open: bool,
    /// Full-window image preview modal opened from an inline embedded image.
    pub image_lightbox: Option<embeds::ImageLightbox>,

    pub tree: VaultTree,
    pub expanded: HashSet<String>,
    pub toggled_callouts: HashSet<String>,
    /// Mermaid blocks the reader switched to their source, keyed by note path and block start.
    pub mermaid_source: HashSet<String>,
    /// The width each Mermaid card was laid out in, so a wide drawing fits the pane.
    pub mermaid_widths: HashMap<String, f32>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub loading: bool,
    pub sidebar_open: bool,
    /// The interface zoom and the wheel gesture stepping it; see [`zoom`].
    pub zoom: zoom::Zoom,
    pub status_bar_open: bool,
    /// Which view the sidebar header shows.
    pub sidebar_panel: sidebar::Panel,
    pub explorer_sort: core_vault::SortOrder,
    pub search: search::Search,
    /// The left sidebar width the user dragged, in points.
    pub sidebar_width: f32,
    /// The window width the last layout reported, which bounds the sidebar.
    pub window_width: f32,
    /// The window height the last layout reported; zero until the first layout.
    window_height: f32,
    /// The workspace's own width, independent of the widths its children request.
    workspace_width: Option<f32>,
    /// Ratio of the left pane when the first pane splits, kept across launches.
    pub split_ratio: f32,
    /// The divider the pointer is over, and the one a drag holds.
    hovered_splitter: Option<String>,
    dragging_splitter: Option<String>,
    /// Where the device settings live and the worker that writes them, when the app has a file.
    device_path: Option<PathBuf>,
    device_saver: Option<device::Saver>,
    pub right: rightpanel::RightSidebar,
    pub settings: settings::SettingsUi,
    /// The GitHub sync panel: connection state, pending local changes and the manual sync.
    pub sync_ui: sync::SyncUi,
    /// The AI assistant: ChatGPT sign-in, chat, quick actions and flashcard suggestions.
    pub ai: ai::AiShell,
    /// Creating, renaming, trashing and watching notes, with their dialogs.
    pub notes: notes_ops::Notes,
    pub bookmarks: core_workspace::Bookmarks,
    pub template_picker: templates::Picker,
    pub trash_dialog: Option<trash_ui::Dialog>,
    pub recent_vaults: Vec<String>,
    pub vault_switcher: vault_switcher::VaultSwitcherState,
    last_clock: f64,
    command_language: i18n::Lang,
    /// Page rasters and page counts for PDF viewer tabs and inline previews.
    pub pdf: pdf::Viewer,
    pub commands: Vec<Command>,
    pub palette: Palette,
    pub wikilinks: wikilinks::Links,
    pub find: find::Find,
    pub link_complete: link_complete::Completion,
    /// Vim input: per-tab editor engines, the reader's and the explorer's, and the badge's mode.
    pub vim: vim::VimState,
    /// The editor's right-click AI menu, while it is open.
    pub editor_ai_menu: Option<editor_view::EditorAiMenu>,
    pub study: study::Study,
    pub props: properties::PropsUi,
    hotkeys: Hotkeys,
    /// Notes opened, most recent first, for the switcher's empty query.
    recent: Vec<String>,
    /// Bumped when the index or the recent list changes, so the palette knows to recompute.
    revision: u64,
    /// The vault index, shared with the search task thread.
    index: Arc<Index>,
    /// Counts installed index revisions, so a search answer names the one it read.
    index_revision: u64,
    /// Bumped whenever `index` is replaced, so an update built on an older index is redone.
    index_epoch: u64,
    /// Index edits waiting for the worker, in order.
    index_queue: Vec<vault::IndexEdit>,
    /// The edits the worker is applying now, kept so they can be redone on a newer index.
    index_sent: Option<Vec<vault::IndexEdit>>,
    /// A search match waiting for its note to arrive in `pane`.
    tree_index: TreeIndex,
    root: PathBuf,
    sync: bool,
    /// Whether the vault's settings may be written. Headless runs never write.
    persist: bool,
    next_tab_id: u64,
    next_request: u64,
    next_save_request: u64,
    refresh_save_watermark: u64,
    refresh_load_watermark: u64,
    /// The newest save request whose parsed note is in the index, per note path.
    indexed_saves: HashMap<String, u64>,
    /// Where recovery copies go when a draft can be written neither in place nor beside it.
    draft_dirs: Vec<save::DraftDir>,
    /// Bumped whenever the index takes bytes read from disk (a vault load or refresh, an
    /// external change, a note load), so a save parse started before it can tell.
    disk_epoch: u64,
    loader: Loader,
    saver: save::Saver,
    scratch: rune::TextEdit,
    pub embeds: embeds::Embeds,
}

impl State {
    pub fn open(candidates: Vec<PathBuf>, sync: bool) -> Self {
        // A headless run renders the vault without writing to it.
        Self::open_with(candidates, sync, !sync)
    }

    /// `persist` is false for headless runs and tests: settings changes apply but are not saved.
    pub(crate) fn open_with(candidates: Vec<PathBuf>, sync: bool, persist: bool) -> Self {
        let mut state = Self {
            panes: vec![Pane::new(Tab::empty(0))],
            active_pane: 0,
            more_menu: None,
            tab_menu: None,
            graph: graph::GraphState::default(),
            zen: zen::ZenState::default(),
            help_open: false,
            image_lightbox: None,
            tree: VaultTree::default(),
            expanded: HashSet::new(),
            toggled_callouts: HashSet::new(),
            mermaid_source: HashSet::new(),
            mermaid_widths: HashMap::new(),
            error: None,
            notice: None,
            loading: !candidates.is_empty(),
            sidebar_open: true,
            zoom: zoom::Zoom::default(),
            status_bar_open: true,
            sidebar_panel: sidebar::Panel::Files,
            explorer_sort: Default::default(),
            search: search::Search::default(),
            sidebar_width: theme::SIDEBAR_WIDTH,
            window_width: 1500.0,
            window_height: 0.0,
            workspace_width: None,
            split_ratio: 0.5,
            hovered_splitter: None,
            dragging_splitter: None,
            device_path: None,
            device_saver: None,
            right: rightpanel::RightSidebar::default(),
            settings: settings::SettingsUi::new(),
            sync_ui: sync::SyncUi::new(),
            ai: ai::AiShell::new(),
            notes: notes_ops::Notes::default(),
            bookmarks: Default::default(),
            template_picker: Default::default(),
            trash_dialog: None,
            recent_vaults: Vec::new(),
            vault_switcher: vault_switcher::VaultSwitcherState::default(),
            last_clock: 0.0,
            command_language: i18n::active(),
            pdf: pdf::Viewer::with_sync(sync),
            commands: command_registry(),
            palette: Palette::new(),
            wikilinks: wikilinks::Links::default(),
            find: find::Find::default(),
            link_complete: link_complete::Completion::default(),
            vim: vim::VimState::default(),
            editor_ai_menu: None,
            study: study::Study::new(sync),
            props: properties::PropsUi::default(),
            hotkeys: Hotkeys::new(Keybindings::defaults()),
            recent: Vec::new(),
            revision: 0,
            index: Arc::new(Index::new()),
            index_revision: 0,
            index_epoch: 0,
            index_queue: Vec::new(),
            index_sent: None,
            tree_index: TreeIndex::default(),
            root: PathBuf::new(),
            sync,
            persist,
            next_tab_id: 0,
            next_request: 0,
            next_save_request: 0,
            refresh_save_watermark: 0,
            refresh_load_watermark: 0,
            indexed_saves: HashMap::new(),
            draft_dirs: Vec::new(),
            disk_epoch: 0,
            loader: Loader::default(),
            saver: save::Saver::default(),
            scratch: rune::TextEdit::new(""),
            embeds: embeds::Embeds::with_sync(sync),
        };
        if candidates.is_empty() {
            return state;
        }
        if sync {
            let loaded = vault::load_vault(&candidates);
            state.apply_vault(loaded);
        } else {
            state.loader.start_vault(candidates);
        }
        state
    }

    pub(crate) fn saver(&self) -> &save::Saver {
        &self.saver
    }

    pub(crate) fn is_sync(&self) -> bool {
        self.sync
    }

    pub(crate) fn disk_epoch(&self) -> u64 {
        self.disk_epoch
    }

    pub(crate) fn draft_dirs(&self) -> &[save::DraftDir] {
        &self.draft_dirs
    }

    pub(crate) fn allocate_save_request(&mut self) -> u64 {
        self.next_save_request += 1;
        self.next_save_request
    }

    /// Replaces the note's index record after a save, so backlinks and tags stay current.
    pub(crate) fn upsert_index(&mut self, path: &str, source: &str) {
        let Ok(path) = VaultPath::new(path) else {
            return;
        };
        self.index_upsert(path, source);
    }

    /// The one way to change the index: it moves the revision counters and re-runs the search
    /// pane, so no caller can leave the window reading a stale index.
    ///
    /// A threaded state parses and copies the index on a worker; the edit shows once
    /// [`LoadMessage::Index`] lands.
    pub(crate) fn index_upsert(&mut self, path: VaultPath, source: &str) {
        self.edit_index(vault::IndexEdit::Upsert(path, source.to_owned()));
    }

    fn edit_index(&mut self, edit: vault::IndexEdit) {
        if self.sync {
            edit.apply(&self.root, Arc::make_mut(&mut self.index));
            self.index_changed();
            return;
        }
        self.index_queue.push(edit);
        self.start_index_update();
    }

    /// Hands the queued edits to one worker at a time, so they apply in order.
    fn start_index_update(&mut self) {
        if self.index_sent.is_some() || self.index_queue.is_empty() {
            return;
        }
        let edits = std::mem::take(&mut self.index_queue);
        self.loader.start_index_update(
            self.root.clone(),
            Arc::clone(&self.index),
            self.index_epoch,
            edits.clone(),
        );
        self.index_sent = Some(edits);
    }

    fn clear_pending_index_edits(&mut self) {
        if let Some(sent) = &mut self.index_sent {
            sent.clear();
        }
        self.index_queue.clear();
    }

    /// Converts queued and in-flight edits to disk refreshes so pre-refresh bytes never
    /// resurrect deleted notes or overwrite newer snapshots, while keeping newly created notes.
    fn reconcile_pending_index_edits(&mut self) {
        fn into_refreshes(
            edits: Vec<vault::IndexEdit>,
            seen: &mut HashSet<VaultPath>,
        ) -> Vec<vault::IndexEdit> {
            let mut refreshes = Vec::new();
            for edit in edits {
                let path = edit.into_path();
                if seen.insert(path.clone()) {
                    refreshes.push(vault::IndexEdit::Refresh(path));
                }
            }
            refreshes
        }

        let mut seen = HashSet::new();
        if let Some(sent) = self.index_sent.take() {
            self.index_sent = Some(into_refreshes(sent, &mut seen));
        }
        let queued = std::mem::take(&mut self.index_queue);
        self.index_queue = into_refreshes(queued, &mut seen);
    }

    /// Installs an index the worker built. One built on a replaced index is redone on the
    /// current one, so a vault refresh that landed meanwhile keeps the edits.
    fn apply_index_update(&mut self, epoch: u64, index: Index) -> bool {
        let sent = self.index_sent.take().unwrap_or_default();
        let applied = epoch == self.index_epoch;
        if applied {
            self.index = Arc::new(index);
            self.index_epoch += 1;
            self.index_changed();
        } else {
            let queued = std::mem::take(&mut self.index_queue);
            self.index_queue = sent;
            for edit in queued {
                if matches!(edit, vault::IndexEdit::Refresh(_))
                    && self.index_queue.iter().any(|pending| {
                        matches!(pending, vault::IndexEdit::Refresh(_))
                            && pending.path() == edit.path()
                    })
                {
                    continue;
                }
                self.index_queue.push(edit);
            }
        }
        self.start_index_update();
        applied
    }

    /// Updates the index after a save. A threaded save has already parsed the note on its worker
    /// and delivers the record separately; a synchronous state parses here.
    pub(crate) fn index_after_save(&mut self, path: &str, source: &str) {
        if self.is_sync() {
            self.upsert_index(path, source);
        }
    }

    /// Installs a record the save worker already parsed, so the UI thread does no parsing. A
    /// record is stale, and dropped, when it is for another vault, older than a record already
    /// installed for the note (workers finish in any order), or when the index read the note from
    /// disk after the save started and found bytes other than the ones the save replaced: those
    /// are newer than this save.
    pub(crate) fn install_built_note(&mut self, built: save::BuiltNote) -> bool {
        if built.root != self.root {
            return false;
        }
        let path = built.note.path.as_str().to_owned();
        let installed = self.indexed_saves.get(&path).copied().unwrap_or(0);
        if built.request < installed {
            return false;
        }
        if built.index_epoch != self.disk_epoch {
            let indexed = self.index.note(&built.note.path).map(|note| note.source());
            let current =
                indexed == Some(built.replaced.as_str()) || indexed == Some(built.note.source());
            if !current {
                return false;
            }
        }
        self.indexed_saves.insert(path, built.request);
        if built.request <= self.refresh_save_watermark {
            self.edit_index(vault::IndexEdit::Refresh(built.note.path.clone()));
        } else {
            self.edit_index(vault::IndexEdit::Insert(Box::new(built.note)));
        }
        self.sync
    }

    fn index_changed(&mut self) {
        self.revision += 1;
        self.index_revision += 1;
        search::index_changed(self);
    }

    pub fn active_note(&self) -> Option<&LoadedNote> {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .and_then(|tab| tab.note.as_ref())
    }

    /// The loaded index, which the sidebars read without touching disk.
    pub fn index(&self) -> &Index {
        &self.index
    }

    pub fn active_path(&self) -> Option<&str> {
        self.active_note().map(|note| note.path.as_str())
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.panes
            .get(self.active_pane)
            .and_then(|pane| pane.tabs.get(pane.active))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.panes
            .get_mut(self.active_pane)
            .and_then(|pane| pane.tabs.get_mut(pane.active))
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

    /// The widest the left sidebar may be: half the window, never under its minimum.
    pub fn sidebar_max_width(&self) -> f32 {
        (self.window_width * theme::SIDEBAR_MAX_FRACTION).max(theme::SIDEBAR_MIN_WIDTH)
    }

    /// The width the sidebar draws at, bounded by the current window.
    pub fn sidebar_visible_width(&self) -> f32 {
        self.sidebar_width
            .clamp(theme::SIDEBAR_MIN_WIDTH, self.sidebar_max_width())
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = width;
        self.panels_changed();
    }

    /// Records the window width from layout, so the sidebar's bound follows a window resize.
    pub fn set_window_size(&mut self, width: f32, height: f32) {
        let known = self.window_height > 0.0;
        let changed =
            (self.window_width - width).abs() > 0.5 || (self.window_height - height).abs() > 0.5;
        if changed {
            self.window_width = width;
            self.window_height = height;
            // The first layout only reports the size the window opened at.
            if known {
                self.panels_changed();
            }
        }
    }

    /// The window height the last layout reported, or `0.0` before the first layout.
    pub fn window_height(&self) -> f32 {
        self.window_height
    }

    /// The width `pane` last reported, or `0.0` before its first layout.
    pub fn pane_width(&self, pane: usize) -> f32 {
        self.panes.get(pane).map_or(0.0, |pane| pane.width)
    }

    pub fn set_pane_width(&mut self, pane: usize, width: f32) {
        if let Some(pane) = self.panes.get_mut(pane)
            && (pane.width - width).abs() > 0.5
        {
            pane.width = width;
        }
    }

    pub fn set_pane_height(&mut self, pane: usize, height: f32) {
        if let Some(pane) = self.panes.get_mut(pane)
            && (pane.height - height).abs() > 0.5
        {
            pane.height = height;
        }
    }

    /// Opens `path` as [`State::open_path`] does and, with Vim on, puts the keyboard in the note
    /// so its motions work at once: the explorer, the quick switcher and bookmarks open notes
    /// this way.
    pub fn open_path_and_focus(&mut self, path: &str, new_tab: bool, tx: &mut Tx) {
        self.open_path(path, new_tab, tx);
        if self.settings.config.vim.enabled {
            vim::focus_note(self, self.active_pane, tx);
        }
    }

    /// Applies a pane divider drag: `left` is the new width of pane `index - 1`.
    ///
    /// Panes keep a share of the row rather than a pixel width, so the same ratio survives a
    /// window resize; only the two panes the divider separates change size.
    pub fn resize_panes(&mut self, index: usize, left: f32) {
        if index == 0 || index >= self.panes.len() {
            return;
        }
        let total = self.panes[index - 1].width + self.panes[index].width;
        if total <= 0.0 {
            return;
        }
        let room: f32 = self.panes.iter().map(|pane| pane.width).sum();
        let floor = (theme::pane_floor(room, self.panes.len()) / total).min(0.5);
        let ratio = (left / total).clamp(floor.max(0.05), (1.0 - floor).min(0.95));
        let sum = self.panes[index - 1].weight + self.panes[index].weight;
        self.panes[index - 1].weight = sum * ratio;
        self.panes[index].weight = sum * (1.0 - ratio);
        if self.panes.len() == 2 {
            self.split_ratio = ratio;
        }
        self.panels_changed();
    }

    /// Starts reading the device settings file, on this thread when headless and on the loader
    /// otherwise, and queues writes to it from then on.
    pub fn attach_device(&mut self, path: Option<PathBuf>) {
        // Headless runs and tests never read or write the device file.
        let Some(path) = path.filter(|_| !rune::is_headless()) else {
            return;
        };
        self.device_path = Some(path.clone());
        self.device_saver = Some(device::Saver::new(path.clone()));
        if self.sync {
            let settings = device::read(&path);
            self.apply_device(settings);
        } else {
            self.loader.start_device(path);
        }
    }

    fn apply_device(&mut self, settings: DeviceSettings) {
        if settings.left_sidebar.width > 0.0 {
            self.sidebar_width = settings.left_sidebar.width;
        }
        self.sidebar_width = self
            .sidebar_width
            .clamp(theme::SIDEBAR_MIN_WIDTH, self.sidebar_max_width());
        self.sidebar_open = !settings.left_sidebar.collapsed;
        if settings.right_sidebar.width > 0.0 {
            self.right.width = settings.right_sidebar.width;
        }
        self.right.open = !settings.right_sidebar.collapsed;
        if settings.split_ratio.is_finite() {
            self.split_ratio = settings
                .split_ratio
                .clamp(SPLIT_RATIO_MIN, 1.0 - SPLIT_RATIO_MIN);
        }
        self.restore_ui_zoom(settings.ui_zoom);
        for path in settings.recent_vaults {
            if self.recent_vaults.len() >= vault_switcher::MAX_RECENT_VAULTS {
                break;
            }
            if !path.is_empty() && !self.recent_vaults.iter().any(|seen| seen == &path) {
                self.recent_vaults.push(path);
            }
        }
        if !self.root.as_os_str().is_empty() {
            let root = self.root.clone();
            if self.record_recent_vault(&root) && self.persist {
                self.panels_changed();
            }
        }
    }

    /// The sizes this device remembers.
    pub fn panels(&self) -> device::Panels {
        device::Panels {
            sidebar_width: self.sidebar_visible_width(),
            sidebar_collapsed: !self.sidebar_open,
            right_sidebar_width: self.right_visible_width(),
            right_sidebar_collapsed: !self.right.open,
            split_ratio: self.split_ratio,
            // Layout reports the zoomed view's points; the device file keeps the window's own.
            window: (self.window_height > 0.0).then(|| {
                let zoom = self.ui_zoom();
                (self.window_width * zoom, self.window_height * zoom)
            }),
            ui_zoom: self.ui_zoom(),
            recent_vaults: (!self.recent_vaults.is_empty()).then(|| self.recent_vaults.clone()),
        }
    }

    /// Called whenever a panel size or a pane ratio changes, so the device file follows.
    pub fn panels_changed(&mut self) {
        if let Some(saver) = &self.device_saver {
            saver.save(self.panels());
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_open = !self.sidebar_open;
        self.panels_changed();
    }

    pub fn open_sidebar(&mut self) {
        if !self.sidebar_open {
            self.sidebar_open = true;
            self.panels_changed();
        }
    }

    /// Applies a sidebar drag. Pulling it under `SIDEBAR_COLLAPSE_BELOW` collapses it; the
    /// width stays at its last size so the toggle restores it.
    pub fn drag_sidebar(&mut self, width: f32) {
        if width < theme::SIDEBAR_COLLAPSE_BELOW {
            self.collapse_sidebar();
        } else {
            self.set_sidebar_width(width.max(theme::SIDEBAR_MIN_WIDTH));
        }
    }

    /// Writes the pending device sizes now; quit calls it so a late change is kept.
    pub fn flush_device(&self) {
        if let Some(saver) = &self.device_saver {
            saver.flush(self.panels());
        }
    }

    pub fn collapse_sidebar(&mut self) {
        if self.sidebar_open {
            self.sidebar_open = false;
            self.dragging_splitter = None;
            self.hovered_splitter = None;
            self.panels_changed();
        }
    }

    /// Whether the divider named `key` is hovered or being dragged, so its rule stays lit.
    pub fn splitter_hot(&self, key: &str) -> bool {
        self.hovered_splitter.as_deref() == Some(key)
            || self.dragging_splitter.as_deref() == Some(key)
    }

    pub fn set_splitter_hover(&mut self, key: &str, hot: bool) {
        let next = hot.then(|| key.to_owned());
        if self.hovered_splitter != next {
            self.hovered_splitter = next;
        }
    }

    pub fn set_splitter_drag(&mut self, key: &str, dragging: bool) {
        let next = dragging.then(|| key.to_owned());
        if self.dragging_splitter != next {
            self.dragging_splitter = next;
        }
    }

    pub fn toggle_more(&mut self, pane: usize) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        self.tab_menu = None;
        self.more_menu = if self.more_menu == Some(pane) {
            None
        } else {
            Some(pane)
        };
    }

    pub fn close_more(&mut self) {
        self.more_menu = None;
    }

    pub fn toggle_tab_menu(&mut self, pane: usize) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        self.more_menu = None;
        self.tab_menu = if self.tab_menu == Some(pane) {
            None
        } else {
            Some(pane)
        };
    }

    pub fn close_tab_menu(&mut self) {
        self.tab_menu = None;
    }

    pub fn open_sync(&mut self, path: &str) -> Result<(), String> {
        if pdf::is_pdf(path) {
            let pane = self.active_pane;
            self.capture_scroll(pane);
            let index = self.panes[pane].active;
            let mut tx = Tx::default();
            self.open_pdf_tab(pane, index, path, None, OpenKind::Replace, &mut tx);
            return Ok(());
        }
        let pane = self.active_pane;
        let tab_index = self.panes[pane].active;
        self.capture_scroll(pane);
        self.next_request += 1;
        let request = self.next_request;
        let tab = &mut self.panes[pane].tabs[tab_index];
        tab.request = request;
        tab.pending = Some(PendingOpen {
            heading: None,
            line: None,
            push_history: true,
            history_step: None,
            restore_scroll: None,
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
        self.navigate(pane, path, None, kind, tx, None);
    }

    /// Navigate a standard Markdown destination by its exact normalized vault path, without the
    /// wiki-link stem and suffix resolver.
    pub fn open_exact_path(
        &mut self,
        pane: usize,
        path: &str,
        heading: Option<&str>,
        tx: &mut Tx,
        new_tab: bool,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        self.active_pane = pane;
        let kind = if new_tab {
            OpenKind::NewTab
        } else {
            OpenKind::Replace
        };
        if path.is_empty() {
            let Some(source) = self.pane_note(pane).map(|note| note.path.clone()) else {
                return;
            };
            self.navigate(pane, &source, heading, kind, tx, None);
        } else {
            self.navigate(pane, path, heading, kind, tx, None);
        }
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
        let kind = if new_tab {
            OpenKind::NewTab
        } else {
            OpenKind::Replace
        };
        if target.is_empty() {
            self.navigate(pane, &source, heading, kind, tx, None);
            return;
        }
        let Some(path) = self.resolve_link(&source, target) else {
            return;
        };
        self.navigate(pane, &path, heading, kind, tx, None);
    }

    /// Notes that link to `path`, for the status bar.
    pub fn backlink_count(&self, path: &str) -> usize {
        VaultPath::new(path).map_or(0, |path| self.index.backlink_count(&path))
    }

    /// The indexed source of a note, for transclusion.
    pub fn note_source(&self, path: &VaultPath) -> Option<String> {
        self.index.note(path).map(|note| note.source().to_owned())
    }

    pub fn resolve_link(&self, source: &str, target: &str) -> Option<String> {
        let source = VaultPath::new(source).ok()?;
        if let Some(path) = self.index.resolve(&source, target) {
            return Some(path.as_str().to_owned());
        }
        // The note index holds Markdown only: a link that names a PDF resolves from the vault
        // listing, by the same rule an embed uses. Without the extension the link still means a
        // note to create, as before.
        if !pdf::is_pdf(target) {
            return None;
        }
        let attachments = &self.settings.config.files.attachment_folder;
        self.embeds
            .resolve(source.as_str(), target, attachments, true)
            .filter(|path| pdf::is_pdf(path))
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

    /// Arms auto-sync debounce after a local note or vault write on disk.
    pub(crate) fn note_vault_written(&mut self) {
        if self.persist {
            self.sync_ui.note_local_change(self.last_clock);
        }
    }

    fn record_recent_vault(&mut self, root: &Path) -> bool {
        let resolved = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let entry = resolved.to_string_lossy().into_owned();
        if entry.is_empty() {
            return false;
        }
        let prev = self.recent_vaults.clone();
        self.recent_vaults.retain(|seen| {
            if seen == &entry {
                return false;
            }
            let seen_canon = std::fs::canonicalize(seen).ok();
            seen_canon.as_ref() != Some(&resolved)
        });
        self.recent_vaults.insert(0, entry);
        self.recent_vaults
            .truncate(vault_switcher::MAX_RECENT_VAULTS);
        self.recent_vaults != prev
    }

    /// Shows the vault switcher modal and remembers the prior focus key.
    pub fn open_vault_switcher(&mut self, tx: &mut Tx) {
        self.more_menu = None;
        self.tab_menu = None;
        self.vault_switcher.open = true;
        self.vault_switcher.selected = 0;
        self.vault_switcher.error = None;
        self.vault_switcher.path_input = rune::TextEdit::new("");
        self.vault_switcher.previous_focus = tx
            .focused()
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        tx.focus("vault-switcher:input", true);
    }

    /// Closes the vault switcher and returns focus to where it opened from.
    pub fn close_vault_switcher(&mut self, tx: &mut Tx) {
        if !self.vault_switcher.open {
            return;
        }
        self.vault_switcher.open = false;
        self.vault_switcher.error = None;
        let target = self
            .vault_switcher
            .previous_focus
            .take()
            .unwrap_or_else(|| pane_viewport(self.active_pane));
        tx.focus(target, true);
    }

    /// Switches the open workspace to another vault folder on disk after securing edits.
    pub fn switch_vault(&mut self, path: PathBuf, tx: &mut Tx) {
        if !path.is_dir() {
            self.vault_switcher.error = Some(i18n::t(crate::i18n::Msg::VaultNotFound).to_owned());
            return;
        }
        let blocked_before_flush = self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .find_map(|tab| {
                let unsaved = tab.editor.conflict
                    || (!self.persist && (tab.editor.dirty || tab.editor.in_flight != 0));
                unsaved.then(|| tab.editor.path.clone())
            });
        if let Some(unsaved_path) = blocked_before_flush {
            let message = i18n::fill(crate::i18n::Msg::UnsavedChangesKept, &unsaved_path);
            self.vault_switcher.error = Some(message.clone());
            self.notice = Some(message);
            return;
        }
        let lost = self.flush_tabs_blocking();
        if let Some(lost_path) = lost.first() {
            let message = i18n::fill(crate::i18n::Msg::VaultKeptForDraft, lost_path);
            self.vault_switcher.error = Some(message.clone());
            self.notice = Some(message);
            return;
        }
        if self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| tab.editor.conflict)
        {
            return;
        }
        self.vault_switcher.open = false;
        self.vault_switcher.error = None;
        self.more_menu = None;
        self.tab_menu = None;
        self.palette.close();
        self.find = find::Find::default();
        self.link_complete = link_complete::Completion::default();
        self.wikilinks = wikilinks::Links::default();
        self.props = properties::PropsUi::default();
        self.bookmarks = Default::default();
        self.template_picker = Default::default();
        self.trash_dialog = None;
        self.search = search::Search::default();
        self.close_study();
        self.study.calendar_open = false;
        self.study.planner = Default::default();
        self.ai_reset_for_vault();
        self.editor_ai_menu = None;
        self.right.reset_for_vault();

        self.record_recent_vault(&path);
        self.panels_changed();
        self.loading = true;
        self.error = None;
        self.notice = None;
        if self.sync {
            let loaded = vault::load_vault(&[path]);
            self.apply_vault(loaded);
            tx.focus(pane_viewport(self.active_pane), true);
        } else {
            self.loader.start_vault(vec![path]);
        }
    }

    /// Runs the close or navigation a deferred save was waiting for, once the tab is clean.
    pub(crate) fn finish_pending_action(&mut self, id: u64, tx: Option<&mut Tx>) {
        let clean = self.tab_with_id(id).is_some_and(|tab| {
            !tab.editor.dirty && !tab.editor.conflict && tab.editor.in_flight == 0
        });
        if !clean {
            return;
        }
        let Some(tab) = self.tab_with_id_mut(id) else {
            return;
        };
        let Some(action) = tab.editor.pending.take() else {
            return;
        };
        tab.editor.pending_deadline = None;
        let mut local = Tx::default();
        let tx = tx.unwrap_or(&mut local);
        // Positions move while a save runs; the action follows the tab's id, not an index.
        let Some((pane, index)) = self.tab_position(id) else {
            return;
        };
        match action {
            PendingAction::Close => self.close_tab_now(pane, index, tx),
            PendingAction::Navigate {
                path,
                heading,
                kind,
                restore_scroll,
                line,
            } => {
                // The tab must still be the one the navigation replaces.
                if self.panes[pane].active == index {
                    self.navigate_now(
                        pane,
                        &path,
                        heading.as_deref(),
                        kind,
                        tx,
                        restore_scroll,
                        line,
                    );
                }
            }
        }
    }

    /// The counter the palette's cache is keyed on: it moves when the index or the recent list
    /// changes, and every other result input (query, mode) is part of the key too.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn command(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.id == id)
    }

    /// Shows the palette on `mode` and computes its rows once.
    pub fn open_palette(&mut self, mode: Mode) {
        if mode == Mode::Commands {
            rightpanel::localize_flashcards_command(self);
        }
        self.palette.open(mode);
        self.refresh_palette();
    }

    /// Closes the palette from its own dismissal (Escape or a press on the backdrop), dropping a
    /// hotkey sequence the dismissal interrupted so its timeout cannot reopen the palette.
    pub fn dismiss_palette(&mut self) {
        self.palette.close();
        self.hotkeys.clear();
    }

    /// Recomputes the palette's rows when the query, mode or revision moved. Views, arrow keys
    /// and Return all read the same list; nothing indexes or reads the disk here.
    pub fn refresh_palette(&mut self) {
        let Some(mode) = self.palette.mode else {
            return;
        };
        let query = self.palette.query.text.clone();
        if self.palette.is_cached(mode, &query, self.revision) {
            return;
        }
        let entries = match mode {
            Mode::Switcher => self
                .quick_switch(&query, palette::SWITCHER_LIMIT)
                .into_iter()
                .map(Entry::Note)
                .collect(),
            Mode::Commands => commands::matches(self)
                .into_iter()
                .map(Entry::Command)
                .collect(),
        };
        self.palette.store(mode, query, self.revision, entries);
    }

    /// Sets the prompt text for a scene or a test, as typing would.
    pub fn set_palette_query(&mut self, text: &str) {
        self.palette.query = rune::TextEdit::new(text);
        self.palette.selected = 0;
        self.refresh_palette();
    }

    /// Switcher candidates: recent notes first for an empty query, then alphabetical; fuzzy
    /// matches from the loaded index otherwise. Nothing touches disk or reindexes on the UI
    /// thread.
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<QuickMatch> {
        if limit == 0 {
            return Vec::new();
        }
        if !query.trim().is_empty() {
            return self.index.quick_switch(query, limit);
        }
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for path in &self.recent {
            if entries.len() == limit {
                break;
            }
            let Ok(vault_path) = VaultPath::new(path) else {
                continue;
            };
            let Some(note) = self.index.note(&vault_path) else {
                continue;
            };
            seen.insert(note.path.as_str().to_owned());
            entries.push(QuickMatch {
                path: note.path.clone(),
                title: note.title.clone(),
                score: 0,
            });
        }
        for entry in self.index.quick_switch("", limit + self.recent.len()) {
            if entries.len() == limit {
                break;
            }
            if seen.contains(entry.path.as_str()) {
                continue;
            }
            entries.push(entry);
        }
        entries
    }

    /// Expands every folder above `path`, so its row shows in the explorer.
    pub fn reveal_ancestors(&mut self, path: &str) {
        self.expand_ancestors(path);
    }

    /// Records a note as just opened and invalidates the palette's recent-first list.
    fn note_opened(&mut self, path: &str) {
        self.recent.retain(|seen| seen != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(RECENT_NOTES);
        self.revision += 1;
        if self.palette.is_open() {
            self.refresh_palette();
        }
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
        let Some(entry) = tab.history.get(next).cloned() else {
            return;
        };
        self.active_pane = pane;
        self.navigate(
            pane,
            &entry.path,
            entry.heading.as_deref(),
            OpenKind::History(next),
            tx,
            Some(entry.scroll),
        );
        vim::focus_note(self, pane, tx);
    }

    /// Appends and activates an empty tab in the active pane, for headless scenes.
    pub fn add_empty_tab_for_scene(&mut self) {
        let id = self.allocate_tab_id();
        let tab = self.new_tab(id);
        let pane = &mut self.panes[self.active_pane];
        pane.tabs.push(tab);
        pane.active = pane.tabs.len() - 1;
    }

    pub fn new_empty_tab(&mut self, pane: usize, tx: &mut Tx) {
        if pane >= self.panes.len() {
            return;
        }
        self.capture_scroll(pane);
        let id = self.allocate_tab_id();
        self.active_pane = pane;
        self.more_menu = None;
        self.tab_menu = None;
        let tab = self.new_tab(id);
        self.panes[pane].tabs.push(tab);
        self.panes[pane].active = self.panes[pane].tabs.len() - 1;
        self.set_pane_scroll(pane, 0.0);
        let active = self.panes[pane].active;
        self.panes[pane].tabs[active].scroll = 0.0;
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
        self.reveal_active_tab(pane, tx);
    }

    pub fn activate_tab(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        self.select_tab(pane, index, tx);
        self.active_pane = pane;
        if self.settings.config.vim.enabled {
            vim::focus_note(self, pane, tx);
        }
        self.reveal_active_tab(pane, tx);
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
        self.select_tab(pane, index, tx);
        self.active_pane = pane;
        vim::focus_note(self, pane, tx);
        self.reveal_active_tab(pane, tx);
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
        let id = self.panes[pane].tabs[index].id;
        if !self.prepare_tab_change(id, PendingAction::Close, tx) {
            return;
        }
        self.close_tab_now(pane, index, tx);
    }

    fn close_tab_now(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if pane >= self.panes.len() || index >= self.panes[pane].tabs.len() {
            return;
        }
        self.more_menu = None;
        self.tab_menu = None;
        let was_active = self.panes[pane].active == index;
        if self.panes[pane].tabs.len() > 1 {
            self.panes[pane].tabs.remove(index);
            if self.panes[pane].active > index {
                self.panes[pane].active -= 1;
            } else if was_active || self.panes[pane].active >= self.panes[pane].tabs.len() {
                self.panes[pane].active = index.min(self.panes[pane].tabs.len() - 1);
            }
            if pane == self.active_pane {
                if was_active {
                    self.show_active_tab_view(pane, tx);
                }
                vim::focus_note(self, pane, tx);
                self.reveal_active_tab(pane, tx);
            }
            return;
        }
        if self.panes.len() > 1 {
            self.panes.remove(pane);
            if self.panes.len() == 1 {
                // A lone pane fills the row; its share from the split no longer applies.
                self.panes[0].weight = 1.0;
            }
            if self.active_pane > pane {
                self.active_pane -= 1;
            } else if self.active_pane == pane {
                self.active_pane = pane.min(self.panes.len() - 1);
            }
            let active = self.active_pane;
            vim::focus_note(self, active, tx);
            self.reveal_active_tab(active, tx);
            return;
        }
        let id = self.allocate_tab_id();
        let tab = self.new_tab(id);
        self.panes[pane].tabs.clear();
        self.panes[pane].tabs.push(tab);
        self.panes[pane].active = 0;
        self.set_pane_scroll(pane, 0.0);
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        tx.focus(pane_viewport(pane), true);
    }

    pub fn split_right(&mut self, pane: usize, tx: &mut Tx) {
        if pane >= self.panes.len() {
            return;
        }
        let path = self.panes[pane].active_tab().file_path().map(str::to_owned);
        self.split_pane(pane, path.as_deref(), tx);
    }

    fn split_pane(&mut self, pane: usize, path: Option<&str>, tx: &mut Tx) {
        let id = self.allocate_tab_id();
        let at = (pane + 1).min(self.panes.len());
        let mut created = Pane::new(self.new_tab(id));
        if self.panes.len() == 1 {
            self.panes[0].weight = self.split_ratio;
            created.weight = 1.0 - self.split_ratio;
        } else {
            created.weight = self.panes[pane].weight;
        }
        self.panes.insert(at, created);
        self.active_pane = at;
        self.more_menu = None;
        self.tab_menu = None;
        if let Some(path) = path {
            self.navigate(at, path, None, OpenKind::Replace, tx, None);
        } else {
            tx.scroll_to_instant(pane_viewport(at), 0.0, 0.0);
        }
        vim::focus_note(self, at, tx);
        self.reveal_active_tab(at, tx);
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

    /// Open a search match: the note takes the active tab and lands on `line`, if it has one.
    pub fn open_search_match(&mut self, path: &str, target: Option<LineTarget>, tx: &mut Tx) {
        let pane = self.active_pane;
        self.navigate_line(pane, path, None, OpenKind::Replace, tx, None, target);
    }

    /// Scroll `pane` to the deepest reading-view element that shows source `line`, unfolding
    /// the callouts around it first.
    fn reveal_line(&mut self, pane: usize, line: usize, tx: &mut Tx) -> bool {
        let Some(offset) = self
            .pane_note(pane)
            .and_then(|note| reading::Lines::new(&note.source).start(line))
        else {
            return false;
        };
        self.unfold_at(pane, offset);
        let Some(note) = self.pane_note(pane) else {
            return false;
        };
        let lines = reading::Lines::new(&note.source);
        if lines.start(line).is_some_and(|start| {
            note.document
                .frontmatter
                .as_ref()
                .is_some_and(|span| span.contains(&start))
        }) {
            tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
            return true;
        }
        let Some(key) =
            reading::source_key_at(pane, self, &note.path, &lines, &note.document, line)
        else {
            return false;
        };
        tx.scroll_into_view_in(pane_viewport(pane), key);
        true
    }

    /// Bring a located line into view in the way the pane's mode shows it: the reading view
    /// scrolls to the block, live preview puts the caret there (set at load) and focuses the
    /// editor so the field scrolls to it.
    fn show_line(&mut self, pane: usize, line: usize, tx: &mut Tx) {
        let live = self
            .panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .is_some_and(|tab| tab.editor.mode.is_editable());
        if live {
            tx.focus(pane_key(pane, "editor"), true);
        } else {
            self.reveal_line(pane, line, tx);
        }
    }

    /// Land the active tab of `pane`, whose note is open, on `target`.
    fn land_on(&mut self, pane: usize, target: &LineTarget, tx: &mut Tx) {
        // Unsaved edits live in the editor, so the live buffer is what the line numbers refer to.
        let source = self
            .panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
            .and_then(|tab| match &tab.note {
                Some(note) if tab.editor.path == note.path => Some(tab.editor.source()),
                Some(note) => Some(note.source.clone()),
                None => None,
            });
        let found = source.and_then(|source| locate(&source, target));
        match found {
            Some(landing) => {
                let active = self.panes[pane].active;
                if let Some(tab) = self.panes[pane].tabs.get_mut(active) {
                    tab.editor.select_source_range(landing.range);
                }
                self.show_line(pane, landing.line, tx);
            }
            None => self.match_gone(pane, tx),
        }
    }

    fn match_gone(&mut self, pane: usize, tx: &mut Tx) {
        let title = self
            .pane_note(pane)
            .map(|note| vault::note_title(&note.path))
            .unwrap_or_default();
        self.notice = Some(crate::i18n::fill(crate::i18n::Msg::SearchMatchGone, &title));
        tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
    }

    fn navigate(
        &mut self,
        pane: usize,
        path: &str,
        heading: Option<&str>,
        kind: OpenKind,
        tx: &mut Tx,
        restore_scroll: Option<f32>,
    ) {
        self.navigate_line(pane, path, heading, kind, tx, restore_scroll, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn navigate_line(
        &mut self,
        pane: usize,
        path: &str,
        heading: Option<&str>,
        kind: OpenKind,
        tx: &mut Tx,
        restore_scroll: Option<f32>,
        line: Option<LineTarget>,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        if kind != OpenKind::NewTab {
            let id = self.panes[pane].tabs[self.panes[pane].active].id;
            let action = PendingAction::Navigate {
                path: path.to_owned(),
                heading: heading.map(str::to_owned),
                kind,
                restore_scroll,
                line: line.clone(),
            };
            if !self.prepare_tab_change(id, action, tx) {
                return;
            }
        }
        self.navigate_now(pane, path, heading, kind, tx, restore_scroll, line);
    }

    #[allow(clippy::too_many_arguments)]
    fn navigate_now(
        &mut self,
        pane: usize,
        path: &str,
        heading: Option<&str>,
        kind: OpenKind,
        tx: &mut Tx,
        restore_scroll: Option<f32>,
        line: Option<LineTarget>,
    ) {
        if pane >= self.panes.len() {
            return;
        }
        self.capture_scroll(pane);
        self.active_pane = pane;
        self.more_menu = None;
        self.tab_menu = None;
        let tab_index = match kind {
            OpenKind::NewTab => {
                let id = self.allocate_tab_id();
                let tab = self.new_tab(id);
                self.panes[pane].tabs.push(tab);
                self.panes[pane].active = self.panes[pane].tabs.len() - 1;
                self.set_pane_scroll(pane, 0.0);
                self.panes[pane].active
            }
            _ => self.panes[pane].active,
        };
        self.panes[pane].tabs[tab_index].graph = false;
        if pdf::is_pdf(path) {
            self.open_pdf_tab(pane, tab_index, path, heading, kind, tx);
            return;
        }
        self.next_request += 1;
        let request = self.next_request;
        {
            let tab = &mut self.panes[pane].tabs[tab_index];
            tab.request = request;
            tab.pending = None;
        }
        let same_note = !matches!(kind, OpenKind::NewTab)
            && self.panes[pane].tabs[tab_index]
                .note
                .as_ref()
                .is_some_and(|note| note.path == path);
        if same_note {
            if let OpenKind::History(step) = kind {
                let len = self.panes[pane].tabs[tab_index].history.len();
                if len > 0 {
                    self.panes[pane].tabs[tab_index].history_index = step.min(len - 1);
                }
            }
            if let Some(target) = &line {
                self.land_on(pane, target, tx);
            } else if let Some(heading) = heading {
                if !self.reveal_heading(pane, heading, tx) {
                    self.heading_not_found(pane, heading, tx);
                }
            } else if let Some(scroll) = restore_scroll {
                tx.scroll_to_instant(pane_viewport(pane), 0.0, scroll);
            }
            if matches!(kind, OpenKind::NewTab) {
                vim::focus_note(self, pane, tx);
            }
            return;
        }
        let history_step = match kind {
            OpenKind::History(step) => Some(step),
            _ => None,
        };
        self.panes[pane].tabs[tab_index].pending = Some(PendingOpen {
            heading: heading.map(str::to_owned),
            line,
            push_history: !matches!(kind, OpenKind::History(_)),
            history_step,
            restore_scroll,
        });
        if self.sync {
            let result = vault::load_note(&self.root, path);
            let _ = self.apply_note_result(pane, tab_index, result, Some(tx));
        } else {
            self.loader
                .start_note(self.root.clone(), request, path.to_owned());
        }
        if matches!(kind, OpenKind::NewTab) {
            vim::focus_note(self, pane, tx);
            self.reveal_active_tab(pane, tx);
        }
    }

    fn apply_note_result(
        &mut self,
        mut pane: usize,
        mut tab_index: usize,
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
        let old_path = self.panes[pane].tabs[tab_index]
            .note
            .as_ref()
            .map(|note| note.path.clone());
        if old_path.as_deref() != Some(path.as_str()) {
            // The note that is being replaced must be on disk before its editor is dropped. A
            // conflict keeps the old note open so the buffer stays visible. Only this tab is
            // flushed: other tabs keep their queued closes and navigations.
            let id = self.panes[pane].tabs[tab_index].id;
            self.flush_ids_blocking(&[id]);
            // The flush must not move tabs, but the indices are re-read by id all the same.
            let Some((now_pane, now_index)) = self.tab_position(id) else {
                return Err("the tab was closed".to_owned());
            };
            (pane, tab_index) = (now_pane, now_index);
            let unresolved = self.panes[pane].tabs[tab_index].editor.dirty
                || self.panes[pane].tabs[tab_index].editor.conflict;
            if unresolved {
                let old = old_path.clone().unwrap_or_default();
                let notice = crate::i18n::fill(crate::i18n::Msg::UnsavedChangesKept, &old);
                self.panes[pane].tabs[tab_index].pending = None;
                self.notice = Some(notice);
                return Err("the open note has unsaved changes".to_owned());
            }
        }
        let tab_active = self.panes[pane].active == tab_index;
        let pending = self.panes[pane].tabs[tab_index].pending.take();
        let (push_history, history_step, heading, restore_scroll, target) =
            pending.map_or((true, None, None, None, None), |pending| {
                (
                    pending.push_history,
                    pending.history_step,
                    pending.heading,
                    pending.restore_scroll,
                    pending.line,
                )
            });
        let load_request = self.panes[pane].tabs[tab_index].request;
        // The search that listed this note may predate the file on disk: take the loaded text
        // into the index so the listed matches are asked again.
        if let Ok(vault_path) = VaultPath::new(&path)
            && self
                .index
                .note(&vault_path)
                .is_some_and(|indexed| indexed.source() != note.source)
        {
            self.disk_epoch += 1;
            if load_request != 0 && load_request <= self.refresh_load_watermark {
                self.edit_index(vault::IndexEdit::Refresh(vault_path));
            } else {
                self.index_upsert(vault_path, &note.source);
            }
        }
        let landing = target.as_ref().map(|target| locate(&note.source, target));
        let tab = &mut self.panes[pane].tabs[tab_index];
        tab.note = Some(note);
        // The tab draws the note it just loaded, not the PDF it may have shown before.
        tab.pdf = None;
        tab.request = 0;
        tab.scroll = restore_scroll.unwrap_or(0.0);
        if let Some(step) = history_step {
            if !tab.history.is_empty() {
                tab.history_index = step.min(tab.history.len() - 1);
            }
        } else if push_history {
            let entry = HistoryEntry {
                path: path.clone(),
                heading: heading.clone(),
                scroll: 0.0,
            };
            if tab.history.is_empty() {
                tab.history.push(entry);
                tab.history_index = 0;
            } else if tab
                .history
                .get(tab.history_index)
                .map(|entry| entry.path.as_str())
                != Some(path.as_str())
            {
                tab.history.truncate(tab.history_index + 1);
                tab.history.push(entry);
                tab.history_index = tab.history.len() - 1;
            }
        } else if tab.history.is_empty() {
            tab.history.push(HistoryEntry {
                path: path.clone(),
                heading: heading.clone(),
                scroll: 0.0,
            });
            tab.history_index = 0;
        }
        self.note_opened(&path);
        let view = PendingView {
            heading,
            line: landing
                .as_ref()
                .and_then(|landing| landing.as_ref().map(|l| l.line)),
            scroll: restore_scroll,
            reset: old_path.as_deref() != Some(path.as_str()) && restore_scroll.is_none(),
        };
        self.error = None;
        self.notice = None;
        self.loading = false;
        self.sync_editors();
        match landing {
            Some(Some(landing)) => {
                self.panes[pane].tabs[tab_index]
                    .editor
                    .select_source_range(landing.range);
            }
            Some(None) => {
                let title = vault::note_title(&path);
                self.notice = Some(crate::i18n::fill(crate::i18n::Msg::SearchMatchGone, &title));
            }
            None => {}
        }
        if tab_active {
            self.expand_ancestors(&path);
            if let Some(tx) = tx {
                self.apply_view(pane, view, tx);
            }
        } else {
            self.panes[pane].tabs[tab_index].pending_view = Some(view);
        }
        Ok(())
    }

    fn capture_scroll(&mut self, pane: usize) {
        if pane >= self.panes.len() {
            return;
        }
        let scroll = *self.panes[pane].scroll_live.lock().unwrap();
        let active = self.panes[pane].active;
        if let Some(tab) = self.panes[pane].tabs.get_mut(active) {
            tab.scroll = scroll;
            // A PDF tab's page travels in the history entry's fragment, so Back returns to it.
            let page = tab.pdf.as_ref().map(|doc| format!("page={}", doc.page));
            if let Some(entry) = tab.history.get_mut(tab.history_index) {
                entry.scroll = scroll;
                if let Some(page) = page {
                    entry.heading = Some(page);
                }
            }
        }
    }

    fn set_pane_scroll(&mut self, pane: usize, scroll: f32) {
        if let Some(pane) = self.panes.get_mut(pane) {
            *pane.scroll_live.lock().unwrap() = scroll;
        }
    }

    fn apply_view(&mut self, pane: usize, view: PendingView, tx: &mut Tx) {
        if let Some(line) = view.line {
            self.show_line(pane, line, tx);
            return;
        }
        if let Some(heading) = view.heading {
            if self.reveal_heading(pane, &heading, tx) {
                return;
            }
            self.heading_not_found(pane, &heading, tx);
            return;
        }
        if let Some(scroll) = view.scroll {
            tx.scroll_to_instant(pane_viewport(pane), 0.0, scroll);
        } else if view.reset {
            tx.scroll_to_instant(pane_viewport(pane), 0.0, 0.0);
        }
    }

    fn select_tab(&mut self, pane: usize, index: usize, tx: &mut Tx) {
        if pane >= self.panes.len() || index >= self.panes[pane].tabs.len() {
            return;
        }
        self.capture_scroll(pane);
        self.panes[pane].active = index;
        self.more_menu = None;
        self.tab_menu = None;
        self.show_active_tab_view(pane, tx);
    }

    fn show_active_tab_view(&mut self, pane: usize, tx: &mut Tx) {
        if pane >= self.panes.len() {
            return;
        }
        let active = self.panes[pane].active;
        let (scroll, pending) = {
            let tab = &mut self.panes[pane].tabs[active];
            (tab.scroll, tab.pending_view.take())
        };
        self.set_pane_scroll(pane, scroll);
        if let Some(view) = pending {
            self.apply_view(pane, view, tx);
        } else {
            tx.scroll_to_instant(pane_viewport(pane), 0.0, scroll);
        }
    }

    fn set_tab_list_width(&mut self, pane: usize, width: f32, tx: &mut Tx) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return;
        };
        if (pane_state.tab_list_width - width).abs() < 0.5 {
            return;
        }
        pane_state.tab_list_width = width;
        self.reveal_active_tab(pane, tx);
    }

    fn reveal_active_tab(&mut self, pane: usize, tx: &mut Tx) {
        // The tab strip key is stable per pane; the active tab may be off-screen after many tabs.
        if pane >= self.panes.len() {
            return;
        }
        let active = self.panes[pane].active;
        let Some(tab) = self.panes[pane].tabs.get(active) else {
            return;
        };
        // The frame, not the label: it holds the close button too, which must not be clipped.
        tx.scroll_into_view_in(
            format!("pane:{pane}:tab-list"),
            format!("pane:{pane}:tab-frame:{}", tab.id),
        );
    }

    /// Bring the heading `fragment` names into view: the reading view unfolds the callouts
    /// around it and scrolls to its key, live preview puts the caret on it and focuses the editor.
    pub(crate) fn reveal_heading(&mut self, pane: usize, fragment: &str, tx: &mut Tx) -> bool {
        let Some(tab) = self
            .panes
            .get(pane)
            .and_then(|pane| pane.tabs.get(pane.active))
        else {
            return false;
        };
        let Some(note) = tab.note.as_ref() else {
            return false;
        };
        let live = tab.editor.mode.is_editable() && tab.editor.path == note.path;
        // Unsaved edits move headings, so live preview reads the buffer it shows.
        let edited = (live && tab.editor.dirty).then(|| core_markdown::parse(&tab.editor.source()));
        let document = edited.as_ref().unwrap_or(&note.document);
        let Some((id, start)) = find_heading(document, fragment) else {
            return false;
        };
        if live {
            let active = self.panes[pane].active;
            self.panes[pane].tabs[active]
                .editor
                .reveal_source_offset(start);
            tx.focus(pane_key(pane, "editor"), true);
        } else {
            self.unfold_at(pane, start);
            tx.scroll_into_view_in(pane_viewport(pane), format!("pane:{pane}:heading-{id}"));
        }
        true
    }

    /// Unfold every folded callout in `pane`'s note that holds source byte `offset`, so what
    /// sits inside it is drawn and can be scrolled to.
    fn unfold_at(&mut self, pane: usize, offset: usize) {
        let Some(note) = self.pane_note(pane) else {
            return;
        };
        let mut keys = Vec::new();
        folded_callouts_at(
            &self.toggled_callouts,
            &note.path,
            &note.document.blocks,
            offset,
            &mut keys,
        );
        for key in keys {
            self.toggle_callout(key);
        }
    }

    fn expand_ancestors(&mut self, path: &str) {
        for folder in vault::ancestors(path) {
            self.expanded.insert(folder);
        }
    }

    fn apply_vault(&mut self, loaded: Result<vault::LoadedVault, String>) {
        match loaded {
            Ok(vault) => {
                // A vault reload replaces every tab, so its drafts go to disk first. A draft that
                // is neither saved nor kept keeps the current vault and its tabs open.
                let lost = self.flush_tabs_blocking();
                if let Some(path) = lost.first() {
                    self.notice =
                        Some(crate::i18n::fill(crate::i18n::Msg::VaultKeptForDraft, path));
                    self.loading = false;
                    return;
                }
                self.clear_pending_index_edits();
                self.root = vault.root;
                // Tests never write into the real per-user state directory.
                self.draft_dirs = if cfg!(test) {
                    vec![save::DraftDir::new(&self.root, ".app/local/drafts")]
                } else {
                    save::default_draft_dirs(&self.root)
                };
                self.indexed_saves.clear();
                self.embeds.adopt(&self.root, &vault.tree);
                self.pdf.adopt(&self.root);
                self.replace_explorer_tree(vault.tree, vault.tree_index);
                self.install_snapshot(vault.index);
                self.graph.seed(self.index_revision, vault.graph, true);
                self.expanded.clear();
                self.toggled_callouts.clear();
                self.notice = vault
                    .legacy_trash
                    .then(|| crate::i18n::t(crate::i18n::Msg::LegacyTrashKept).to_owned());
                self.loading = false;
                self.start_notes(vault.listed);
                self.error = vault.note_error;
                self.recent.clear();
                let id = self.allocate_tab_id();
                let mut tab = Tab::empty(id);
                if let Some(note) = vault.note {
                    let path = note.path.clone();
                    tab.note = Some(note);
                    tab.history.push(HistoryEntry {
                        path: path.clone(),
                        heading: None,
                        scroll: 0.0,
                    });
                    self.recent.push(path);
                }
                self.panes = vec![Pane::new(tab)];
                self.active_pane = 0;
                self.more_menu = None;
                let settings_root = self.persist.then(|| self.root.clone());
                self.settings.adopt(vault.settings, settings_root);
                self.panes[0].tabs[0].editor.mode = self.default_view();
                self.record_recent_vault(&self.root.clone());
                self.sync_ui.attach(self.root.clone(), self.persist);
                if let Some(effect) = self.ai.attach(self.persist) {
                    self.ai_dispatch(effect);
                }
                self.hotkeys
                    .set_bindings(self.settings.config.hotkeys.clone());
                self.revision += 1;
                self.sync_editors();
                if let Some(path) = self.active_path().map(str::to_owned) {
                    self.expand_ancestors(&path);
                }
                if self.palette.is_open() {
                    self.refresh_palette();
                }
            }
            Err(error) => {
                self.error = Some(error);
                self.loading = false;
            }
        }
    }

    /// Starts rebuilding the tree and index after a sync that changed local files.
    pub(crate) fn refresh_after_sync(&mut self) {
        let open: Vec<String> = self
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .filter_map(|tab| tab.note.as_ref().map(|note| note.path.clone()))
            .collect();
        if self.sync {
            let refreshed = vault::refresh_vault(&self.root, &open);
            self.apply_vault_refresh(refreshed);
        } else {
            self.loader.start_refresh(self.root.clone(), open);
        }
    }

    /// Installs a refreshed tree and index. A clean tab whose file changed reloads; a tab with
    /// unsaved edits keeps its buffer and a notice, and its next save reports the conflict.
    fn apply_vault_refresh(&mut self, refreshed: Result<vault::LoadedRefresh, String>) {
        let refreshed = match refreshed {
            Ok(refreshed) => refreshed,
            Err(error) => {
                self.notice = Some(error);
                return;
            }
        };
        self.embeds.adopt(&self.root, &refreshed.tree);
        self.replace_explorer_tree(refreshed.tree, refreshed.tree_index);
        self.install_snapshot(Arc::clone(&refreshed.index));
        // The worker takes the same index, so a command after the sync plans against the files
        // the refresh just read instead of its older copy.
        self.notes.adopt(refreshed.index, refreshed.listed);
        self.graph.seed(self.index_revision, refreshed.graph, false);
        let mut kept = Vec::new();
        for pane in &mut self.panes {
            for tab in &mut pane.tabs {
                let Some(path) = tab.note.as_ref().map(|note| note.path.clone()) else {
                    continue;
                };
                let Some(note) = refreshed.notes.iter().find(|note| note.path == path) else {
                    continue;
                };
                if note.source == tab.editor.saved {
                    continue;
                }
                let editing = tab.editor.dirty || tab.editor.conflict || tab.editor.in_flight > 0;
                if editing {
                    kept.push(path);
                } else {
                    tab.editor.load(note);
                    tab.note = Some(LoadedNote {
                        path: note.path.clone(),
                        source: note.source.clone(),
                        document: core_markdown::parse(&note.source),
                    });
                }
            }
        }
        if let Some(path) = kept.first() {
            self.notice = Some(crate::i18n::fill(
                crate::i18n::Msg::UnsavedChangesKept,
                path,
            ));
        }
        self.revision += 1;
        if self.palette.is_open() {
            self.refresh_palette();
        }
    }

    /// Install an owned index revision, for tests and callers that built one.
    #[cfg(test)]
    pub(crate) fn install_index(&mut self, index: Index) {
        self.install_snapshot(Arc::new(index));
    }

    /// Install an index revision and re-run the search pane against it. A snapshot keeps its
    /// shared note records, so installing one never copies the vault's text.
    pub(crate) fn install_snapshot(&mut self, index: Arc<Index>) {
        self.disk_epoch += 1;
        self.index = index;
        self.index_epoch += 1;
        self.index_revision += 1;
        self.refresh_save_watermark = self.next_save_request;
        self.refresh_load_watermark = self.next_request;
        self.reconcile_pending_index_edits();
        search::index_changed(self);
    }

    fn apply_message(&mut self, message: LoadMessage, tx: &mut Tx) -> bool {
        match message {
            LoadMessage::Vault(loaded) => {
                self.apply_vault(*loaded);
                true
            }
            LoadMessage::Refresh(refreshed) => {
                self.apply_vault_refresh(*refreshed);
                true
            }
            LoadMessage::Device(settings) => {
                self.apply_device(*settings);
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
            LoadMessage::Search {
                generation,
                revision,
                result,
            } => search::apply_results(self, generation, revision, result, tx),
            LoadMessage::Index { epoch, index } => self.apply_index_update(epoch, *index),
            LoadMessage::Mentions { generation, hits } => {
                self.right.apply_mentions(generation, hits)
            }
        }
    }

    /// Whether loads run on the UI thread (headless snapshots and tests), so derived work such
    /// as the graph layout may settle inline.
    pub fn sync_loads(&self) -> bool {
        self.sync
    }

    /// An empty tab that shows notes in the view the vault's settings choose for new tabs.
    pub(crate) fn new_tab(&self, id: u64) -> Tab {
        let mut tab = Tab::empty(id);
        tab.editor.mode = self.default_view();
        tab
    }

    /// The view `[editor] view_mode` asks for.
    fn default_view(&self) -> editor_view::Mode {
        match self.settings.config.editor.view_mode {
            core_config::ViewMode::Reading => editor_view::Mode::Reading,
            core_config::ViewMode::Live => editor_view::Mode::Live,
            core_config::ViewMode::Source => editor_view::Mode::Source,
        }
    }

    pub(crate) fn allocate_tab_id(&mut self) -> u64 {
        self.next_tab_id += 1;
        self.next_tab_id
    }
}

/// The anchor id and source offset of the heading `fragment` names, by id or by text.
fn find_heading(document: &core_markdown::Document, fragment: &str) -> Option<(String, usize)> {
    // An exact id wins over a heading whose text happens to read like another one's id.
    let headings = core_markdown::heading_blocks(document);
    headings
        .iter()
        .find(|(heading, _)| heading.id.eq_ignore_ascii_case(fragment))
        .or_else(|| {
            headings
                .iter()
                .find(|(heading, _)| heading.text().eq_ignore_ascii_case(fragment))
        })
        .map(|(heading, start)| (heading.id.clone(), *start))
}

/// The fold keys of callouts in `blocks` that hold `offset` and draw folded now, outermost
/// first. Keys match the reading view's `{path}:{start}`.
fn folded_callouts_at(
    toggled: &HashSet<String>,
    path: &str,
    blocks: &[core_markdown::Block],
    offset: usize,
    keys: &mut Vec<String>,
) {
    use core_markdown::BlockKind;
    let Some(block) = blocks
        .iter()
        .find(|block| block.span.start <= offset && offset < block.span.end)
    else {
        return;
    };
    match &block.kind {
        BlockKind::Callout(callout) => {
            let key = format!("{path}:{}", block.span.start);
            if callout.folded.unwrap_or(false) ^ toggled.contains(&key) {
                keys.push(key);
            }
            folded_callouts_at(toggled, path, &callout.blocks, offset, keys);
        }
        BlockKind::Quote(inner) => folded_callouts_at(toggled, path, inner, offset, keys),
        BlockKind::FootnoteDefinition(footnote) => {
            folded_callouts_at(toggled, path, &footnote.blocks, offset, keys);
        }
        BlockKind::List(list) => {
            for item in &list.items {
                folded_callouts_at(toggled, path, &item.blocks, offset, keys);
            }
        }
        _ => {}
    }
}

pub fn pane_viewport(pane: usize) -> String {
    format!("pane:{pane}:note-viewport")
}

pub fn pane_key(pane: usize, suffix: &str) -> String {
    format!("pane:{pane}:{suffix}")
}

fn vault_candidates() -> Vec<PathBuf> {
    if let Some(argument) = rune::extra_args().iter().find(|arg| !arg.starts_with('-')) {
        return vec![PathBuf::from(argument)];
    }
    if !rune::is_headless()
        && let Some(path) = device::default_path()
    {
        let recent: Vec<PathBuf> = device::read(&path)
            .recent_vaults
            .into_iter()
            .map(PathBuf::from)
            .filter(|dir| dir.is_dir())
            .collect();
        if !recent.is_empty() {
            return recent;
        }
    }
    if cfg!(debug_assertions) && rune::is_headless() {
        return vec![
            PathBuf::from("fixtures/sample-vault"),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault"),
        ];
    }
    Vec::new()
}

fn init() -> State {
    let mut state = State::open(vault_candidates(), rune::is_headless());
    // Headless runs keep the default sizes, so a snapshot never depends on the machine
    // that rendered it; `attach_device` also refuses to run headless.
    state.attach_device(device::default_path());
    // The window opens at the size it will draw at, so the first frame lays out for it
    // instead of the 1500-point default: a capture's `--size`, or on native the size
    // the window closed at. Rune reports the real size on the first layout, which
    // corrects a window the system resized one frame later.
    let saved = headless_size().or_else(|| {
        (!rune::is_headless())
            .then(|| device::default_path().and_then(|path| device::window_size(&path)))
            .flatten()
    });
    if let Some((width, height)) = saved {
        state.set_window_size(width, height);
    }
    state
}

/// The size a headless run renders at, from Rune's `--size WxH` flag. A capture lays out for the
/// size it will draw at, so its first frame is not a 1500-point guess that overflows the image.
fn headless_size() -> Option<(f32, f32)> {
    let args: Vec<String> = std::env::args().collect();
    let value = args
        .iter()
        .position(|arg| arg == "--size")
        .and_then(|at| args.get(at + 1).map(String::as_str))
        .or_else(|| args.iter().find_map(|arg| arg.strip_prefix("--size=")))?;
    let (width, height) = value.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// Width and offset of the shared keyboard focus ring.
const FOCUS_RING_WIDTH: f32 = 1.5;
const FOCUS_RING_OFFSET: f32 = 1.0;

fn view(state: &State, cx: &mut Cx<State>) -> El {
    i18n::set(state.settings.config.general.language);
    let theme = state.theme(cx.system_dark());
    // One neutral ring for every control that has no focus style of its own; fields, menu rows
    // and controls with `focus_fill` or `focus_border` keep theirs.
    cx.focus_ring(
        FOCUS_RING_WIDTH,
        FOCUS_RING_OFFSET,
        theme.focus_ring_color(),
    );
    cx.help_look(theme.help_look());
    // Every pressable surface points: an element's own cursor (splitter resize, graph grab,
    // picker crosshair, text fields) still wins over this default.
    cx.press_cursor(Cursor::Pointer);
    let mut shell = row()
        .key("shell")
        .w_full()
        .h_full()
        .fill(theme.bg_primary)
        .on_layout(|state: &mut State, [_, _, width, height]| {
            state.set_window_size(width, height);
        });
    if state.sidebar_open && !state.zen.active {
        shell = shell
            .child(ribbon::view(&theme, state))
            .child(sidebar::view(&theme, state))
            .child(splitter::vertical(
                &theme,
                state,
                splitter::Splitter {
                    key: "sidebar-divider".to_owned(),
                    label: "Resize sidebar".to_owned(),
                    value: state.sidebar_visible_width(),
                    min: theme::SIDEBAR_MIN_WIDTH,
                    floor: 0.0,
                    max: state.sidebar_max_width(),
                    default: theme::SIDEBAR_WIDTH,
                    step: theme::RESIZE_STEP,
                },
                |state: &mut State, width| state.drag_sidebar(width),
            ));
    } else if !state.zen.active {
        shell = shell.child(ribbon::view(&theme, state));
    }
    shell = shell.child(workspace::view(&theme, state));
    if state.right.open && !state.zen.active {
        shell = shell
            .child(rightpanel::divider(&theme, state))
            .child(rightpanel::view(&theme, state));
    }
    if state.zen.active {
        shell = shell.child(zen::exit_pill(&theme));
    }
    if state.palette.is_open() {
        shell = shell.child(palette::view(&theme, state));
    }
    if let Some(layer) = wikilinks::overlay(&theme, state) {
        shell = shell.child(layer);
    }
    if let Some(layer) = link_complete::overlay(&theme, state, |key| cx.caret(key)) {
        shell = shell.child(layer);
    }
    // The inline AI bar floats over the note's pane, outside its scroll viewport, so a long
    // note never scrolls it away or clips it.
    if let Some(layer) = ai::inline::overlay(&theme, state) {
        shell = shell.child(layer);
    }
    if state.sync_ui.open {
        shell = shell.child(sync::view::view(&theme, state));
    }
    let mut root = col().key("app").w_full().h_full().fill(theme.bg_primary);
    root = root.child(shell);
    if let Some(pill) = statusbar::ai_busy_pill(&theme, state) {
        root = root.child(pill);
    }
    if state.study.is_open() {
        root = root.child(study::view(&theme, state));
    }
    if let Some(bar) = study::unsaved_bar(&theme, state) {
        root = root.child(bar);
    }
    if state.settings.open {
        root = root.child(settings::view(&theme, state, cx.system_dark()));
    }
    if let Some(layer) = notes_ops::view(&theme, state) {
        root = root.child(layer);
    }
    if let Some(menu) = editor_view::ai_menu(&theme, state) {
        root = root.child(menu);
    }
    if let Some(layer) = templates::view(&theme, state) {
        root = root.child(layer);
    }
    if let Some(layer) = trash_ui::view(&theme, state) {
        root = root.child(layer);
    }
    if let Some(layer) = help::view(&theme, state) {
        root = root.child(layer);
    }
    if let Some(layer) = embeds::lightbox_overlay(&theme, state) {
        root = root.child(layer);
    }
    if state.vault_switcher.open {
        root = root.child(vault_switcher::view(&theme, state));
    }
    if let Some(indicator) = zoom::indicator(&theme, state) {
        root = root.child(indicator);
    }
    // The whole view zooms as a browser page does: layout, text, icons and hit-testing together.
    cx.zoom(state.ui_zoom());
    motion::root_with(
        zoom::with_input(root),
        state.settings.config.appearance.motion,
    )
}

/// The registry the palette lists and hotkeys dispatch to: every feature module's commands plus
/// the shell's own. A new lane adds its `commands()` here.
fn command_registry() -> Vec<Command> {
    // Notes come first: creating, renaming, trashing and the daily note are the file actions the
    // palette is opened for most often.
    let mut commands = notes_ops::commands();
    commands.extend(palette::commands());
    commands.extend(sidebar::commands());
    commands.extend(bookmarks::commands());
    commands.extend(templates::commands());
    commands.extend(trash_ui::commands());
    commands.extend(editor_view::commands());
    commands.extend(find::commands());
    commands.extend(search::commands());
    commands.extend(statusbar::commands());
    commands.extend(study::commands());
    commands.extend(properties::commands());
    commands.extend(commands::shell_commands());
    commands.extend(sync::commands());
    commands.extend(ai::shell::commands());
    commands.extend(graph::commands());
    commands.extend(rightpanel::commands());
    commands.extend(zen::commands());
    commands.extend(help::commands());
    commands.extend(vault_switcher::commands());
    commands.extend(zoom::commands());
    commands.extend(vim::commands());
    commands
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.template_picker.is_open() || state.trash_dialog.is_some() {
        return false;
    }
    if state.vault_switcher.open {
        if event.key == Key::Escape {
            state.close_vault_switcher(tx);
            return true;
        }
        return false;
    }
    if state.image_lightbox.is_some() {
        if event.key == Key::Escape {
            state.close_image_lightbox();
            tx.focus(pane_viewport(state.active_pane), true);
            return true;
        }
        return false;
    }
    // The reference is a modal: Escape dismisses it and every other key belongs to it, so no
    // shell shortcut fires behind it.
    if state.help_open {
        if event.key == Key::Escape {
            state.close_help();
            tx.focus(pane_viewport(state.active_pane), true);
            return true;
        }
        return false;
    }
    if wikilinks::on_key(state, event, tx) {
        return true;
    }
    // Escape clears a started hotkey sequence before it reaches the shell, unless a modal is
    // open: then the modal dismisses and clears the sequence itself.
    if event.key == Key::Escape && !state.palette.is_open() && state.hotkeys.clear() {
        return true;
    }
    // The settings modal owns the keyboard while it is open: Rune traps focus in it, its menus
    // handle Escape, and the shell's shortcuts stay out of the way.
    if state.settings.open || state.sync_ui.open {
        return false;
    }
    if state.notes.dialog_open() {
        return false;
    }
    if event.key == Key::Escape && state.close_note_menu() {
        return true;
    }
    if event.key == Key::Escape && state.close_editor_ai_menu() {
        tx.focus(pane_key(state.active_pane, "editor"), true);
        return true;
    }
    // Escape from the editor under the inline AI bar closes the bar; inside the bar its own
    // handler runs first.
    if event.key == Key::Escape
        && event.mods == Mods::default()
        && state.ai.ui.inline.open
        && !state.palette.is_open()
        && !state.study.is_open()
    {
        state.ai_inline_dismiss(tx);
        return true;
    }
    if study::on_key(state, event, tx) {
        return true;
    }
    if event.key == Key::Escape && (state.more_menu.is_some() || state.tab_menu.is_some()) {
        tab_menu::dismiss_open_menu(state, tx);
        return true;
    }
    // Vim's reader motions see the key before the hotkeys, so `<C-d>`, `<C-o>` and `<C-w>`
    // scroll and navigate instead of running the shortcuts bound to the same chords. Keys Vim
    // does not bind (Mod+P, Mod+,) fall through to them.
    if vim::shell_key(state, event, tx) {
        return true;
    }
    if let Some(chord) = binding_chord(event) {
        // A plain key bound globally must not take keystrokes from a text field: the editor and
        // the palette prompt are text fields. Mod, Ctrl and Alt chords still fire, as a menu
        // bar's equivalents do over a web field.
        let modified = event.mods.cmd || event.mods.ctrl || event.mods.logo || event.mods.alt;
        if modified || !state.palette.is_open() {
            match state
                .hotkeys
                .press(chord, tx.clock(), &state.commands, tx.key_repeat())
            {
                Press::Run(index) => {
                    let id = state.commands[index].id;
                    commands::run(state, id, tx);
                    return true;
                }
                Press::Pending => {
                    if let Some(deadline) = state.hotkeys.deadline() {
                        tx.wake_at(deadline);
                    }
                    return true;
                }
                Press::Dropped => return true,
                Press::Ignored => {
                    if zoom::on_unbound_key(state, event, tx) {
                        return true;
                    }
                }
            }
        }
    }
    if graph::on_key(state, event, tx) {
        return true;
    }
    if pdf::on_key(state, event, tx) {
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

/// Translates a Rune key event into the platform-independent chord `core-config` binds.
///
/// Rune reports the platform's primary shortcut modifier in `mods.cmd` (with `mods.ctrl` too off
/// macOS) and Command in `mods.logo`; `core-config` resolves `Mod` itself for the host platform.
pub(crate) fn binding_chord(event: &KeyEvent) -> Option<Chord> {
    let key = match &event.key {
        Key::Command(character) => BindingKey::character(*character),
        Key::Text(text) if text == " " => BindingKey::Space,
        Key::Text(text) if text.chars().count() == 1 => BindingKey::character(text.chars().next()?),
        Key::Enter => BindingKey::Enter,
        Key::Escape => BindingKey::Escape,
        Key::Tab => BindingKey::Tab,
        Key::Backspace => BindingKey::Backspace,
        Key::Delete => BindingKey::Delete,
        Key::Insert => BindingKey::Insert,
        Key::Home => BindingKey::Home,
        Key::End => BindingKey::End,
        Key::PageUp => BindingKey::PageUp,
        Key::PageDown => BindingKey::PageDown,
        Key::Up => BindingKey::ArrowUp,
        Key::Down => BindingKey::ArrowDown,
        Key::Left => BindingKey::ArrowLeft,
        Key::Right => BindingKey::ArrowRight,
        Key::Function(number) => BindingKey::Function(*number),
        _ => return None,
    };
    Some(Chord::new(
        key,
        Modifiers {
            primary: event.mods.cmd,
            control: event.mods.ctrl,
            command: event.mods.logo,
            alt: event.mods.alt,
            shift: event.mods.shift,
        },
    ))
}

fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    state.last_clock = now;
    let mut changed = state.settings.drain();
    i18n::set(state.settings.config.general.language);
    if state.command_language != i18n::active() {
        state.command_language = i18n::active();
        state.commands = command_registry();
        if state.palette.is_open() {
            state.refresh_palette();
        }
        changed = true;
    }
    if let Some(key) = state.settings.take_pending_focus() {
        tx.focus_when_shown(key, true);
        changed = true;
    }
    changed |= state.embeds.take_dirty();
    changed |= state.pdf.take_dirty();
    changed |= state.drain_study(tx.clock());
    if let Some(due) = state.study_wake(tx.clock()) {
        tx.wake_at(due);
    }
    match state.study_close_ready() {
        Some(study::Held::Close) if state.drafts_secured() => tx.close_window(),
        Some(study::Held::Quit) if state.drafts_secured() => tx.quit(),
        Some(_) | None => {}
    }
    changed |= state.poll_sync_at(now, true, tx);
    changed |= state.poll_ai(tx);
    changed |= state.poll_notes(tx);
    let messages = state.loader.take();
    for message in messages {
        changed |= state.apply_message(message, tx);
    }
    if let Some(index) = state.hotkeys.tick(now) {
        let id = state.commands[index].id;
        commands::run(state, id, tx);
        changed = true;
    }
    changed |= state.drop_stale_props();
    changed |= editor_view::poll(state, now, tx);
    changed |= vim::poll(state, tx);
    changed |= state.poll_preview(now, tx);
    changed |= search::poll(state, now, tx);
    changed |= rightpanel::poll(state);
    changed |= graph::poll(state, now, tx);
    changed |= zoom::poll(state, now);
    state.settings.sync_font_slots(tx);
    changed
}

fn scene_pitches(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
}

/// A PDF open in its viewer tab, as the toolbar, the page shadow and the page counter look.
fn scene_pdf(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(REFERENCE_PDF);
}

fn scene_pdf_light(state: &mut State) {
    scene_pdf(state);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
}

/// A note that embeds a PDF, for the inline preview card. The note lives in memory, so the
/// read-only sample vault is never written.
fn scene_pdf_embed(state: &mut State) {
    if !state.sync {
        return;
    }
    let source = format!("![[{REFERENCE_PDF}]]\n");
    let tab = &mut state.panes[0].tabs[0];
    tab.note = Some(vault::LoadedNote {
        path: "References/PDF preview.md".to_owned(),
        document: core_markdown::parse(&source),
        source,
    });
    tab.editor.mode = editor_view::Mode::Reading;
}

fn scene_kitchen_sink(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(KITCHEN_SINK_NOTE);
}

/// `--scene callouts`: a note with a callout in live preview, off the caret so the badge shows.
fn scene_callouts(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync("Notes/UX/Affordances tell users what is possible.md");
    state.sync_editors();
    editor_view::scene(state, "An affordance is a promise");
}

/// `--scene callouts-reading`: the same note rendered by the reading view.
fn scene_callouts_reading(state: &mut State) {
    scene_callouts(state);
    for pane in &mut state.panes {
        for tab in &mut pane.tabs {
            if tab.note.is_some() {
                tab.editor.mode = editor_view::Mode::Reading;
            }
        }
    }
}

fn scene_kitchen_sink_light(state: &mut State) {
    scene_kitchen_sink(state);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
}

fn scene_source_mode(state: &mut State) {
    scene_kitchen_sink(state);
    // The same path the toolbar and the hotkey take, so the scene shows what a user sees.
    let pane = state.active_pane;
    state.set_editor_mode(pane, editor_view::Mode::Live);
    state.set_editor_mode(pane, editor_view::Mode::Source);
}

fn scene_vault_switcher(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.recent_vaults = vec![
        state.root.display().to_string(),
        "/home/demo/Work Notes".to_owned(),
        "/home/demo/Research".to_owned(),
    ];
    state.vault_switcher.open = true;
}

/// Obsidian's backlinks panel on the pitch note, with the unlinked section open.
fn scene_right_panel(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.show_right_view(rightpanel::View::Backlinks);
    state.right.expand_all_for_scene();
}

fn scene_right_spanish(state: &mut State) {
    scene_right_panel(state);
    state.preview_setting(|config| config.general.language = core_config::Language::Es);
}

fn scene_right_tags(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.show_right_view(rightpanel::View::Tags);
}

fn scene_right_outline(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(KITCHEN_SINK_NOTE);
    state.show_right_view(rightpanel::View::Outline);
}

fn scene_switcher(state: &mut State) {
    if !state.sync {
        return;
    }
    state.open_palette(Mode::Switcher);
    state.set_palette_query("llm priv");
}

fn scene_commands(state: &mut State) {
    if !state.sync {
        return;
    }
    state.open_palette(Mode::Commands);
}

/// The search pane listing matches that group across several files.
fn scene_search(state: &mut State) {
    if !state.sync {
        return;
    }
    state.sidebar_panel = sidebar::Panel::Search;
    search::show(state, "local");
}

fn scene_graph(state: &mut State) {
    if !state.sync {
        return;
    }
    // The vault's default note stays behind the graph, so the graph marks it in the accent
    // colour and a snapshot shows the same shell as the other scenes.
    graph::open(state);
}

fn scene_graph_local(state: &mut State) {
    scene_graph(state);
    state.graph.toggle_local();
    state.graph.toggle_color_by_folder();
}

fn scene_graph_local_light(state: &mut State) {
    scene_graph_local(state);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
}

fn scene_split(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(ACTIVE_PROJECTS_NOTE);
    let _ = state.split_with_note(PITCH_NOTE);
}

fn scene_split_ratio(state: &mut State, ratio: f32) {
    scene_split(state);
    if state.panes.len() == 2 {
        state.panes[0].weight = ratio;
        state.panes[1].weight = 1.0 - ratio;
    }
}

fn scene_sync(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.sync_ui.preview_demo();
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

fn scene_no_vault(state: &mut State) {
    if state.sync {
        *state = State::open(Vec::new(), true);
    }
}

fn scene_sync_progress(state: &mut State) {
    scene_sync(state);
    let _ = state.sync_ui.request_sync();
    state
        .sync_ui
        .apply(sync::Event::SyncProgress(sync::Progress::Uploading {
            completed: 47,
            total: 501,
        }));
}

fn scene_sync_result_es(state: &mut State) {
    scene_sync(state);
    state.sync_ui.pending = sync::Pending::Known(sync::PendingChanges {
        added: 2,
        ..sync::PendingChanges::default()
    });
    state.settings.config.general.language = core_config::Language::Es;
}

fn scene_sync_conflict(state: &mut State) {
    scene_sync(state);
    let copy_path =
        "Pitches/Local LLMs make note-taking private again (conflict 2026-12-02).md".to_owned();
    state.sync_ui.copies = vec![copy_path.clone()];
    state.sync_ui.conflict = sync::ConflictView {
        open: true,
        original_path: PITCH_NOTE.to_owned(),
        copy_path,
        loading: false,
        resolving: false,
        diff: core_sync::diff_lines(
            "# Local LLMs\nShared paragraph.\nLocal draft line.\n",
            "# Local LLMs\nShared paragraph.\nRemote edit line.\n",
            3,
        )
        .hunks
        .into_iter()
        .flat_map(|hunk| hunk.lines)
        .collect(),
        original_bytes: None,
        copy_bytes: None,
        error: None,
        notice: None,
    };
}

fn scene_sync_signed_out(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

fn scene_sync_sign_in(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.sync_ui.preview_device_code();
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

fn scene_sync_pairing(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.sync_ui.preview_pairing();
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

fn scene_sync_pairing_light(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
    state.sync_ui.preview_pairing();
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

/// A synthetic private repository for the OAuth scenes; nothing here reaches GitHub.
fn scene_oauth_repo(full_name: &str, branch: &str, push: bool) -> core_github::RepoInfo {
    core_github::RepoInfo {
        name: full_name.rsplit('/').next().unwrap_or(full_name).to_owned(),
        full_name: full_name.to_owned(),
        private: true,
        default_branch: branch.to_owned(),
        permissions: Some(core_github::Permissions {
            admin: false,
            push,
            pull: true,
        }),
        archived: false,
        disabled: false,
        owner_login: None,
    }
}

fn scene_sync_oauth_consent(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
    state.sync_oauth_open_consent();
}

/// Signed in as a synthetic account with its private repositories listed. The browser step is
/// skipped by setting the phase directly, so the scene never asks to open a URL.
fn scene_sync_oauth_repos(state: &mut State) {
    scene_sync_oauth_consent(state);
    if !state.sync {
        return;
    }
    state.sync_ui.oauth.phase = sync::OAuthPhase::WaitingForBrowser {
        authorize_url: "https://github.com/login/oauth/authorize?state=scene".to_owned(),
        handoff_id: "scene".to_owned(),
    };
    let _ = state.sync_ui.apply(sync::Event::OAuthSignedIn {
        user: core_github::User {
            login: "octocat".to_owned(),
            id: 42,
            name: None,
        },
        credential_ref: "scene-credential".to_owned(),
        scopes: vec!["repo".to_owned()],
    });
    let _ = state.sync_ui.apply(sync::Event::OAuthReposLoaded(
        core_github::PrivateRepoList {
            repos: vec![
                scene_oauth_repo("octocat/notes", "journal", true),
                scene_oauth_repo("octocat/research-vault", "main", true),
                scene_oauth_repo("margen-labs/handbook", "trunk", false),
            ],
            skipped_public: 3,
            skipped_archived: 1,
            org_restricted: true,
        },
    ));
    state.sync_ui.sync_oauth_fields();
}

fn scene_sync_oauth_review(state: &mut State) {
    scene_sync_oauth_repos(state);
    if !state.sync {
        return;
    }
    state.sync_oauth_select_repo("octocat/notes");
    state.sync_ui.oauth.advanced_open = true;
    state.sync_ui.sync_oauth_fields();
}

fn scene_sync_oauth_reconnect(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let _ = state
        .sync_ui
        .apply(sync::Event::LinkLoaded(Ok(core_config::GithubCredential {
            repository: "octocat/notes".to_owned(),
            branch: "journal".to_owned(),
            login: Some("octocat".to_owned()),
            auth_kind: core_config::GithubAuthKind::OAuthKeyring,
            account_id: Some(42),
            credential_ref: Some("scene-credential".to_owned()),
            scopes: vec!["repo".to_owned()],
            ..core_config::GithubCredential::default()
        })));
    state.sync_ui.phase = sync::Phase::Idle;
    state.sync_ui.pending = sync::Pending::Known(sync::PendingChanges {
        modified: 2,
        ..sync::PendingChanges::default()
    });
    let _ = state.sync_ui.apply(sync::Event::OAuthRuntimeReconnect {
        credential_ref: "scene-credential".to_owned(),
        generation: 0,
    });
    let mut tx = Tx::default();
    state.open_sync_panel(&mut tx);
}

fn scene_notes_menu(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.open_note_menu(
        PITCH_NOTE.to_owned(),
        false,
        rune::PointerPress { x: 130.0, y: 320.0 },
        &mut Tx::default(),
    );
}

/// The assistant's answer as chat Markdown: a heading, a fenced block with Copy and Insert,
/// a `[[wikilink]]`, and `@` context chips waiting in the composer.
fn scene_ai_panel(state: &mut State) {
    ai::shell::scene(state, false);
    if let Some(turn) = state.ai.ui.turns.first_mut() {
        turn.context_label =
            Some("Local LLMs make note-taking private again · 2,431 chars".to_owned());
        turn.response = concat!(
            "## The pitch in one line\n\n",
            "Local models are now **good enough** to summarize and search notes on a laptop, ",
            "so the privacy trade of cloud AI is optional.\n\n",
            "- Hook: a privacy-conscious professional\n",
            "- Shift: 7–12B models run on a two-year-old laptop\n\n",
            "```sh\nollama run llama3.2 \"Summarize my note\"\n```\n\n",
            "Compare it with [[Self-hosting is a design problem]].",
        )
        .to_owned();
    }
    state.ai.ui.context_chips = vec![
        ai::mentions::ContextChip::Folder("Pitches".to_owned()),
        ai::mentions::ContextChip::Tag("#privacy".to_owned()),
    ];
}

/// An Agent turn with its tool trace expanded and an edit waiting for review as a diff.
fn scene_ai_agent(state: &mut State) {
    use ai::proposals::{ProposalStatus, ToolTraceItem};
    ai::shell::scene(state, false);
    state.ai.ui.mode = Some(core_config::AiMode::Agent);
    let source = state
        .active_editor()
        .map(|editor| editor.text.text.clone())
        .unwrap_or_default();
    let old_text = "That peace is about to break.";
    let edit = core_ai::EditNoteProposal {
        path: PITCH_NOTE.to_owned(),
        old_text: old_text.to_owned(),
        new_text: "That peace is about to break, and the reason is hardware, not policy."
            .to_owned(),
        rationale: "States the thesis up front.".to_owned(),
    };
    let Ok(diff) = ai::diff::compute_edit_diff(PITCH_NOTE, &source, old_text, &edit.new_text)
    else {
        return;
    };
    let step = |call_id: &str, name: &str, summary: &str, detail: Option<&str>| ToolTraceItem {
        call_id: call_id.to_owned(),
        name: name.to_owned(),
        summary: summary.to_owned(),
        detail: detail.map(str::to_owned),
        is_error: false,
        in_progress: false,
    };
    state.ai.ui.turns = vec![ai::ChatTurn {
        prompt: "Tighten the second paragraph".to_owned(),
        display_prompt: "Tighten the second paragraph".to_owned(),
        context_label: Some("Local LLMs make note-taking private again".to_owned()),
        response: "I read the note and its backlinks. The second paragraph buries the thesis; \
                   here is a sharper opening line for your review."
            .to_owned(),
        completed: true,
        tool_steps: vec![
            step(
                "c1",
                "read_note",
                "Read the pitch · 38 lines",
                Some("Pitches/Local LLMs…"),
            ),
            step("c2", "get_backlinks", "2 backlinks", None),
            step("c3", "propose_edit_note", "Proposed an edit", None),
        ],
        trace_expanded: true,
        proposals: vec![ai::UiProposal {
            id: 1,
            kind: ai::tools::ToolProposal::EditNote(edit, diff),
            status: ProposalStatus::Pending,
            revealed_hints: 0,
            cards_queued: false,
            applying: false,
        }],
        ..ai::ChatTurn::default()
    }];
}

/// An Exam coach turn: a quiz question with one hint shown, then the rubric grade of an answer.
fn scene_ai_quiz(state: &mut State) {
    ai::shell::scene(state, false);
    state.ai.ui.pedagogy = Some(core_config::AiPedagogy::ExamCoach);
    let quiz = core_ai::QuizQuestionProposal {
        question: "Why is local inference a business problem rather than a technical one?"
            .to_owned(),
        source_paths: vec![PITCH_NOTE.to_owned()],
        hints: vec![
            "Think about how cloud features are billed.".to_owned(),
            "Who pays for the silicon?".to_owned(),
        ],
        rubric_points: vec!["metering".to_owned(), "user hardware".to_owned()],
    };
    let grade = core_ai::StudentGradeProposal {
        score_level: core_ai::GradeLevel::Partial,
        strengths: vec!["Named subscriptions as the incentive".to_owned()],
        gaps: vec!["Did not mention that local features cannot be metered".to_owned()],
        citations: vec!["[[Local LLMs make note-taking private again]]".to_owned()],
        suggested_cards: vec![core_ai::SuggestedFlashcard {
            kind: core_ai::SuggestedCardKind::SingleLine,
            question: "Why are local AI features hard to monetize?".to_owned(),
            answer: "They run on the user's hardware and cannot be metered".to_owned(),
            markdown: String::new(),
        }],
        skipped_cards: 0,
    };
    let proposal = |id, kind, revealed_hints| ai::UiProposal {
        id,
        kind,
        status: ai::proposals::ProposalStatus::Pending,
        revealed_hints,
        cards_queued: false,
        applying: false,
    };
    state.ai.ui.turns = vec![
        ai::ChatTurn {
            prompt: "/quiz".to_owned(),
            display_prompt: "/quiz".to_owned(),
            response: "Answer in your own words, then I will grade it.".to_owned(),
            completed: true,
            proposals: vec![proposal(1, ai::tools::ToolProposal::QuizQuestion(quiz), 1)],
            ..ai::ChatTurn::default()
        },
        ai::ChatTurn {
            prompt: "Because subscriptions pay better".to_owned(),
            display_prompt: "Because subscriptions pay better".to_owned(),
            response: "A good start. Here is how it maps to the rubric.".to_owned(),
            completed: true,
            proposals: vec![proposal(2, ai::tools::ToolProposal::StudentGrade(grade), 0)],
            ..ai::ChatTurn::default()
        },
    ];
}

/// The `Mod+K` bar over a selection, with the rewrite previewed as a diff.
fn scene_ai_inline(state: &mut State) {
    ai::shell::scene(state, false);
    state.set_right_open(false, &mut Tx::default());
    let needle = "That peace is about to break.";
    let replacement = "That peace is about to end.";
    let Some((source, start)) = state.active_editor().and_then(|editor| {
        let source = editor.text.text.clone();
        let start = source.find(needle)?;
        Some((source, start))
    }) else {
        return;
    };
    let range = start..start + needle.len();
    if let Some(tab) = state.active_tab_mut() {
        tab.editor.text.set_selection(range.start, range.end);
    }
    let diff = ai::diff::compute_edit_diff(PITCH_NOTE, &source, needle, replacement).ok();
    state.ai.ui.inline = ai::InlineAiState {
        open: true,
        note_path: VaultPath::new(PITCH_NOTE).ok(),
        selection_range: Some(range),
        selected_text: needle.to_owned(),
        prompt: rune::TextEdit::new("make it final"),
        instruction: "make it final".to_owned(),
        streaming_text: replacement.to_owned(),
        diff,
        ..ai::InlineAiState::default()
    };
}

/// Flashcards from a folder while it runs: the progress bar and the first note's suggestions.
fn scene_ai_folder(state: &mut State) {
    ai::shell::folder_scene(state);
    let input = ai::RequestInput {
        vault_root: state.root.clone(),
        context: None,
        request: core_ai::ChatRequest::default(),
    };
    if !state.ai.ui.begin(&ai::AiEffect::SuggestFlashcards(input)) {
        return;
    }
    let Ok(source) = VaultPath::new(PITCH_NOTE) else {
        return;
    };
    let card = |question: &str, answer: &str| {
        (
            source.clone(),
            core_ai::SuggestedFlashcard {
                kind: core_ai::SuggestedCardKind::SingleLine,
                question: question.to_owned(),
                answer: answer.to_owned(),
                markdown: String::new(),
            },
        )
    };
    let _ = state.ai.ui.apply(ai::AiEvent::FolderProgress {
        current: 2,
        total: 5,
        note_path: "Pitches/Open source design tools grew up in 2026.md".to_owned(),
    });
    let _ = state.ai.ui.apply(ai::AiEvent::FlashcardsChunk {
        cards: vec![
            card("What did cloud AI trade away?", "Privacy"),
            card("Which runtime made local installs easy?", "Ollama"),
        ],
        skipped: 1,
    });
}

fn scene_notes_rename(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.begin_rename(&mut Tx::default());
}

fn scene_notes_delete(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.begin_delete(&mut Tx::default());
}

fn scene_settings(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.open = true;
}

fn scene_settings_light(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
    state.settings.open = true;
}

fn scene_settings_spanish(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.preview_setting(|config| config.general.language = core_config::Language::Es);
    state.settings.open = true;
}

/// The global settings search with a query that reaches palette and type rows.
fn scene_settings_search(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.open = true;
    state.settings.search.replace_text("font");
}

fn scene_settings_editor(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.page = settings::Page::Editor;
    state.settings.open = true;
}

fn scene_settings_study(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.page = settings::Page::Study;
    state.settings.open = true;
}

fn scene_settings_vim(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.config.vim.enabled = true;
    state
        .settings
        .config
        .vim
        .normal
        .insert("H".into(), "^".into());
    state.settings.page = settings::Page::Vim;
    state.settings.open = true;
}

fn scene_settings_hotkeys(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.settings.page = settings::Page::Hotkeys;
    state.settings.open = true;
}

/// The hotkeys page with a shortcut capture in progress.
fn scene_settings_recording(state: &mut State) {
    scene_settings_hotkeys(state);
    state.begin_hotkey_capture("switcher:open", Some(0), &mut rune::Tx::default());
}

fn scene_edit(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    state.sync_editors();
    editor_view::scene(state, "For three years");
}

fn scene_edit_heading(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(KITCHEN_SINK_NOTE);
    state.sync_editors();
    editor_view::scene(state, "## ");
}

/// Opens the session overlay on a synthetic vault in the temp folder: starting a session writes
/// block ids into the notes, which the sample vault must never receive.
fn scene_study(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let root = std::env::temp_dir().join(format!("margen-study-scene-{}", std::process::id()));
    let note = "#flashcards\n\nWhat does FSRS stand for? :: Free Spaced Repetition Scheduler\n\
                The TCP handshake has ==3== steps\n";
    if std::fs::create_dir_all(&root)
        .and_then(|()| std::fs::write(root.join("Networks.md"), note))
        .is_err()
    {
        return;
    }
    state.root = root;
    state.start_study(study::Scope::Note("Networks.md".to_owned()));
    state.drain_study(0.0);
}

/// The session overlay before the answer is shown, so the reveal CTA is in frame.
fn scene_study_question(state: &mut State) {
    scene_study(state);
}

/// The session overlay with the answer revealed and the four ratings in frame.
fn scene_study_answer(state: &mut State) {
    scene_study(state);
    state.reveal_card();
}

fn scene_study_planner(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let root = std::env::temp_dir().join(format!("margen-planner-scene-{}", std::process::id()));
    let note = "#flashcards\n\nWhat does FSRS stand for? :: Free Spaced Repetition Scheduler\n\
                The TCP handshake has ==3== steps\n";
    let today = time::OffsetDateTime::now_utc().date();
    let exam = core_review::Exam {
        id: "scene".to_owned(),
        name: "Networks midterm".to_owned(),
        date: today.checked_add(time::Duration::days(12)).unwrap_or(today),
        subject: core_review::Subject::parse("Networks.md"),
        priority_notes: Vec::new(),
    };
    let written = std::fs::create_dir_all(root.join(".app/study"))
        .and_then(|()| std::fs::write(root.join("Networks.md"), note))
        .and_then(|()| {
            std::fs::write(
                root.join(core_review::EXAMS_PATH),
                format!("{}\n", exam.to_jsonl()),
            )
        });
    if written.is_err() {
        return;
    }
    state.root = root;
    state.open_planner();
    state.drain_study(0.0);
}

fn scene_study_calendar(state: &mut State) {
    if !state.sync {
        return;
    }
    let _ = state.open_sync(PITCH_NOTE);
    let root = std::env::temp_dir().join(format!("margen-calendar-scene-{}", std::process::id()));
    let note = "#flashcards\n\nWhat does FSRS stand for? :: Free Spaced Repetition Scheduler\n\
                The TCP handshake has ==3== steps\n";
    let today = time::OffsetDateTime::now_utc().date();
    let exam = core_review::Exam {
        id: "scene-cal".to_owned(),
        name: "Networks midterm".to_owned(),
        date: today.checked_add(time::Duration::days(5)).unwrap_or(today),
        subject: core_review::Subject::parse("Networks.md"),
        priority_notes: Vec::new(),
    };
    let written = std::fs::create_dir_all(root.join(".app/study"))
        .and_then(|()| std::fs::write(root.join("Networks.md"), note))
        .and_then(|()| {
            std::fs::write(
                root.join(core_review::EXAMS_PATH),
                format!("{}\n", exam.to_jsonl()),
            )
        });
    if written.is_err() {
        return;
    }
    state.root = root;
    state.open_planner();
    state.drain_study(0.0);
    state.study.calendar_open = true;
}

fn scene_study_calendar_light(state: &mut State) {
    scene_study_calendar(state);
    state.preview_setting(|config| {
        config.appearance.theme = core_config::DEFAULT_THEME.to_owned();
        config.appearance.mode = core_config::ThemeMode::Light;
    });
}

fn scene_media_showcase(state: &mut State) {
    if !state.sync {
        return;
    }
    let source = "\
# Media & Diagrams

```mermaid
flowchart LR
    A[Vault Markdown] --> B{Parser}
    B -->|Blocks| C[Reading View]
    B -->|Graph| D((Mermaid))
```

```mermaid
sequenceDiagram
    participant U as User
    participant M as Margen
    U->>M: Open note
    Note over M: Material Gruvbox
    M-->>U: Rendered view
```

![[margen-diagram.png|Architecture overview]]
";
    state.panes[0].tabs[0].note = Some(vault::LoadedNote {
        path: "System & Maintenance/Media Showcase.md".to_owned(),
        source: source.to_owned(),
        document: core_markdown::parse(source),
    });
    state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
    state.sidebar_open = true;
}

fn scene_image_lightbox(state: &mut State) {
    scene_media_showcase(state);
    state.open_image_lightbox(
        "Assets/margen-diagram.png".to_owned(),
        Some("Architecture overview".to_owned()),
    );
}

impl State {
    pub(crate) fn open_image_lightbox(&mut self, path: String, caption: Option<String>) {
        self.image_lightbox = Some(embeds::ImageLightbox { path, caption });
    }

    pub(crate) fn close_image_lightbox(&mut self) {
        self.image_lightbox = None;
    }

    pub(crate) fn window_height_or(&self, fallback: f32) -> f32 {
        if self.window_height > 0.0 {
            self.window_height
        } else {
            fallback
        }
    }
}

fn main() {
    let size = if rune::is_headless() {
        None
    } else {
        device::default_path().and_then(|path| device::window_size(&path))
    };
    rune::App::new(AppSpec {
        min_size: Some((900.0, 600.0)),
        setup: Some(|state: &mut State, waker: Waker| {
            state.embeds.set_waker(waker.clone());
            state.pdf.set_waker(waker.clone());
            state.study.set_waker(waker.clone());
            state.loader.set_waker(waker.clone());
            state.saver.set_waker(waker.clone());
            state.graph.set_engine_waker(waker.clone());
            state.sync_ui.worker().set_waker(waker.clone());
            state.ai.set_waker(waker.clone());
            // AI credentials are device-global (not per-vault), so attach once the waker is set
            // even when the app opens without a vault yet.
            if let Some(effect) = state.ai.attach(state.persist) {
                state.ai_dispatch(effect);
            }
            state.settings.set_waker(waker.clone());
            state.notes.set_waker(waker);
        }),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("pitches", scene_pitches),
            ("pdf", scene_pdf),
            ("pdf-light", scene_pdf_light),
            ("pdf-embed", scene_pdf_embed),
            ("media-showcase", scene_media_showcase),
            ("image-lightbox", scene_image_lightbox),
            ("kitchen-sink", scene_kitchen_sink),
            ("callouts", scene_callouts),
            ("callouts-reading", scene_callouts_reading),
            ("kitchen-sink-light", scene_kitchen_sink_light),
            ("source-mode", scene_source_mode),
            ("vault-switcher", scene_vault_switcher),
            ("split", scene_split),
            ("sidebar-narrow", |state| {
                scene_split(state);
                state.set_sidebar_width(theme::SIDEBAR_MIN_WIDTH);
            }),
            ("sidebar-wide", |state| {
                scene_split(state);
                state.set_sidebar_width(state.sidebar_max_width());
            }),
            ("split-left-narrow", |state| scene_split_ratio(state, 0.05)),
            ("split-left-wide", |state| scene_split_ratio(state, 0.95)),
            // The kitchen sink at 130%: every surface scales together, not only the note.
            ("zoomed", |state| {
                scene_kitchen_sink(state);
                state.restore_ui_zoom(1.3);
            }),
            ("zoomed-out", |state| {
                scene_kitchen_sink(state);
                state.restore_ui_zoom(0.8);
            }),
            ("wikilinks", wikilinks::scene),
            ("wikilinks-preview", wikilinks::preview_scene),
            ("wikilinks-create", |state| {
                wikilinks::scene(state);
                state.wikilinks.create = Some("Ghost note".to_owned());
            }),
            ("tabs-many", tab_menu::scene_many_tabs),
            ("properties-edit", properties::scene),
            ("settings", scene_settings),
            ("sync", scene_sync),
            ("no-vault", scene_no_vault),
            ("sync-progress", scene_sync_progress),
            ("sync-result-es", scene_sync_result_es),
            ("sync-conflict", scene_sync_conflict),
            ("sync-signed-out", scene_sync_signed_out),
            ("sync-sign-in", scene_sync_sign_in),
            ("sync-pair", scene_sync_pairing),
            ("sync-pair-light", scene_sync_pairing_light),
            ("sync-oauth-consent", scene_sync_oauth_consent),
            ("sync-oauth-repos", scene_sync_oauth_repos),
            ("sync-oauth-review", scene_sync_oauth_review),
            ("sync-oauth-reconnect", scene_sync_oauth_reconnect),
            ("sync-oauth-repos-es", |state| {
                scene_sync_oauth_repos(state);
                state.settings.config.general.language = core_config::Language::Es;
            }),
            ("settings-light", scene_settings_light),
            ("settings-search", scene_settings_search),
            ("settings-es", scene_settings_spanish),
            ("settings-editor", scene_settings_editor),
            ("settings-hotkeys", scene_settings_hotkeys),
            ("settings-hotkeys-recording", scene_settings_recording),
            ("settings-study", scene_settings_study),
            ("settings-vim", scene_settings_vim),
            ("settings-files", |state| {
                settings::scene(state, settings::SettingsScene::Files)
            }),
            ("settings-appearance", |state| {
                settings::scene(state, settings::SettingsScene::Appearance)
            }),
            ("settings-appearance-light", |state| {
                settings::scene(state, settings::SettingsScene::Light)
            }),
            ("settings-appearance-gruvbox", |state| {
                settings::scene(state, settings::SettingsScene::Gruvbox)
            }),
            ("settings-studio", |state| {
                settings::scene(state, settings::SettingsScene::Studio)
            }),
            ("settings-picker", |state| {
                settings::scene(state, settings::SettingsScene::Picker)
            }),
            ("settings-typography", |state| {
                settings::scene(state, settings::SettingsScene::Typography)
            }),
            ("workspace-gruvbox", |state| {
                settings::scene(state, settings::SettingsScene::Workspace)
            }),
            ("palette-switcher", scene_switcher),
            ("palette-commands", scene_commands),
            ("search", scene_search),
            ("edit", scene_edit),
            ("edit-heading", scene_edit_heading),
            ("study", scene_study_answer),
            ("study-question", scene_study_question),
            ("study-planner", scene_study_planner),
            ("study-calendar", scene_study_calendar),
            ("study-calendar-light", scene_study_calendar_light),
            ("ai-panel", scene_ai_panel),
            ("ai-agent", scene_ai_agent),
            ("ai-quiz", scene_ai_quiz),
            ("ai-cards", |state| ai::shell::scene(state, true)),
            ("ai-inline", scene_ai_inline),
            ("ai-folder", scene_ai_folder),
            ("ai-folder-form", ai::shell::folder_scene),
            ("graph", scene_graph),
            ("graph-local", scene_graph_local),
            ("graph-local-light", scene_graph_local_light),
            ("right-panel", scene_right_panel),
            ("right-panel-es", scene_right_spanish),
            ("right-tags", scene_right_tags),
            ("right-outline", scene_right_outline),
            ("notes-menu", scene_notes_menu),
            ("notes-rename", scene_notes_rename),
            ("notes-delete", scene_notes_delete),
        ],
        ..AppSpec::new("Margen", size.unwrap_or((1500.0, 844.0)), init, view)
    })
    .on_close_request(|state: &mut State, _: &mut Tx| {
        // A draft that is neither saved nor kept as a recovery copy keeps the window open.
        let study_ok = state.may_close(study::Held::Close);
        let drafts_ok = state.drafts_secured();
        if study_ok && drafts_ok {
            rune::CloseResponse::Close
        } else {
            rune::CloseResponse::Defer
        }
    })
    // macOS Quit (Cmd+Q, the Dock, logout) skips `on_close_request`, so unsaved study ratings
    // and unkept drafts hold it back here; other platforms compile this as a no-op.
    .on_quit_request(|state: &mut State, _: &mut Tx| {
        let study_ok = state.may_close(study::Held::Quit);
        let drafts_ok = state.drafts_secured();
        if study_ok && drafts_ok {
            rune::QuitResponse::Quit
        } else {
            rune::QuitResponse::Defer
        }
    })
    .on_close(|state: &mut State, _: &mut Tx| {
        state.flush_tabs_blocking();
        state.flush_study_blocking();
        state.flush_sync_blocking();
        state.flush_device();
    })
    .on_quit(|state: &mut State, _: &mut Tx| {
        state.flush_tabs_blocking();
        state.flush_study_blocking();
        state.flush_sync_blocking();
        state.flush_device();
    })
    .run();
}

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod perf;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_editor_tools;
#[cfg(test)]
mod tests_vim;
