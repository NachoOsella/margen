//! The graph view: notes as nodes, resolved wiki links as edges, drawn in a pane.
//!
//! Data comes from [`core_index::Index`]: every indexed note is a node (orphans included) and a
//! link that resolves to another note is an edge. Unresolved links and self links are dropped.
//! Layout runs on Rune's task threads (see [`GraphEngine`]); the pane draws the positions that
//! come back and animates between snapshots, so opening a large vault never blocks the window.

mod layout;
mod view;

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_index::Index;
use rune::{Color, Cursor, Key, KeyEvent, Mods, TextEdit, Tx, Waker, task};

use crate::theme::Theme;
use crate::{State, pane_key};

pub fn view(theme: &Theme, state: &State, pane: usize, tab: u64) -> rune::El {
    // Rune traverses focus on Tab before calling the app-wide key handler.
    view::view(theme, state, pane, tab)
        .on_key(|state: &mut State, event, tx| event.key == Key::Tab && on_key(state, event, tx))
}

/// Nodes smaller than this many points radius would vanish at a glance.
const MIN_RADIUS: f32 = 2.5;
/// The busiest notes stop growing here, so one hub cannot dwarf the graph.
const MAX_RADIUS: f32 = 7.0;
/// Screen spacing between notes at which labels start fading in.
const LABEL_SPACING_MIN: f32 = 18.0;
/// Labels go fully opaque once notes sit this far apart on screen.
const LABEL_SPACING_FULL: f32 = 30.0;
/// Maximum number of labels per pane. The hovered note takes the first slot. Each label is a
/// laid-out text element, so a low cap keeps pan and zoom smooth.
const LABEL_LIMIT: usize = 64;
/// Beyond this size, run physics on a worker and interpolate its snapshots.
const LIVE_LIMIT: usize = 1200;
/// Even a small vault can have a dense edge set; bound spring work on the UI thread too.
const LIVE_EDGE_LIMIT: usize = 20_000;
const CAMERA_SECONDS: f32 = 0.18;
const HOVER_SECONDS: f32 = 0.14;
/// Seconds an animated settle takes between snapshots.
const SETTLE_SECONDS: f32 = 0.09;
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// Zoom range the camera allows.
const MIN_ZOOM: f32 = 0.08;
const MAX_ZOOM: f32 = 6.0;
/// The graph area of the default 1500×844 window: ribbon, sidebar, tab strip and view header
/// removed. The canvas reports its real size on the first frame, so this only sets the first
/// frame for a default-size window and for a headless snapshot.
const DEFAULT_VIEW: [f32; 2] = [1195.0, 764.0];
/// Pointer travel in points before a press becomes a drag. Below it a press on a note is a click
/// that opens it, and a press on empty canvas leaves the camera alone.
const DRAG_SLOP: f32 = 4.0;
/// Longest frame delta a settle or a drag spring advances by, so a window that was asleep does
/// not jump the animation forward.
const MAX_FRAME: f64 = 0.1;
/// Distance a note has to move for a relaxation step to count as visible change.
const MOVE_EPSILON: f32 = 1.0e-3;

/// A note and the notes it links with, folded for lookup.
#[derive(Clone, Debug)]
pub struct GraphNode {
    pub path: String,
    pub title: String,
    /// Vault-relative folder that holds the note. Empty at the vault root.
    pub folder: String,
    /// Tags without the leading `#`, as the index stores them.
    pub tags: Vec<String>,
    /// Indices of linked notes, ascending.
    pub neighbors: Vec<u32>,
    /// Lowercased title and path, for the "Search files" filter.
    search: String,
}

/// What the graph shows: the whole vault or one note's neighbourhood.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphScope {
    /// Every note.
    #[default]
    Global,
    /// The current note and the notes one or two links away from it.
    Local { depth: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphForces {
    pub center_force: f32,
    pub repel_force: f32,
    pub link_force: f32,
    pub link_distance: f32,
}

impl Default for GraphForces {
    fn default() -> Self {
        Self {
            center_force: 0.5,
            repel_force: 10.0,
            link_force: 1.0,
            link_distance: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphColorMode {
    #[default]
    Uniform,
    Folder,
    Tag,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphDisplay {
    pub show_arrows: bool,
    pub text_fade_threshold: f32,
    pub node_size: f32,
    pub link_thickness: f32,
    pub color_mode: GraphColorMode,
}

impl Default for GraphDisplay {
    fn default() -> Self {
        Self {
            show_arrows: false,
            text_fade_threshold: 0.0,
            node_size: 1.0,
            link_thickness: 1.0,
            color_mode: GraphColorMode::Uniform,
        }
    }
}

#[allow(
    dead_code,
    reason = "graph sliders are implemented in the view separately"
)]
fn finite_clamp(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        fallback
    } else {
        value.clamp(min, max)
    }
}

/// The global graph: every indexed note, plus one edge per linked pair.
#[derive(Clone, Debug, Default)]
pub struct GraphData {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<[u32; 2]>,
    /// Parallel to `edges`: bit 0 points from the lower slot to the higher, bit 1 back.
    pub edge_dirs: Vec<u8>,
}

impl GraphData {
    pub fn from_index(index: &Index) -> Self {
        let mut nodes: Vec<GraphNode> = index
            .notes()
            .map(|note| GraphNode {
                path: note.path.as_str().to_owned(),
                title: note.title.clone(),
                folder: note.path.parent().unwrap_or_default().to_owned(),
                tags: note.tags.clone(),
                neighbors: Vec::new(),
                search: format!("{} {}", note.title, note.path.as_str()).to_lowercase(),
            })
            .collect();
        let mut positions = HashMap::with_capacity(nodes.len());
        for (slot, node) in nodes.iter().enumerate() {
            positions.insert(node.path.clone(), slot as u32);
        }

        let mut pairs = BTreeMap::<[u32; 2], u8>::new();
        for note in index.notes() {
            let Some(&from) = positions.get(note.path.as_str()) else {
                continue;
            };
            for link in &note.links {
                if link.target.trim().is_empty() {
                    continue;
                }
                let Some(target) = index.resolve(&note.path, &link.target) else {
                    continue;
                };
                let Some(&to) = positions.get(target.as_str()) else {
                    continue;
                };
                if from != to {
                    *pairs.entry([from.min(to), from.max(to)]).or_default() |=
                        if from < to { 1 } else { 2 };
                }
            }
        }
        let (edges, edge_dirs): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
        for [from, to] in &edges {
            nodes[*from as usize].neighbors.push(*to);
            nodes[*to as usize].neighbors.push(*from);
        }
        Self {
            nodes,
            edges,
            edge_dirs,
        }
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// The camera: the world point at the viewport centre and points per world unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub scale: f32,
    pub center: [f32; 2],
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            scale: 1.0,
            center: [0.0, 0.0],
        }
    }
}

/// One layout snapshot handed back from the task thread.
pub enum LayoutMessage {
    Topology(Arc<GraphData>),
    Positions {
        generation: u64,
        positions: Vec<[f32; 2]>,
        done: bool,
    },
}

#[derive(Clone, Default)]
pub struct GraphEngine {
    inner: Arc<Mutex<EngineInner>>,
}

#[derive(Default)]
struct EngineInner {
    waker: Option<Waker>,
    generation: u64,
    latest: Option<LayoutMessage>,
}

impl GraphEngine {
    pub fn set_waker(&self, waker: Waker) {
        let pending = {
            let mut inner = self.inner.lock().unwrap();
            inner.waker = Some(waker);
            inner.latest.is_some()
        };
        if pending {
            self.wake();
        }
    }

    fn invalidate(&self, generation: u64) {
        let mut inner = self.inner.lock().unwrap();
        inner.generation = generation;
        inner.latest = None;
    }

    fn build_topology(&self, generation: u64, index: Arc<Index>) -> bool {
        let engine = self.clone();
        task::spawn("margen-graph-topology", move || {
            let data = Arc::new(GraphData::from_index(&index));
            engine.deliver(generation, || LayoutMessage::Topology(data));
        })
        .is_ok()
    }

    fn start(
        &self,
        generation: u64,
        data: Arc<GraphData>,
        local: Option<Arc<LocalGraph>>,
        mut positions: Vec<[f32; 2]>,
        forces: GraphForces,
    ) -> bool {
        let engine = self.clone();
        let iterations = layout::planned_iterations(positions.len());
        self.invalidate(generation);
        task::spawn("margen-graph", move || {
            let edges = local
                .as_ref()
                .map_or(&data.edges, |local| &local.layout_edges);
            layout::settle_while_with_forces(
                &mut positions,
                edges,
                iterations,
                forces,
                |points, done| {
                    engine.deliver(generation, || LayoutMessage::Positions {
                        generation,
                        positions: points.to_vec(),
                        done,
                    })
                },
            );
        })
        .is_ok()
    }

    fn take(&self) -> Option<LayoutMessage> {
        self.inner.lock().unwrap().latest.take()
    }

    fn deliver(&self, generation: u64, message: impl FnOnce() -> LayoutMessage) -> bool {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                return false;
            }
            // One unconsumed snapshot is enough. The UI never replays an obsolete layout.
            let wake = inner.latest.is_none();
            inner.latest = Some(message());
            wake.then(|| inner.waker.clone()).flatten()
        };
        if let Some(waker) = waker {
            waker();
        }
        true
    }

    fn wake(&self) {
        let waker = self.inner.lock().unwrap().waker.clone();
        if let Some(waker) = waker {
            waker();
        }
    }
}

/// A press on a graph canvas: dragging the camera, or grabbing the note under the pointer.
struct Press {
    tab: u64,
    /// Pane size the press began in, so screen points map to world points all gesture long.
    size: [f32; 2],
    /// Camera centre when the press began, to put the view back when it is cancelled.
    center: [f32; 2],
    /// The note under the press and the world offset from the pointer to its dot, so grabbing
    /// a note does not snap its centre onto the cursor.
    grab: Option<(usize, [f32; 2])>,
    grabbed_start: Option<[f32; 2]>,
    /// Pointer travel so far, in points.
    travel: f32,
    /// Whether the press passed the click slop and is moving a note or the camera.
    moved: bool,
}

/// The visible neighbourhood uses global slots for drawing and compact slots for simulation.
struct LocalGraph {
    slots: Vec<usize>,
    edges: Vec<[u32; 2]>,
    layout_edges: Vec<[u32; 2]>,
    edge_dirs: Vec<u8>,
}

struct LiveLayout {
    sim: layout::LiveSim,
    points: Vec<[f32; 2]>,
}

#[derive(Default)]
struct FilterCache {
    key: Option<FilterKey>,
    version: u64,
    visible_mask: Vec<bool>,
    visible_slots: Vec<usize>,
    visible_edges: Vec<usize>,
    visible_edge_count: usize,
}

struct FilterKey {
    text: String,
    folder: Option<String>,
    tag: Option<String>,
    orphans: bool,
    scope: GraphScope,
    revision: Option<u64>,
}

#[derive(Default)]
struct SpatialGrid {
    versions: Option<(u64, u64)>,
    cell_size: f32,
    heads: HashMap<(i32, i32), usize>,
    next: Vec<Option<usize>>,
}

impl SpatialGrid {
    fn cell(&self, [x, y]: [f32; 2]) -> (i32, i32) {
        (
            (x / self.cell_size).floor() as i32,
            (y / self.cell_size).floor() as i32,
        )
    }

    fn rebuild(
        &mut self,
        versions: (u64, u64),
        cell_size: f32,
        positions: &[[f32; 2]],
        slots: &[usize],
    ) {
        if self.versions == Some(versions) {
            return;
        }
        self.versions = Some(versions);
        self.cell_size = cell_size;
        self.heads.clear();
        self.next.resize(positions.len(), None);
        for &index in slots {
            if let Some(&point) = positions.get(index) {
                self.next[index] = self.heads.insert(self.cell(point), index);
            }
        }
    }

    fn slots_in(&self, cell: (i32, i32)) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.heads.get(&cell).copied(), |&index| self.next[index])
    }
}

/// Everything the graph tab keeps: the topology, the settled positions, the camera and filters.
pub struct GraphState {
    /// Topology built off the UI thread with the vault index.
    pub data: Option<Arc<GraphData>>,
    /// World positions being drawn.
    pub positions: Vec<[f32; 2]>,
    target: Vec<[f32; 2]>,
    settle_remaining: f32,
    pub camera: Camera,
    camera_target: Option<Camera>,
    camera_start: Camera,
    camera_elapsed: f32,
    /// The note the graph was opened from: its dot takes the accent colour, and a local scope
    /// spans its links. Change it through [`Self::set_current`], which rebuilds that span.
    pub current: Option<String>,
    pub hovered: Option<usize>,
    hovered_tab: Option<u64>,
    pub(super) hover_fade: f32,
    pub(super) hover_visual: Option<usize>,
    pub(super) hover_visual_tab: Option<u64>,
    keyboard_node: Option<(u64, usize)>,
    /// "Search files" text.
    pub filter: TextEdit,
    /// Whether notes without links are shown.
    pub show_orphans: bool,
    /// Whether the graph shows the whole vault or the current note's neighbourhood. Change it
    /// through [`Self::set_scope`] or [`Self::toggle_local`], which rebuild the cached set.
    pub scope: GraphScope,
    /// Only notes in this folder, its subfolders included. `None` shows every folder. Change it
    /// through [`Self::set_folder_filter`], which normalizes the value.
    pub folder_filter: Option<String>,
    /// Only notes carrying this tag, nested tags included. `None` shows every tag. Change it
    /// through [`Self::set_tag_filter`], which normalizes the value.
    pub tag_filter: Option<String>,
    /// Colour dots by the folder they live in instead of one dot colour.
    pub color_by_folder: bool,
    pub(super) forces: GraphForces,
    pub(super) display: GraphDisplay,
    filter_cache: RefCell<FilterCache>,
    spatial_grid: RefCell<SpatialGrid>,
    positions_version: u64,
    sync: bool,
    live: Option<LiveLayout>,
    local: Option<Arc<LocalGraph>>,
    layout_dirty: bool,
    settings_tab: Option<u64>,
    /// Which graph settings sections are expanded, as `view::SECTION_*` bits.
    pub(super) settings_sections: u8,
    folder_groups: BTreeMap<String, usize>,
    tags: Vec<String>,
    tag_groups: Vec<Option<usize>>,
    label_order: Vec<usize>,
    /// Pane size in points, reported by the canvas layout.
    pub view_size: [f32; 2],
    pane_sizes: BTreeMap<usize, [f32; 2]>,
    fit_pending: bool,
    index_revision: Option<u64>,
    generation: u64,
    pub layout_done: bool,
    press: Option<Press>,
    /// The neighbourhood still relaxing around a note the pointer dragged.
    springs: Option<layout::Followers>,
    /// App clock of the last poll, for a real frame delta.
    clock: Option<f64>,
    engine: GraphEngine,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            data: None,
            positions: Vec::new(),
            target: Vec::new(),
            settle_remaining: 0.0,
            camera: Camera::default(),
            camera_target: None,
            camera_start: Camera::default(),
            camera_elapsed: 0.0,
            current: None,
            hovered: None,
            hovered_tab: None,
            hover_fade: 0.0,
            hover_visual: None,
            hover_visual_tab: None,
            keyboard_node: None,
            filter: TextEdit::new(""),
            show_orphans: true,
            scope: GraphScope::Global,
            folder_filter: None,
            tag_filter: None,
            color_by_folder: false,
            forces: GraphForces::default(),
            display: GraphDisplay::default(),
            filter_cache: RefCell::default(),
            spatial_grid: RefCell::default(),
            positions_version: 0,
            sync: false,
            live: None,
            local: None,
            layout_dirty: true,
            settings_tab: None,
            settings_sections: view::SECTIONS_OPEN_BY_DEFAULT,
            folder_groups: BTreeMap::new(),
            tags: Vec::new(),
            tag_groups: Vec::new(),
            label_order: Vec::new(),
            view_size: DEFAULT_VIEW,
            pane_sizes: BTreeMap::new(),
            fit_pending: true,
            index_revision: None,
            generation: 0,
            layout_done: false,
            press: None,
            springs: None,
            clock: None,
            engine: GraphEngine::default(),
        }
    }
}

impl GraphState {
    pub fn set_engine_waker(&self, waker: Waker) {
        self.engine.set_waker(waker);
    }

    /// Show the whole vault, or the current note's neighbourhood up to two links out. A depth
    /// outside `1..=2` is clamped.
    pub fn set_scope(&mut self, scope: GraphScope) {
        let scope = match scope {
            GraphScope::Local { depth } => GraphScope::Local {
                depth: depth.clamp(1, 2),
            },
            GraphScope::Global => GraphScope::Global,
        };
        if self.scope != scope {
            self.scope = scope;
            self.scope_changed();
        }
    }

    /// Switch between the global graph and the current note's one-hop neighbourhood.
    pub fn toggle_local(&mut self) {
        let scope = match self.scope {
            GraphScope::Global => GraphScope::Local { depth: 1 },
            GraphScope::Local { .. } => GraphScope::Global,
        };
        self.set_scope(scope);
    }

    /// The note the local graph is built around. Changing it rebuilds the neighbourhood.
    pub fn set_current(&mut self, path: Option<String>) {
        if self.current != path {
            self.current = path;
            if matches!(self.scope, GraphScope::Local { .. }) {
                self.scope_changed();
            }
        }
    }

    fn scope_changed(&mut self) {
        self.layout_dirty = true;
        self.fit_pending = true;
        self.reset_hover();
        self.recompute_local();
    }

    fn settings_open(&self, tab: u64) -> bool {
        self.settings_tab == Some(tab)
    }

    fn toggle_settings(&mut self, tab: u64) {
        self.settings_tab = (!self.settings_open(tab)).then_some(tab);
        self.reset_hover();
    }

    /// Whether the settings section `bit` (a `view::SECTION_*` flag) is expanded.
    fn section_open(&self, bit: u8) -> bool {
        self.settings_sections & bit != 0
    }

    fn toggle_section(&mut self, bit: u8) {
        self.settings_sections ^= bit;
    }

    /// How many links out the local graph reaches, from one to two, and show it.
    pub fn set_local_depth(&mut self, depth: u8) {
        self.set_scope(GraphScope::Local { depth });
    }

    /// Show only `folder` and its subfolders, or every folder with `None`.
    pub fn set_folder_filter(&mut self, folder: Option<String>) {
        self.folder_filter = normalized_folder(folder.as_deref());
        self.reset_hover();
    }

    /// Show only notes with `tag` or a nested tag, or every note with `None`.
    pub fn set_tag_filter(&mut self, tag: Option<String>) {
        self.tag_filter = normalized_tag(tag.as_deref());
        self.reset_hover();
    }

    /// Switch between one dot colour and a colour per folder.
    pub fn toggle_color_by_folder(&mut self) {
        self.set_color_mode(if self.color_by_folder {
            GraphColorMode::Uniform
        } else {
            GraphColorMode::Folder
        });
    }

    pub fn set_color_mode(&mut self, mode: GraphColorMode) {
        self.display.color_mode = mode;
        self.color_by_folder = mode == GraphColorMode::Folder;
    }

    #[allow(
        dead_code,
        reason = "graph controls are implemented in the view separately"
    )]
    pub fn reset_display(&mut self) {
        self.display = GraphDisplay::default();
        self.set_color_mode(self.display.color_mode);
    }

    #[allow(
        dead_code,
        reason = "graph controls are implemented in the view separately"
    )]
    pub fn reset_forces(&mut self) {
        self.forces = GraphForces::default();
        self.reanimate();
    }

    #[allow(
        dead_code,
        reason = "graph controls are implemented in the view separately"
    )]
    pub fn set_show_arrows(&mut self, show: bool) {
        self.display.show_arrows = show;
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_center_force(&mut self, value: f32) {
        let value = finite_clamp(value, 0.0, 1.0, GraphForces::default().center_force);
        if self.forces.center_force != value {
            self.forces.center_force = value;
            self.reanimate();
        }
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_repel_force(&mut self, value: f32) {
        let value = finite_clamp(value, 0.0, 20.0, GraphForces::default().repel_force);
        if self.forces.repel_force != value {
            self.forces.repel_force = value;
            self.reanimate();
        }
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_link_force(&mut self, value: f32) {
        let value = finite_clamp(value, 0.0, 1.0, GraphForces::default().link_force);
        if self.forces.link_force != value {
            self.forces.link_force = value;
            self.reanimate();
        }
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_link_distance(&mut self, value: f32) {
        let value = finite_clamp(value, 0.25, 3.0, GraphForces::default().link_distance);
        if self.forces.link_distance != value {
            self.forces.link_distance = value;
            self.reanimate();
        }
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_text_fade_threshold(&mut self, value: f32) {
        let value = finite_clamp(
            value,
            -3.0,
            3.0,
            GraphDisplay::default().text_fade_threshold,
        );
        self.display.text_fade_threshold = value;
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_node_size(&mut self, value: f32) {
        let value = finite_clamp(value, 0.4, 2.5, GraphDisplay::default().node_size);
        self.display.node_size = value;
    }

    #[allow(
        dead_code,
        reason = "graph sliders are implemented in the view separately"
    )]
    pub fn set_link_thickness(&mut self, value: f32) {
        let value = finite_clamp(value, 0.4, 3.0, GraphDisplay::default().link_thickness);
        self.display.link_thickness = value;
    }

    /// The folders the graph holds, sorted and unique, without the vault root.
    pub fn available_folders(&self) -> Vec<String> {
        self.folder_groups.keys().cloned().collect()
    }

    /// The tags the graph holds, sorted and unique, without the leading `#`. Tags that differ
    /// only in case are one entry, spelled as the first note that carries them spells it.
    pub fn available_tags(&self) -> &[String] {
        &self.tags
    }

    /// The colour group of a note's folder: one index per folder. The vault root is not a
    /// folder, so it takes the index after the last one and never collides with a folder.
    pub fn node_group_index(&self, node: &GraphNode) -> usize {
        self.folder_groups
            .get(&node.folder)
            .copied()
            .unwrap_or(self.folder_groups.len())
    }

    /// Rebuild the neighbourhood a local scope shows: the current note, then `depth` hops over
    /// its links. A global scope has no local set, and a current note missing from the topology
    /// leaves it empty.
    fn recompute_local(&mut self) {
        self.filter_cache.get_mut().key = None;
        let GraphScope::Local { depth } = self.scope else {
            self.local = None;
            self.update_label_order();
            return;
        };
        let mut visible = BTreeSet::new();
        if let Some(data) = &self.data
            && let Some(start) = self
                .current
                .as_deref()
                .and_then(|path| data.nodes.iter().position(|node| node.path == path))
        {
            visible.insert(start);
            let mut frontier = vec![start];
            for _ in 0..depth.clamp(1, 2) {
                let mut next = Vec::new();
                for slot in frontier {
                    for neighbor in &data.nodes[slot].neighbors {
                        let neighbor = *neighbor as usize;
                        if neighbor < data.nodes.len() && visible.insert(neighbor) {
                            next.push(neighbor);
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                frontier = next;
            }
        }
        let slots: Vec<_> = visible.into_iter().collect();
        let mut edges = Vec::new();
        let mut layout_edges = Vec::new();
        let mut edge_dirs = Vec::new();
        if let Some(data) = &self.data {
            for (from, &slot) in slots.iter().enumerate() {
                for &neighbor in &data.nodes[slot].neighbors {
                    if neighbor as usize > slot
                        && let Ok(to) = slots.binary_search(&(neighbor as usize))
                    {
                        let edge = [slot as u32, neighbor];
                        edges.push(edge);
                        edge_dirs.push(
                            data.edges
                                .binary_search(&edge)
                                .ok()
                                .and_then(|i| data.edge_dirs.get(i))
                                .copied()
                                .unwrap_or(0),
                        );
                        layout_edges.push([from as u32, to as u32]);
                    }
                }
            }
        }
        self.local = Some(Arc::new(LocalGraph {
            slots,
            edges,
            layout_edges,
            edge_dirs,
        }));
        self.update_label_order();
    }

    fn update_label_order(&mut self) {
        let Some(data) = &self.data else {
            return;
        };
        let mut order: Vec<_> = self.slots(data.len()).collect();
        order.sort_by_key(|&index| (std::cmp::Reverse(data.nodes[index].neighbors.len()), index));
        self.label_order = order;
    }

    fn slots(&self, total: usize) -> impl Iterator<Item = usize> + '_ {
        let local = self.local.as_ref();
        local
            .into_iter()
            .flat_map(|local| local.slots.iter().copied())
            .chain(0..if local.is_some() { 0 } else { total })
    }

    fn edges<'a>(&'a self, data: &'a GraphData) -> &'a [[u32; 2]] {
        self.local
            .as_ref()
            .map_or(&data.edges, |local| &local.edges)
    }

    #[allow(
        dead_code,
        reason = "arrow rendering is implemented in the view separately"
    )]
    pub(super) fn edge_dirs<'a>(&'a self, data: &'a GraphData) -> &'a [u8] {
        self.local
            .as_ref()
            .map_or(&data.edge_dirs, |local| &local.edge_dirs)
    }

    fn scope_len(&self, total: usize) -> usize {
        self.local.as_ref().map_or(total, |local| local.slots.len())
    }

    /// Seed topology already built by the vault loader. Layout runs only for a visible graph.
    pub fn seed(&mut self, revision: u64, data: GraphData, new_vault: bool) {
        self.invalidate(revision);
        if new_vault {
            self.current = None;
            self.filter = TextEdit::new("");
            self.camera = Camera::default();
            self.settings_tab = None;
        }
        self.set_data(Arc::new(data));
    }

    /// Replace the topology and rebuild every cache that depends on it.
    fn set_data(&mut self, data: Arc<GraphData>) {
        self.folder_groups = folder_groups(&data);
        let mut tags = BTreeMap::new();
        for node in &data.nodes {
            for tag in &node.tags {
                tags.entry(tag.to_lowercase()).or_insert(tag);
            }
        }
        let groups: BTreeMap<_, _> = tags
            .keys()
            .enumerate()
            .map(|(index, tag)| (tag, index))
            .collect();
        self.tag_groups = data
            .nodes
            .iter()
            .map(|node| {
                node.tags
                    .first()
                    .and_then(|tag| groups.get(&tag.to_lowercase()).copied())
            })
            .collect();
        self.tags = tags.into_values().cloned().collect();
        self.data = Some(data);
        self.recompute_local();
    }

    /// Take a topology a layout task built and lay it out.
    fn apply_topology(&mut self, data: Arc<GraphData>) {
        self.set_data(data);
        self.start_layout(false);
    }

    fn invalidate(&mut self, revision: u64) {
        self.index_revision = Some(revision);
        self.filter_cache.get_mut().key = None;
        self.live = None;
        self.camera_target = None;
        self.data = None;
        self.folder_groups.clear();
        self.local = None;
        self.tags.clear();
        self.label_order.clear();
        self.positions.clear();
        self.positions_moved();
        self.target.clear();
        self.settle_remaining = 0.0;
        self.layout_dirty = true;
        self.layout_done = false;
        self.reset_hover();
        self.drop_press();
        self.fit_pending = true;
        self.generation += 1;
        self.engine.invalidate(self.generation);
    }

    /// Catch every installed revision, including edits and index swaps outside the vault loader.
    fn ensure(&mut self, revision: u64, index: &Arc<Index>, sync: bool) -> bool {
        if self.index_revision != Some(revision) {
            self.invalidate(revision);
            if !sync
                && self
                    .engine
                    .build_topology(self.generation, Arc::clone(index))
            {
                return true;
            }
            self.set_data(Arc::new(GraphData::from_index(index)));
            self.start_layout(sync);
            return true;
        }
        if self.data.is_some() && self.layout_dirty {
            self.start_layout(sync);
            return true;
        }
        false
    }

    fn positions_moved(&mut self) {
        self.positions_version = self.positions_version.wrapping_add(1);
    }

    fn start_layout(&mut self, sync: bool) {
        self.sync = sync;
        self.drop_press();
        let Some(data) = &self.data else {
            return;
        };
        let initial = layout::spiral(self.scope_len(data.len()));
        self.positions.resize(data.len(), [0.0; 2]);
        self.layout_dirty = false;
        self.run_layout(initial);
        if self.fit_pending {
            self.fit();
        }
    }

    /// Restart cooling from the displayed positions rather than replacing them with a spiral.
    pub fn reanimate(&mut self) {
        if self.layout_dirty || self.data.is_none() {
            return;
        }
        self.drop_press();
        if let Some(live) = &mut self.live {
            live.sim.reheat(self.forces);
            self.layout_done = false;
            self.engine.wake();
            return;
        }
        let nodes = self.data.as_ref().map_or(0, |data| data.len());
        let initial = self.slots(nodes).map(|slot| self.positions[slot]).collect();
        self.run_layout(initial);
        self.engine.wake();
    }

    fn run_layout(&mut self, mut points: Vec<[f32; 2]>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let local = self.local.clone();
        let edges = local
            .as_ref()
            .map_or(&data.edges, |local| &local.layout_edges);
        self.generation += 1;
        self.engine.invalidate(self.generation);
        self.live = None;
        self.target.clear();
        self.settle_remaining = 0.0;
        self.layout_done = true;

        let nodes = points.len();
        let steps = layout::planned_iterations(nodes);
        if self.sync {
            if self.forces == GraphForces::default() {
                layout::settle(&mut points, edges, steps, |_, _| {});
            } else {
                layout::settle_while_with_forces(&mut points, edges, steps, self.forces, |_, _| {
                    true
                });
            }
        }
        Self::copy_positions(&mut self.positions, local.as_deref(), &points);
        self.positions_moved();

        if self.sync || edges.is_empty() {
            return;
        }
        if nodes <= LIVE_LIMIT && edges.len() <= LIVE_EDGE_LIMIT {
            self.live = Some(LiveLayout {
                sim: layout::LiveSim::new(nodes, edges, self.forces, steps),
                points,
            });
            self.layout_done = false;
            self.engine.wake();
        } else {
            self.layout_done =
                !self
                    .engine
                    .start(self.generation, data, local, points, self.forces);
        }
    }

    fn copy_positions(positions: &mut [[f32; 2]], local: Option<&LocalGraph>, points: &[[f32; 2]]) {
        if let Some(local) = local {
            for (&slot, &point) in local.slots.iter().zip(points) {
                positions[slot] = point;
            }
        } else {
            positions.copy_from_slice(points);
        }
    }

    fn advance_live(&mut self, tx: &mut Tx) -> bool {
        if self.press.is_some() {
            return false;
        }
        let Some(live) = &mut self.live else {
            return false;
        };
        if live.sim.cooled() {
            return false;
        }
        let Some(data) = &self.data else {
            return false;
        };
        let edges = self
            .local
            .as_ref()
            .map_or(&data.edges, |local| &local.layout_edges);
        live.sim.advance(&mut live.points, edges);
        Self::copy_positions(&mut self.positions, self.local.as_deref(), &live.points);
        self.layout_done = live.sim.cooled();
        if !self.layout_done {
            tx.wake_after(FRAME_INTERVAL);
        }
        true
    }

    /// Drain layout snapshots, advance the settle animation and step the relaxation around a
    /// dragged note. `now` is the app clock in seconds; the frame delta comes from it so the
    /// animation runs at real speed whatever the host's frame pacing. Returns whether anything
    /// the view shows changed.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let dt = self
            .clock
            .map_or(0.0, |last| (now - last).clamp(0.0, MAX_FRAME) as f32);
        self.clock = Some(now);
        let mut changed = false;
        match self.engine.take() {
            Some(LayoutMessage::Topology(data)) => {
                self.apply_topology(data);
                changed = true;
            }
            Some(LayoutMessage::Positions {
                generation,
                positions,
                done,
            }) if generation == self.generation => {
                self.layout_done = done;
                self.target = positions;
                self.settle_remaining = SETTLE_SECONDS;
            }
            _ => {}
        }
        if self.settle_remaining > 0.0 {
            let step = (dt / self.settle_remaining).min(1.0);
            for (index, target) in self.target.iter().enumerate() {
                let slot = self
                    .local
                    .as_ref()
                    .map_or(index, |local| local.slots[index]);
                let point = &mut self.positions[slot];
                for axis in 0..2 {
                    point[axis] += (target[axis] - point[axis]) * step;
                }
            }
            self.settle_remaining *= 1.0 - step;
            if self.settle_remaining > 0.0 {
                tx.wake_after(FRAME_INTERVAL);
            }
            changed |= step > 0.0;
        }
        changed |= self.advance_live(tx);
        let relaxed = self.relax(dt, tx);
        if changed || relaxed {
            self.positions_moved();
        }
        if self.layout_done
            && self.settle_remaining == 0.0
            && self.fit_pending
            && self.press.is_none()
        {
            changed |= self.fit();
            self.fit_pending = false;
        }
        let camera = self.advance_camera(dt, tx);
        let hover = self.advance_hover(dt, tx);
        changed || relaxed || camera || hover
    }

    /// Step the local relaxation around a dragged note: its neighbours follow while the pointer
    /// holds it and for a moment after release. Nothing else in the vault moves, and the frame
    /// loop is woken only while the neighbourhood still has somewhere to go.
    fn relax(&mut self, dt: f32, tx: &mut Tx) -> bool {
        let Some(springs) = self.springs.as_mut() else {
            return false;
        };
        if dt <= 0.0 {
            return false;
        }
        let moved = springs.step(&mut self.positions, dt);
        let finished = springs.finished();
        let resting = springs.held() && moved <= MOVE_EPSILON;
        if finished {
            self.springs = None;
        }
        if !finished && !resting {
            tx.wake_after(FRAME_INTERVAL);
        }
        moved > MOVE_EPSILON || finished
    }

    pub fn view_size_for(&self, pane: usize) -> [f32; 2] {
        self.pane_sizes
            .get(&pane)
            .copied()
            .unwrap_or(self.view_size)
    }

    pub fn set_pane_view_size(&mut self, pane: usize, size: [f32; 2], is_active: bool) {
        if size[0] <= 0.0 || size[1] <= 0.0 {
            return;
        }
        let prev = self.pane_sizes.insert(pane, size);
        if prev == Some(size) && (!is_active || self.view_size == size) {
            return;
        }
        if is_active || self.pane_sizes.len() == 1 {
            self.view_size = size;
        }
        if self.fit_pending && (is_active || self.pane_sizes.len() == 1) {
            self.fit_in(size);
        }
    }

    pub fn set_view_size(&mut self, size: [f32; 2]) {
        if size[0] <= 0.0 || size[1] <= 0.0 || self.view_size == size {
            return;
        }
        self.view_size = size;
        if self.fit_pending {
            self.fit();
        }
    }

    /// Centre and scale the camera so the whole graph fits with a margin. Returns whether the
    /// camera moved. The pane keeps fitting to its size until the user pans or zooms.
    pub fn fit(&mut self) -> bool {
        self.fit_in(self.view_size)
    }

    pub fn fit_in(&mut self, view_size: [f32; 2]) -> bool {
        self.camera_target = None;
        let Some(camera) = self.fit_camera(view_size) else {
            return false;
        };
        let changed = self.camera != camera;
        self.camera = camera;
        changed
    }

    pub fn fit_animated(&mut self, view_size: [f32; 2]) -> bool {
        self.fit_camera(view_size)
            .is_some_and(|camera| self.animate_camera(camera))
    }

    fn fit_camera(&self, view_size: [f32; 2]) -> Option<Camera> {
        let mut min = [f32::MAX; 2];
        let mut max = [f32::MIN; 2];
        for &index in self.cached_visible_slots().iter() {
            let Some(point) = self.positions.get(index) else {
                continue;
            };
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        if min[0] > max[0] {
            return None;
        }
        let [width, height] = view_size;
        let padding = 64.0;
        let extent = [(max[0] - min[0]).max(1.0), (max[1] - min[1]).max(1.0)];
        let scale = ((width - padding * 2.0) / extent[0])
            .min((height - padding * 2.0) / extent[1])
            .clamp(MIN_ZOOM, 1.6);
        Some(Camera {
            scale,
            center: [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
        })
    }

    pub fn focus_node(&mut self, index: usize) -> bool {
        if !self
            .cached_visible_mask()
            .get(index)
            .copied()
            .unwrap_or(false)
        {
            return false;
        }
        let Some(&center) = self.positions.get(index) else {
            return false;
        };
        self.animate_camera(Camera {
            center,
            ..self.camera
        })
    }

    fn animate_camera(&mut self, target: Camera) -> bool {
        self.fit_pending = false;
        let changed = target != self.camera;
        self.camera_target = None;
        if self.sync {
            self.camera = target;
        } else if changed {
            self.camera_start = self.camera;
            self.camera_target = Some(target);
            self.camera_elapsed = 0.0;
            self.engine.wake();
        }
        changed
    }

    fn advance_camera(&mut self, dt: f32, tx: &mut Tx) -> bool {
        let Some(target) = self.camera_target else {
            return false;
        };
        self.camera_elapsed += dt;
        let progress = (self.camera_elapsed / CAMERA_SECONDS).min(1.0);
        if progress >= 1.0 || dt == 0.0 {
            self.camera_target = None;
            self.camera = target;
        } else {
            let blend = 1.0 - (1.0 - progress).powi(3);
            self.camera = Camera {
                center: std::array::from_fn(|axis| {
                    self.camera_start.center[axis]
                        + (target.center[axis] - self.camera_start.center[axis]) * blend
                }),
                scale: self.camera_start.scale + (target.scale - self.camera_start.scale) * blend,
            };
            tx.wake_after(FRAME_INTERVAL);
        }
        true
    }

    fn zoom_animated(&mut self, factor: f32) {
        let mut target = self.camera_target.unwrap_or(self.camera);
        target.scale = (target.scale * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.animate_camera(target);
    }

    /// Where a world point lands in the pane, in points from its top-left.
    pub fn screen(&self, world: [f32; 2]) -> [f32; 2] {
        self.screen_in(world, self.view_size)
    }

    pub fn screen_in(&self, world: [f32; 2], view_size: [f32; 2]) -> [f32; 2] {
        [
            view_size[0] / 2.0 + (world[0] - self.camera.center[0]) * self.camera.scale,
            view_size[1] / 2.0 + (world[1] - self.camera.center[1]) * self.camera.scale,
        ]
    }

    /// The world point under a pane point.
    pub fn world(&self, screen: [f32; 2]) -> [f32; 2] {
        self.world_in(screen, self.view_size)
    }

    pub fn world_in(&self, screen: [f32; 2], view_size: [f32; 2]) -> [f32; 2] {
        [
            self.camera.center[0] + (screen[0] - view_size[0] / 2.0) / self.camera.scale,
            self.camera.center[1] + (screen[1] - view_size[1] / 2.0) / self.camera.scale,
        ]
    }

    /// Zoom by `factor` around `at`, keeping the world point under the pointer in place.
    pub fn zoom(&mut self, factor: f32, at: [f32; 2]) {
        self.zoom_in(factor, at, self.view_size);
    }

    pub fn zoom_in(&mut self, factor: f32, at: [f32; 2], view_size: [f32; 2]) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.camera_target = None;
        let anchor = self.world_in(at, view_size);
        let scale = (self.camera.scale * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.camera.scale = scale;
        self.camera.center = [
            anchor[0] - (at[0] - view_size[0] / 2.0) / scale,
            anchor[1] - (at[1] - view_size[1] / 2.0) / scale,
        ];
        self.fit_pending = false;
    }

    /// Pan by a screen-space delta.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.camera_target = None;
        self.camera.center[0] -= dx / self.camera.scale;
        self.camera.center[1] -= dy / self.camera.scale;
        self.fit_pending = false;
    }

    /// The note under a pane point, preferring the closest dot. Hidden nodes never hit.
    pub fn hit(&self, screen: [f32; 2]) -> Option<usize> {
        self.hit_in(screen, self.view_size)
    }

    pub fn hit_in(&self, screen: [f32; 2], view_size: [f32; 2]) -> Option<usize> {
        if screen
            .into_iter()
            .zip(view_size)
            .any(|(point, limit)| !(0.0..=limit).contains(&point))
        {
            return None;
        }
        let data = self.data.as_ref()?;
        self.ensure_filter_cache();
        let cache = self.filter_cache.borrow();
        let mut grid = self.spatial_grid.borrow_mut();
        let cell_size = layout::spacing(self.scope_len(data.len())).max(32.0);
        grid.rebuild(
            (self.positions_version, cache.version),
            cell_size,
            &self.positions,
            &cache.visible_slots,
        );

        let [x, y] = self.world_in(screen, view_size);
        let reach = (MAX_RADIUS * self.display.node_size + 4.0) / self.camera.scale;
        let (min_x, min_y) = grid.cell([x - reach, y - reach]);
        let (max_x, max_y) = grid.cell([x + reach, y + reach]);
        let mut found = None;
        let mut best = f32::MAX;
        for row in min_y..=max_y {
            for col in min_x..=max_x {
                for index in grid.slots_in((col, row)) {
                    let at = self.screen_in(self.positions[index], view_size);
                    let radius = self.dot_radius(data, index);
                    if !circle_intersects_view(at, radius, view_size) {
                        continue;
                    }
                    let distance = (screen[0] - at[0]).powi(2) + (screen[1] - at[1]).powi(2);
                    if distance <= (radius + 4.0).powi(2)
                        && (distance < best
                            || (distance == best && found.is_some_and(|old| index < old)))
                    {
                        best = distance;
                        found = Some(index);
                    }
                }
            }
        }
        found
    }

    /// The drawn dot, excluding nodes hidden by the filters or outside the canvas.
    #[cfg(test)]
    fn visible_dot_in<'a>(
        &self,
        data: &'a GraphData,
        index: usize,
        filter: &str,
        view_size: [f32; 2],
    ) -> Option<(&'a GraphNode, [f32; 2], f32)> {
        let node = data.nodes.get(index)?;
        if !self.matches(node, filter) {
            return None;
        }
        let at = self.screen_in(*self.positions.get(index)?, view_size);
        let radius = self.dot_radius(data, index);
        circle_intersects_view(at, radius, view_size).then_some((node, at, radius))
    }

    /// Pointer shape over a tab's canvas: a closed hand while a press moves the camera or a
    /// note, a pointing hand over a note the press would grab, and an open hand over empty
    /// canvas, where a drag pans.
    pub fn canvas_cursor(&self, tab: u64) -> Cursor {
        if self
            .press
            .as_ref()
            .is_some_and(|press| press.tab == tab && press.moved)
        {
            Cursor::Grabbing
        } else if self.hovered_tab == Some(tab) && self.hovered.is_some() {
            Cursor::Pointer
        } else {
            Cursor::Grab
        }
    }

    /// Keep the note under a press highlighted without running hit tests during a drag.
    fn hover_at(&self, tab: u64, at: [f32; 2], size: [f32; 2]) -> Option<usize> {
        if let Some(press) = self.press.as_ref().filter(|press| press.tab == tab) {
            return press.grab.map(|(index, _)| index);
        }
        self.hit_in(at, size)
    }

    /// Begin a press at `screen` on tab `tab`: grabs the note under it, or the camera when the
    /// press lands on empty canvas.
    fn begin_press(&mut self, tab: u64, screen: [f32; 2], size: [f32; 2]) {
        let grab = self.hit_in(screen, size).and_then(|index| {
            let pointer = self.world_in(screen, size);
            let at = *self.positions.get(index)?;
            Some((index, [pointer[0] - at[0], pointer[1] - at[1]]))
        });
        self.press = Some(Press {
            tab,
            size,
            center: self.camera.center,
            grab,
            grabbed_start: grab.map(|(index, _)| self.positions[index]),
            travel: 0.0,
            moved: false,
        });
        self.springs = None;
        self.camera_target = None;
    }

    /// Follow a live press: past the click slop the note under the pointer tracks it 1:1, or the
    /// camera pans. Returns whether something moved.
    fn move_press(&mut self, tab: u64, screen: [f32; 2], travel: [f32; 2]) -> bool {
        let Some(press) = self.press.as_ref() else {
            return false;
        };
        if press.tab != tab {
            return false;
        }
        let (grab, size, center, moved_before) =
            (press.grab, press.size, press.center, press.moved);
        let travel_total = press.travel.max(travel[0].hypot(travel[1]));
        let moved = moved_before || travel_total >= DRAG_SLOP;
        if let Some(press) = self.press.as_mut() {
            press.travel = travel_total;
            press.moved = moved;
        }
        if !moved {
            return false;
        }
        self.fit_pending = false;
        let Some((index, offset)) = grab else {
            let scale = self.camera.scale;
            self.camera.center = [center[0] - travel[0] / scale, center[1] - travel[1] / scale];
            return true;
        };
        let pointer = self.world_in(screen, size);
        let pinned = [pointer[0] - offset[0], pointer[1] - offset[1]];
        if !moved_before {
            self.live = None;
            // A late layout snapshot must never overwrite the dot under the pointer.
            if !self.layout_done || self.settle_remaining > 0.0 {
                self.generation += 1;
                self.engine.invalidate(self.generation);
                self.layout_done = true;
                self.target.clear();
                self.settle_remaining = 0.0;
            }
            // Created on the first move, so a click never nudges the neighbourhood.
            self.springs = self
                .data
                .as_deref()
                .and_then(|data| layout::Followers::new(data, &self.positions, index));
        }
        match self.springs.as_mut() {
            Some(springs) => springs.pin(&mut self.positions, pinned),
            // A note without links still moves; only its neighbourhood is missing.
            None => {
                if let Some(at) = self.positions.get_mut(index) {
                    *at = pinned;
                }
            }
        }
        self.positions_moved();
        true
    }

    /// End a live press. Returns the note to open when the press was a click on a note: past
    /// the slop it is a drag and opens nothing, and a cancelled press puts everything back.
    fn end_press(
        &mut self,
        tab: u64,
        screen: [f32; 2],
        travel: [f32; 2],
        cancelled: bool,
    ) -> Option<usize> {
        if self.press.as_ref()?.tab != tab {
            return None;
        }
        let press = self.press.take()?;
        if cancelled {
            if press.moved
                && let Some((index, _)) = press.grab
            {
                if let Some(springs) = self.springs.take() {
                    springs.restore(&mut self.positions);
                } else if let Some(point) = press.grabbed_start {
                    self.positions[index] = point;
                }
                self.positions_moved();
            }
            self.camera.center = press.center;
            return None;
        }
        if press.moved || press.travel.max(travel[0].hypot(travel[1])) >= DRAG_SLOP {
            // The neighbourhood keeps relaxing for a moment where the pointer left it.
            if let Some(springs) = self.springs.as_mut() {
                springs.release();
            }
            return None;
        }
        self.springs = None;
        let pressed = press.grab.map(|(index, _)| index);
        self.hit_in(screen, press.size)
            .filter(|hit| Some(*hit) == pressed)
    }

    /// Forget a press and its relaxation, as a replaced layout must.
    fn drop_press(&mut self) {
        self.press = None;
        self.springs = None;
    }

    fn set_hover(&mut self, tab: u64, hit: Option<usize>) -> bool {
        self.keyboard_node = None;
        let owner = hit.map(|_| tab);
        let changed = self.hovered != hit || self.hovered_tab != owner;
        self.hovered = hit;
        self.hovered_tab = owner;
        if changed {
            self.engine.wake();
        }
        changed
    }

    fn clear_hover(&mut self, tab: u64) {
        if self.hovered_tab == Some(tab) {
            self.set_hover(tab, None);
        }
    }

    fn reset_hover(&mut self) {
        self.hovered = None;
        self.hovered_tab = None;
        self.hover_visual = None;
        self.hover_visual_tab = None;
        self.hover_fade = 0.0;
        self.keyboard_node = None;
    }

    fn advance_hover(&mut self, dt: f32, tx: &mut Tx) -> bool {
        let old = (self.hover_visual, self.hover_visual_tab, self.hover_fade);
        let target = if let Some(index) = self.hovered {
            if self.hover_visual != Some(index) || self.hover_visual_tab != self.hovered_tab {
                self.hover_visual = Some(index);
                self.hover_visual_tab = self.hovered_tab;
                self.hover_fade = 0.0;
            }
            1.0
        } else {
            0.0
        };
        let step = if self.sync || dt == 0.0 {
            1.0
        } else {
            dt / HOVER_SECONDS
        };
        self.hover_fade += (target - self.hover_fade).clamp(-step, step);
        if self.hover_fade == 0.0 && target == 0.0 {
            self.hover_visual = None;
            self.hover_visual_tab = None;
        }
        if self.hover_fade != target {
            tx.wake_after(FRAME_INTERVAL);
        }
        old != (self.hover_visual, self.hover_visual_tab, self.hover_fade)
    }

    fn cycle_node(&mut self, tab: u64, backwards: bool) -> bool {
        let index = {
            let slots = self.cached_visible_slots();
            if slots.is_empty() || self.positions.is_empty() {
                return false;
            }
            let selected = self
                .keyboard_node
                .filter(|&(owner, _)| owner == tab)
                .or_else(|| {
                    self.hovered
                        .zip(self.hovered_tab)
                        .map(|(index, tab)| (tab, index))
                        .filter(|&(owner, _)| owner == tab)
                });
            let next = selected
                .and_then(|(_, index)| slots.binary_search(&index).ok())
                .map_or_else(
                    || if backwards { slots.len() - 1 } else { 0 },
                    |at| (at + if backwards { slots.len() - 1 } else { 1 }) % slots.len(),
                );
            slots[next]
        };
        self.set_hover(tab, Some(index));
        self.keyboard_node = Some((tab, index));
        self.focus_node(index);
        true
    }

    /// Filters within the active scope. `filter` is already normalized.
    fn matches(&self, node: &GraphNode, filter: &str) -> bool {
        if let Some(folder) = &self.folder_filter
            && !folder_holds(&node.folder, folder)
        {
            return false;
        }
        if let Some(tag) = &self.tag_filter
            && !node.tags.iter().any(|known| tag_holds(known, tag))
        {
            return false;
        }
        if !self.show_orphans && node.neighbors.is_empty() {
            return false;
        }
        if !filter.is_empty() && !node.search.contains(filter) {
            return false;
        }
        true
    }

    /// Read-side refresh also catches direct edits to the Rune TextEdit.
    pub(super) fn ensure_filter_cache(&self) {
        if self.filter_cache.borrow().key.as_ref().is_some_and(|key| {
            key.text == self.filter.text
                && key.folder == self.folder_filter
                && key.tag == self.tag_filter
                && key.orphans == self.show_orphans
                && key.scope == self.scope
                && key.revision == self.index_revision
        }) {
            return;
        }

        let mut cache = self.filter_cache.borrow_mut();
        cache.key = Some(FilterKey {
            text: self.filter.text.clone(),
            folder: self.folder_filter.clone(),
            tag: self.tag_filter.clone(),
            orphans: self.show_orphans,
            scope: self.scope,
            revision: self.index_revision,
        });
        cache.version = cache.version.wrapping_add(1);
        cache.visible_mask.clear();
        cache.visible_slots.clear();
        cache.visible_edges.clear();
        cache.visible_edge_count = 0;
        let Some(data) = &self.data else {
            return;
        };
        let filter = normalized_filter(&self.filter.text);
        cache.visible_mask.resize(data.len(), false);
        for index in self.slots(data.len()) {
            if self.matches(&data.nodes[index], &filter) {
                cache.visible_mask[index] = true;
                cache.visible_slots.push(index);
            }
        }
        for (index, &[a, b]) in self.edges(data).iter().enumerate() {
            if cache.visible_mask[a as usize] && cache.visible_mask[b as usize] {
                cache.visible_edges.push(index);
            }
        }
        cache.visible_edge_count = cache.visible_edges.len();
    }

    pub(super) fn cached_visible_slots(&self) -> Ref<'_, [usize]> {
        // Check without an exclusive borrow so callers can hold multiple slices at once.
        self.ensure_filter_cache();
        Ref::map(self.filter_cache.borrow(), |cache| {
            cache.visible_slots.as_slice()
        })
    }

    #[allow(
        dead_code,
        reason = "edge rendering is implemented in the view separately"
    )]
    pub(super) fn cached_visible_edges(&self) -> Ref<'_, [usize]> {
        self.ensure_filter_cache();
        Ref::map(self.filter_cache.borrow(), |cache| {
            cache.visible_edges.as_slice()
        })
    }

    pub(super) fn cached_visible_mask(&self) -> Ref<'_, [bool]> {
        self.ensure_filter_cache();
        Ref::map(self.filter_cache.borrow(), |cache| {
            cache.visible_mask.as_slice()
        })
    }

    pub fn visible_stats(&self) -> (usize, usize) {
        self.ensure_filter_cache();
        let cache = self.filter_cache.borrow();
        (cache.visible_slots.len(), cache.visible_edge_count)
    }

    /// Visible node indices in path order.
    #[allow(dead_code, reason = "owned compatibility accessor")]
    pub fn visible_nodes(&self) -> Vec<usize> {
        self.cached_visible_slots().to_vec()
    }

    pub fn visible_count(&self) -> usize {
        self.visible_stats().0
    }

    fn spacing(&self, data: &GraphData) -> f32 {
        layout::spacing(self.scope_len(data.len())) * self.camera.scale
    }

    fn dot_radius(&self, data: &GraphData, index: usize) -> f32 {
        radius_at_spacing(data, index, self.spacing(data)) * self.display.node_size
    }
}

/// Clip a projected edge before it becomes a GPU segment.
#[allow(
    dead_code,
    reason = "edge rendering is implemented in the view separately"
)]
pub(super) fn clip_segment(
    a: [f32; 2],
    b: [f32; 2],
    size: [f32; 2],
) -> Option<([f32; 2], [f32; 2])> {
    let mut enter = 0.0_f64;
    let mut exit = 1.0_f64;
    for axis in 0..2 {
        if !a[axis].is_finite()
            || !b[axis].is_finite()
            || !size[axis].is_finite()
            || size[axis] < 0.0
        {
            return None;
        }
        let origin = f64::from(a[axis]);
        let delta = f64::from(b[axis]) - origin;
        if delta == 0.0 {
            if !(0.0..=size[axis]).contains(&a[axis]) {
                return None;
            }
        } else {
            let near = -origin / delta;
            let far = (f64::from(size[axis]) - origin) / delta;
            enter = enter.max(near.min(far));
            exit = exit.min(near.max(far));
            if enter > exit {
                return None;
            }
        }
    }
    let point_at = |t| {
        std::array::from_fn(|axis| {
            let origin = f64::from(a[axis]);
            let delta = f64::from(b[axis]) - origin;
            ((origin + delta * t) as f32).clamp(0.0, size[axis])
        })
    };
    Some((point_at(enter), point_at(exit)))
}

/// Divide projected lines into at most eight small AABBs, with no allocation.
#[allow(
    dead_code,
    reason = "edge rendering is implemented in the view separately"
)]
pub(super) fn subdivided_segments(
    a: [f32; 2],
    b: [f32; 2],
    max_aabb_area: f32,
) -> impl Iterator<Item = ([f32; 2], [f32; 2])> {
    let delta = [b[0] - a[0], b[1] - a[1]];
    let area = (delta[0] * delta[1]).abs();
    let pieces = (area / max_aabb_area.max(f32::MIN_POSITIVE))
        .sqrt()
        .ceil()
        .clamp(1.0, 8.0) as u8;
    let point_at = move |index| {
        if index == pieces {
            return b;
        }
        let t = f32::from(index) / f32::from(pieces);
        [a[0] + delta[0] * t, a[1] + delta[1] * t]
    };
    (0..pieces).map(move |index| (point_at(index), point_at(index + 1)))
}

pub(super) fn circle_intersects_view(at: [f32; 2], radius: f32, view_size: [f32; 2]) -> bool {
    let dx = at[0] - at[0].clamp(0.0, view_size[0]);
    let dy = at[1] - at[1].clamp(0.0, view_size[1]);
    dx * dx + dy * dy <= radius * radius
}

/// Pointer gesture on the canvas: dragging a note moves it under the pointer, dragging empty
/// canvas pans the camera, and a press that stays inside the click slop opens the note under it
/// (a modifier opens it in a new tab).
pub(super) fn drag(state: &mut State, pane: usize, tab: u64, drag: &rune::Drag, tx: &mut Tx) {
    let live = canvas_tab(state, pane) == Some(tab);
    let size = state.graph.view_size_for(pane);
    let point = [drag.x, drag.y];
    match drag.phase {
        rune::Phase::Down => {
            if live {
                state.graph.begin_press(tab, point, size);
            }
        }
        rune::Phase::Move => {
            if live && state.graph.move_press(tab, point, [drag.dx, drag.dy]) {
                // Keep frames coming so the neighbourhood eases after the note instead of
                // waiting for the next pointer event.
                if state.graph.springs.is_some() {
                    tx.wake_after(FRAME_INTERVAL);
                }
            }
        }
        rune::Phase::Up => {
            // A press can outlive its canvas when the tab closes mid-gesture: it is always
            // dropped, and only a release on the same live canvas opens the note.
            let open =
                state
                    .graph
                    .end_press(tab, point, [drag.dx, drag.dy], drag.cancelled() || !live);
            if let Some(index) = open {
                state.graph.set_hover(tab, Some(index));
                open_node(state, pane, index, tx);
            }
        }
    }
}

fn canvas_tab(state: &State, pane: usize) -> Option<u64> {
    let tab = state.panes.get(pane)?.active_tab();
    (tab.graph && state.graph.index_revision == Some(state.index_revision)).then_some(tab.id)
}

fn open_node(state: &mut State, pane: usize, index: usize, tx: &mut Tx) -> bool {
    let graph = &state.graph;
    if !graph
        .cached_visible_mask()
        .get(index)
        .copied()
        .unwrap_or(false)
    {
        return false;
    }
    let Some(data) = &graph.data else {
        return false;
    };
    let (Some(node), Some(&point)) = (data.nodes.get(index), graph.positions.get(index)) else {
        return false;
    };
    let size = graph.view_size_for(pane);
    if !circle_intersects_view(
        graph.screen_in(point, size),
        graph.dot_radius(data, index),
        size,
    ) {
        return false;
    }
    let path = node.path.clone();
    let new_tab = tx.mods().cmd || tx.mods().ctrl;
    state.set_active_pane(pane);
    if !new_tab
        && let Some(index) = state.panes[pane]
            .tabs
            .iter()
            .position(|tab| tab.file_path() == Some(&path))
    {
        state.activate_tab(pane, index, tx);
    } else {
        state.open_path(&path, true, tx);
    }
    true
}

pub(super) fn normalized_filter(text: &str) -> String {
    text.trim().to_lowercase()
}

/// A folder filter as written: trimmed, without surrounding slashes, or `None` when empty.
fn normalized_folder(folder: Option<&str>) -> Option<String> {
    let folder = folder?.trim().trim_matches('/');
    (!folder.is_empty()).then(|| folder.to_owned())
}

/// A tag filter as written: trimmed, without its `#`, or `None` when empty.
fn normalized_tag(tag: Option<&str>) -> Option<String> {
    let tag = tag?.trim().trim_start_matches('#').trim_matches('/');
    (!tag.is_empty()).then(|| tag.to_owned())
}

/// Whether `folder`, a note's parent folder, is `wanted` or inside it.
fn folder_holds(folder: &str, wanted: &str) -> bool {
    folder == wanted
        || folder
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `tag`, without `#`, is `wanted` or nested under it, ignoring case.
fn tag_holds(tag: &str, wanted: &str) -> bool {
    let tag = tag.trim_start_matches('#');
    tag.len() >= wanted.len()
        && tag.is_char_boundary(wanted.len())
        && tag[..wanted.len()].eq_ignore_ascii_case(wanted)
        && tag[wanted.len()..].chars().next().is_none_or(|c| c == '/')
}

/// The distinct non-empty folders, each with the index its colour group uses.
fn folder_groups(data: &GraphData) -> BTreeMap<String, usize> {
    let mut groups = BTreeMap::new();
    for node in &data.nodes {
        if node.folder.is_empty() {
            continue;
        }
        let next = groups.len();
        groups.entry(node.folder.clone()).or_insert(next);
    }
    groups
}

/// Radius grows with the square root of the note's degree, up to the size cap.
pub fn node_radius(data: &GraphData, index: usize) -> f32 {
    let degree = data.nodes.get(index).map_or(0, |node| node.neighbors.len());
    (MIN_RADIUS + 1.35 * (degree as f32).sqrt()).min(MAX_RADIUS)
}

/// Radius in points as drawn: the link-count radius, shrunk when a large graph packs notes
/// tighter than their dots at the current zoom, so a ten-thousand-note vault is a texture of
/// dots instead of a solid disc.
#[cfg(test)]
pub fn drawn_radius(data: &GraphData, index: usize, scale: f32) -> f32 {
    radius_at_spacing(data, index, layout::spacing(data.len()) * scale)
}

fn radius_at_spacing(data: &GraphData, index: usize, spacing: f32) -> f32 {
    // Leave room between dots in a dense overview.
    node_radius(data, index).min(spacing * 0.26).max(1.0)
}

/// Label opacity: hidden while notes are packed tight on screen, fading in once they spread
/// apart. Notes per screen area is what matters, so a thirty-note vault labels at its fit zoom
/// and a ten-thousand-note vault needs to be zoomed in first.
#[cfg(test)]
pub fn label_alpha(data: &GraphData, scale: f32) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    alpha_at_spacing(layout::spacing(data.len()) * scale)
}

fn alpha_at_spacing(spacing: f32) -> f32 {
    ((spacing - LABEL_SPACING_MIN) / (LABEL_SPACING_FULL - LABEL_SPACING_MIN)).clamp(0.0, 1.0)
}

/// Colour of a node's dot.
pub fn node_color(
    theme: &Theme,
    graph: &GraphState,
    data: &GraphData,
    index: usize,
    current: Option<&str>,
    hovered: Option<usize>,
) -> Color {
    let node = &data.nodes[index];
    let is_current = current == Some(node.path.as_str());
    if hovered == Some(index) {
        return theme.accent;
    }
    match hovered {
        Some(hover) => {
            let neighbour = data.nodes[hover]
                .neighbors
                .binary_search(&(index as u32))
                .is_ok();
            if is_current {
                theme.accent.alpha(0.55)
            } else if neighbour {
                theme.text_normal
            } else {
                theme.graph_node.alpha(0.22)
            }
        }
        None => {
            if is_current {
                theme.accent
            } else if graph.color_by_folder {
                folder_color(graph.node_group_index(node), theme.dark)
            } else if graph.display.color_mode == GraphColorMode::Tag {
                graph
                    .tag_groups
                    .get(index)
                    .copied()
                    .flatten()
                    .map_or(theme.graph_node, |group| tag_color(group, theme.dark))
            } else {
                theme.graph_node
            }
        }
    }
}

/// A stable colour per folder group. Golden-angle hues keep neighbouring folders apart, and the
/// lightness stays readable on a light and a dark palette.
pub(super) fn folder_color(group: usize, dark: bool) -> Color {
    group_color(group, dark, 0.0)
}

pub(super) fn tag_color(group: usize, dark: bool) -> Color {
    group_color(group, dark, 35.0)
}

fn group_color(group: usize, dark: bool, offset: f32) -> Color {
    const GOLDEN_ANGLE: f32 = 137.50776;
    let hue = (group as f32 * GOLDEN_ANGLE + offset) % 360.0;
    rune::color::oklch(if dark { 0.75 } else { 0.53 }, 0.13, hue)
}

/// Colour of an edge, dimmed unless it touches the hovered node.
pub fn edge_color(theme: &Theme, hovered: Option<usize>, edge: [u32; 2]) -> Color {
    match hovered {
        Some(hover) => {
            let hover = hover as u32;
            if edge[0] == hover || edge[1] == hover {
                theme.accent.alpha(0.74)
            } else {
                theme.graph_edge.alpha(theme.graph_edge.a * 0.22)
            }
        }
        None => theme.graph_edge,
    }
}

/// Focus the graph tab in the active pane, creating it when needed. Returns the pane.
pub fn open(state: &mut State) -> usize {
    let pane = state.active_pane;
    state.graph.set_scope(GraphScope::Global);
    open_in(state, pane);
    pane
}

pub fn open_in(state: &mut State, pane: usize) {
    if pane >= state.panes.len() {
        return;
    }
    state.active_pane = pane;
    state.more_menu = None;
    let active = state.panes[pane].active;
    if let Some(from) = state.panes[pane].tabs[active]
        .file_path()
        .map(str::to_owned)
    {
        state.graph.set_current(Some(from));
    }
    if let Some(existing) = state.panes[pane].tabs.iter().position(|tab| tab.graph) {
        state.panes[pane].active = existing;
    } else if state.panes[pane].tabs[active].note.is_some()
        || !state.panes[pane].tabs[active].history.is_empty()
    {
        let id = state.allocate_tab_id();
        let mut tab = state.new_tab(id);
        tab.graph = true;
        state.panes[pane].tabs.push(tab);
        state.panes[pane].active = state.panes[pane].tabs.len() - 1;
    }
    let active = state.panes[pane].active;
    state.panes[pane].tabs[active].graph = true;
    state.more_menu = None;
    ensure_current(state);
}

/// Key handling for a focused graph canvas. Returns whether the key was consumed.
pub fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(pane) = tx.focused().and_then(pane_of_key) else {
        return false;
    };
    let Some(tab) = canvas_tab(state, pane) else {
        return false;
    };
    if event.mods
        != (Mods {
            shift: event.mods.shift,
            ..Mods::default()
        })
    {
        return false;
    }
    let text = match &event.key {
        Key::Text(text) => text.as_str(),
        _ => "",
    };
    let step = if event.mods.shift || matches!(text, "H" | "J" | "K" | "L") {
        240.0
    } else {
        72.0
    };
    let graph = &mut state.graph;
    let size = graph.view_size_for(pane);
    match (&event.key, text) {
        (Key::Left, _) | (_, "h" | "H") => graph.pan(step, 0.0),
        (Key::Right, _) | (_, "l" | "L") => graph.pan(-step, 0.0),
        (Key::Up, _) | (_, "k" | "K") => graph.pan(0.0, step),
        (Key::Down, _) | (_, "j" | "J") => graph.pan(0.0, -step),
        (_, "+" | "=") => graph.zoom_animated(1.2),
        (_, "-") => graph.zoom_animated(1.0 / 1.2),
        (_, "0") => {
            graph.fit_animated(size);
        }
        (_, "r") => graph.reanimate(),
        (_, "g") => graph.toggle_local(),
        (Key::Tab, _) => return graph.cycle_node(tab, event.mods.shift),
        (Key::Enter, _) => {
            let index = graph
                .keyboard_node
                .filter(|&(owner, _)| owner == tab)
                .map(|(_, index)| index)
                .or_else(|| graph.hovered.filter(|_| graph.hovered_tab == Some(tab)));
            return index.is_some_and(|index| open_node(state, pane, index, tx));
        }
        (Key::Escape, _) if graph.hovered_tab == Some(tab) => graph.clear_hover(tab),
        _ => return false,
    }
    true
}

/// Whether `key` names a graph canvas, and which pane holds it.
pub fn pane_of_key(key: &str) -> Option<usize> {
    let rest = key.strip_prefix("pane:")?;
    let (pane, suffix) = rest.split_once(':')?;
    if suffix != "graph-canvas" {
        return None;
    }
    pane.parse().ok()
}

/// The graph pane's canvas key.
pub fn canvas_key(pane: usize) -> String {
    pane_key(pane, "graph-canvas")
}

/// Focus the graph tab in the active pane on a 1-hop local graph around the open note.
pub fn open_local(state: &mut State) -> usize {
    let pane = state.active_pane;
    let active_note = state
        .panes
        .get(pane)
        .and_then(|p| p.tabs.get(p.active))
        .and_then(|t| t.note.as_ref())
        .map(|note| note.path.clone())
        .or_else(|| state.active_path().map(str::to_owned));
    if let Some(path) = active_note {
        state.graph.set_current(Some(path));
    }
    state.graph.set_scope(GraphScope::Local { depth: 1 });
    open_in(state, pane);
    pane
}

/// The graph's palette and hotkey entries.
pub fn commands() -> Vec<crate::commands::Command> {
    vec![
        crate::commands::Command::new(
            core_config::commands::OPEN_GRAPH,
            "Open graph view",
            |state, tx| {
                let pane = open(state);
                tx.focus(canvas_key(pane), true);
            },
        ),
        crate::commands::Command::new("graph:local", "Open local graph", |state, tx| {
            let pane = open_local(state);
            tx.focus(canvas_key(pane), true);
        }),
    ]
}

fn ensure_current(state: &mut State) -> bool {
    let sync = state.sync_loads();
    state.graph.ensure(state.index_revision, &state.index, sync)
}

/// Refreshes visible graphs after an index change and animates layout snapshots.
pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let panes = state.panes.len();
    state.graph.pane_sizes.retain(|&pane, _| pane < panes);
    if !state.panes.iter().any(|pane| pane.active_tab().graph) {
        return false;
    }
    ensure_current(state) | state.graph.poll(now, tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_vault::VaultPath;
    use rune::{Env, Runtime};

    fn index(notes: &[(&str, &str)]) -> Index {
        let mut index = Index::new();
        for (path, source) in notes {
            index.upsert(VaultPath::new(path).expect("valid path"), source);
        }
        index
    }

    fn slot(data: &GraphData, path: &str) -> usize {
        data.nodes
            .iter()
            .position(|node| node.path == path)
            .unwrap_or_else(|| panic!("{path} is a node"))
    }

    /// A headless window over the fixture vault, indexed and laid out synchronously.
    fn graph_shell() -> Runtime<State> {
        let state = State::open(vec![crate::fixture::root()], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn open_graph(rt: &mut Runtime<State>) {
        rt.update(|state, tx| {
            let pane = open(state);
            tx.focus(canvas_key(pane), true);
        });
        for _ in 0..3 {
            rt.frame(0.0);
        }
        assert!(
            rt.state.graph.layout_done,
            "the fixture graph settles inline"
        );
    }

    fn canvas_rect(rt: &Runtime<State>) -> [f32; 4] {
        rt.presented(&canvas_key(0))
            .expect("the graph canvas is laid out")
            .0
    }

    fn node_window_point(rt: &Runtime<State>, index: usize) -> (f32, f32) {
        let canvas = canvas_rect(rt);
        let at = rt.state.graph.screen(rt.state.graph.positions[index]);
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

    fn link_length(rt: &Runtime<State>, a: usize, b: usize) -> f32 {
        let positions = &rt.state.graph.positions;
        (positions[a][0] - positions[b][0]).hypot(positions[a][1] - positions[b][1])
    }

    /// A canvas point away from every dot, where a drag pans the camera instead of grabbing a
    /// note. Corners of the fitted graph are always empty.
    fn empty_canvas_point(rt: &Runtime<State>) -> (f32, f32) {
        let canvas = canvas_rect(rt);
        let size = [canvas[2], canvas[3]];
        for local in [
            [12.0, 12.0],
            [12.0, size[1] - 12.0],
            [size[0] - 12.0, size[1] - 12.0],
        ] {
            if rt.state.graph.hit_in(local, size).is_none() {
                return (canvas[0] + local[0], canvas[1] + local[1]);
            }
        }
        panic!("no empty canvas point");
    }

    fn active_path(rt: &Runtime<State>) -> String {
        rt.state.active_note().expect("active note").path.clone()
    }

    #[test]
    fn the_graph_keeps_orphans_and_drops_unresolved_and_self_links() {
        let index = index(&[
            (
                "A.md",
                "[[B]] and [[Folder/B|alias]] and [[A]] and [[Missing]] and [[#Heading]]\n",
            ),
            ("Folder/B.md", "No links here.\n"),
            ("C.md", "Orphan.\n"),
        ]);
        let data = GraphData::from_index(&index);
        assert_eq!(data.len(), 3);
        let (a, b, c) = (
            slot(&data, "A.md"),
            slot(&data, "Folder/B.md"),
            slot(&data, "C.md"),
        );
        assert_eq!(
            data.edges,
            vec![[a as u32, b as u32]],
            "one edge per linked pair"
        );
        assert_eq!(data.nodes[a].neighbors, vec![b as u32]);
        assert_eq!(data.nodes[b].neighbors, vec![a as u32]);
        assert!(
            data.nodes[c].neighbors.is_empty(),
            "a note without links is still a node"
        );
        assert_eq!(data.nodes[a].title, "A");
    }

    #[test]
    fn edges_keep_both_link_directions_in_global_and_local_scope() {
        let data = GraphData::from_index(&index(&[
            ("A.md", "[[B]]"),
            ("B.md", "[[A]]"),
            ("C.md", "[[B]]"),
        ]));
        assert_eq!(data.edges, [[0, 1], [1, 2]]);
        assert_eq!(data.edge_dirs, [3, 2]);
        let mut graph = graph_of(data);
        graph.set_current(Some("C.md".to_owned()));
        graph.set_local_depth(1);
        let data = graph.data.as_ref().unwrap();
        assert_eq!(graph.edges(data), [[1, 2]]);
        assert_eq!(graph.edge_dirs(data), [2]);
    }

    #[test]
    fn visibility_cache_tracks_filters_and_edge_endpoints() {
        let mut graph = graph_of(chain());
        assert_eq!(graph.visible_stats(), (4, 3));
        graph.set_folder_filter(Some("A".to_owned()));
        let slots = graph.cached_visible_slots();
        let edges = graph.cached_visible_edges();
        assert_eq!(&*slots, &[1, 2]);
        assert_eq!(&*edges, &[1]);
        assert_eq!(&*graph.cached_visible_mask(), &[false, true, true, false]);
        drop((edges, slots));
        graph.filter = TextEdit::new("no match");
        assert_eq!(graph.visible_stats(), (0, 0));
    }

    #[test]
    fn segments_clip_to_the_viewport_and_keep_direction() {
        let size = [100.0, 50.0];
        assert_eq!(
            clip_segment([-50.0, 25.0], [150.0, 25.0], size),
            Some(([0.0, 25.0], [100.0, 25.0]))
        );
        assert_eq!(
            clip_segment([150.0, 25.0], [-50.0, 25.0], size),
            Some(([100.0, 25.0], [0.0, 25.0]))
        );
        assert_eq!(
            clip_segment([-10.0, 10.0], [10.0, -10.0], size),
            Some(([0.0, 0.0], [0.0, 0.0]))
        );
        assert_eq!(clip_segment([-10.0, 5.0], [5.0, -10.0], size), None);
        assert_eq!(clip_segment([0.0, -1.0], [100.0, -1.0], size), None);
    }

    #[test]
    fn subdivision_keeps_endpoints_and_reduces_diagonal_bounds() {
        let segments: Vec<_> = subdivided_segments([0.0, 0.0], [100.0, 100.0], 625.0).collect();
        assert_eq!(segments.len(), 4);
        assert_eq!(segments[0], ([0.0, 0.0], [25.0, 25.0]));
        assert_eq!(segments[3].1, [100.0, 100.0]);
        assert!(segments.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert_eq!(
            subdivided_segments([0.0, 3.0], [100.0, 3.0], 10.0).count(),
            1
        );
        assert_eq!(
            subdivided_segments([0.0, 0.0], [1000.0, 1000.0], 10.0).count(),
            8
        );
    }

    #[test]
    fn node_radius_grows_with_links_and_stays_in_range() {
        let node = |links: usize| GraphNode {
            path: format!("{links}.md"),
            title: links.to_string(),
            folder: String::new(),
            tags: Vec::new(),
            neighbors: (0..links as u32).collect(),
            search: String::new(),
        };
        let data = GraphData {
            nodes: vec![node(0), node(1), node(9), node(200)],
            ..GraphData::default()
        };
        assert_eq!(node_radius(&data, 0), MIN_RADIUS);
        let one = node_radius(&data, 1);
        assert!(one > MIN_RADIUS && one < node_radius(&data, 2), "{one}");
        assert_eq!(node_radius(&data, 3), MAX_RADIUS);
    }

    #[test]
    fn labels_fade_in_as_notes_spread_apart_on_screen() {
        let data = GraphData {
            nodes: (0..40)
                .map(|index| GraphNode {
                    path: format!("{index}.md"),
                    title: String::new(),
                    folder: String::new(),
                    tags: Vec::new(),
                    neighbors: Vec::new(),
                    search: String::new(),
                })
                .collect(),
            ..GraphData::default()
        };
        assert_eq!(label_alpha(&data, 0.05), 0.0, "too dense to read");
        assert_eq!(label_alpha(&data, 1.5), 1.0, "zoomed in");
        let mid = label_alpha(&data, 0.15);
        assert!(mid > 0.0 && mid < 1.0, "fades in between: {mid}");
        assert_eq!(label_alpha(&GraphData::default(), 1.0), 0.0);
    }

    #[test]
    fn hit_testing_finds_the_nearest_visible_dot() {
        let data = GraphData {
            nodes: vec![
                GraphNode {
                    path: "Near.md".to_owned(),
                    title: "Near".to_owned(),
                    folder: String::new(),
                    tags: Vec::new(),
                    neighbors: vec![1],
                    search: "near near.md".to_owned(),
                },
                GraphNode {
                    path: "Far.md".to_owned(),
                    title: "Far".to_owned(),
                    folder: String::new(),
                    tags: Vec::new(),
                    neighbors: vec![0],
                    search: "far far.md".to_owned(),
                },
            ],
            edges: vec![[0, 1]],
            edge_dirs: vec![1],
        };
        let mut graph = GraphState {
            data: Some(Arc::new(data)),
            positions: vec![[-100.0, 0.0], [100.0, 0.0]],
            view_size: [500.0, 400.0],
            ..GraphState::default()
        };
        graph.camera = Camera {
            scale: 1.0,
            center: [0.0, 0.0],
        };
        assert_eq!(graph.hit([150.0, 200.0]), Some(0));
        assert_eq!(graph.hit([350.0, 200.0]), Some(1));
        assert_eq!(graph.hit([250.0, 40.0]), None, "empty space");
        graph.filter = TextEdit::new("far");
        assert_eq!(graph.hit([150.0, 200.0]), None, "hidden dots never hit");
        assert_eq!(graph.visible_count(), 1);
    }

    #[test]
    fn corner_clipped_dots_fail_circle_rect_visibility_and_hit_testing() {
        let data = GraphData {
            nodes: vec![GraphNode {
                path: "Corner.md".to_owned(),
                title: "Corner".to_owned(),
                folder: String::new(),
                tags: Vec::new(),
                neighbors: Vec::new(),
                search: "corner corner.md".to_owned(),
            }],
            ..GraphData::default()
        };
        let radius = drawn_radius(&data, 0, 1.0);
        let size = [500.0, 400.0];
        // Center is within `radius` on each axis independently, but distance to corner
        // (500, 400) is `sqrt(0.9^2 + 0.9^2) * radius > radius`, so the circle misses the view.
        let mut graph = GraphState {
            data: Some(Arc::new(data)),
            positions: vec![[size[0] / 2.0 + 0.9 * radius, size[1] / 2.0 + 0.9 * radius]],
            view_size: size,
            ..GraphState::default()
        };
        graph.camera = Camera {
            scale: 1.0,
            center: [0.0, 0.0],
        };
        assert!(
            graph
                .visible_dot_in(graph.data.as_ref().unwrap(), 0, "", size)
                .is_none()
        );
        assert_eq!(graph.hit_in([size[0] - 0.5, size[1] - 0.5], size), None);
    }

    #[test]
    fn tab_cycles_visible_nodes_and_enter_opens_the_highlighted_note() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        rt.update(|state, _| state.graph.filter = TextEdit::new("pitches/"));
        rt.frame(0.0);
        let slots = rt.state.graph.visible_nodes();
        assert!(slots.len() >= 2);
        let last = *slots.last().unwrap();
        for (shift, expected) in [(false, slots[0]), (true, last)] {
            rt.key(KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift,
                    ..Mods::default()
                },
            });
            rt.frame(0.0);
            assert_eq!(rt.state.graph.hovered, Some(expected));
            assert_eq!(
                rt.state.graph.camera.center,
                rt.state.graph.positions[expected]
            );
        }
        let path = rt.state.graph.data.as_ref().unwrap().nodes[last]
            .path
            .clone();
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(active_path(&rt), path);
    }

    #[test]
    fn live_layout_cools_and_reheats_from_the_displayed_positions() {
        let mut graph = graph_of(chain());
        graph.start_layout(false);
        let initial = graph.positions.clone();
        let mut tx = Tx::default();
        for step in 0..=layout::planned_iterations(initial.len()) {
            graph.poll(step as f64 / 60.0, &mut tx);
        }
        assert!(graph.layout_done);
        let settled = graph.positions.clone();
        assert_ne!(settled, initial);
        assert!(!graph.poll(3.0, &mut tx));
        graph.set_repel_force(30.0);
        assert_eq!(graph.forces.repel_force, 20.0);
        assert_eq!(graph.positions, settled);
        assert!(graph.poll(3.016, &mut tx));
        assert_ne!(graph.positions, settled);
    }

    #[test]
    fn graph_keys_are_namespaced_to_their_pane() {
        assert_eq!(pane_of_key("pane:2:graph-canvas"), Some(2));
        assert_eq!(pane_of_key("pane:0:note-content"), None);
        assert_eq!(pane_of_key("ribbon-graph"), None);
        assert_eq!(canvas_key(1), "pane:1:graph-canvas");
    }

    #[test]
    fn zoom_keeps_the_anchor_under_the_pointer() {
        let mut graph = GraphState {
            view_size: [600.0, 400.0],
            ..GraphState::default()
        };
        graph.camera = Camera {
            scale: 1.0,
            center: [0.0, 0.0],
        };
        let at = [420.0, 140.0];
        let before = graph.world(at);
        graph.zoom(2.0, at);
        let after = graph.world(at);
        assert!((before[0] - after[0]).abs() < 1.0e-3);
        assert!((before[1] - after[1]).abs() < 1.0e-3);
        graph.zoom(100.0, at);
        assert_eq!(graph.camera.scale, MAX_ZOOM);
    }

    #[test]
    fn dragging_a_note_moves_it_in_world_space_and_does_not_open_it() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let index = node_named(&rt, "Welcome");
        let before = rt.state.graph.positions[index];
        let scale = rt.state.graph.camera.scale;
        let (x, y) = node_window_point(&rt, index);

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 80.0, y + 30.0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x + 80.0, y + 30.0);
        rt.frame(0.0);

        let after = rt.state.graph.positions[index];
        assert!(
            (after[0] - before[0] - 80.0 / scale).abs() < 1.0,
            "the note follows the pointer across: {before:?} -> {after:?}"
        );
        assert!(
            (after[1] - before[1] - 30.0 / scale).abs() < 1.0,
            "the note follows the pointer down: {before:?} -> {after:?}"
        );
        assert!(
            rt.state.panes[0].active_tab().graph,
            "a drag never opens the note"
        );
    }

    #[test]
    fn a_dragged_note_pulls_its_neighbour_while_the_vault_stays_put() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let index = node_named(&rt, "Welcome");
        let data = rt.state.graph.data.clone().expect("graph data");
        let neighbor = data.nodes[index].neighbors[0] as usize;
        let untouched = rt.state.graph.positions.clone();
        // Outside the local set the drag relaxes: neither the note nor one of its links.
        let unrelated = (0..data.len())
            .rfind(|other| {
                *other != index && !data.nodes[index].neighbors.contains(&(*other as u32))
            })
            .expect("an unrelated note");
        let before_gap = link_length(&rt, index, neighbor);
        let (x, y) = node_window_point(&rt, index);

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 140.0, y + 60.0);
        rt.frame(0.0);
        let stretched = link_length(&rt, index, neighbor);
        assert!(
            stretched > before_gap + 1.0,
            "the drag stretches the link: {before_gap} -> {stretched}"
        );
        assert_eq!(
            rt.state.graph.positions[neighbor], untouched[neighbor],
            "the neighbour waits for the frame that relaxes it"
        );

        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let eased = link_length(&rt, index, neighbor);
        assert!(
            eased < stretched - 1.0,
            "the neighbour eases after the dragged note: {stretched} -> {eased}"
        );
        assert_eq!(
            rt.state.graph.positions[unrelated], untouched[unrelated],
            "the rest of the vault keeps its arrangement"
        );

        let dropped = rt.state.graph.positions[index];
        rt.pointer_up(x + 140.0, y + 60.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let after = rt.state.graph.positions[index];
        assert!(
            (after[0] - dropped[0]).hypot(after[1] - dropped[1]) < 0.5,
            "a dropped note stays where it was let go: {dropped:?} -> {after:?}"
        );
        assert!(rt.state.panes[0].active_tab().graph);
    }

    #[test]
    fn clicking_a_note_inside_the_slop_opens_it() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let index = node_named(&rt, "Pitches/Self-hosting");
        let path = rt.state.graph.data.as_ref().expect("data").nodes[index]
            .path
            .clone();
        let (x, y) = node_window_point(&rt, index);

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 2.0, y);
        rt.frame(0.0);
        rt.pointer_up(x + 2.0, y);
        for _ in 0..4 {
            rt.frame(0.0);
        }

        assert!(
            !rt.state.panes[0].active_tab().graph,
            "a click activates the note"
        );
        assert_eq!(active_path(&rt), path);
    }

    #[test]
    fn a_cancelled_drag_puts_the_note_back_and_opens_nothing() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let index = node_named(&rt, "Welcome");
        let data = rt.state.graph.data.clone().expect("graph data");
        let neighbor = data.nodes[index].neighbors[0] as usize;
        let before = rt.state.graph.positions[index];
        let before_neighbor = rt.state.graph.positions[neighbor];
        let (x, y) = node_window_point(&rt, index);

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 90.0, y + 30.0);
        rt.frame(1.0 / 60.0);
        rt.cancel_pointer();
        rt.frame(1.0 / 60.0);

        assert_eq!(
            rt.state.graph.positions[index], before,
            "a cancelled drag puts the note back"
        );
        assert_eq!(
            rt.state.graph.positions[neighbor], before_neighbor,
            "and its neighbour with it"
        );
        assert!(rt.state.panes[0].active_tab().graph);
    }

    #[test]
    fn dragging_empty_canvas_pans_the_camera_and_leaves_notes_alone() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let (x, y) = empty_canvas_point(&rt);
        let center = rt.state.graph.camera.center;
        let scale = rt.state.graph.camera.scale;
        let positions = rt.state.graph.positions.clone();

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 60.0, y + 24.0);
        rt.frame(0.0);
        rt.pointer_up(x + 60.0, y + 24.0);
        rt.frame(0.0);

        let after = rt.state.graph.camera.center;
        assert!(
            (after[0] - (center[0] - 60.0 / scale)).abs() < 0.5,
            "the camera pans right: {center:?} -> {after:?}"
        );
        assert!(
            (after[1] - (center[1] - 24.0 / scale)).abs() < 0.5,
            "the camera pans down: {center:?} -> {after:?}"
        );
        assert_eq!(rt.state.graph.positions, positions, "panning moves no note");
        assert!(rt.state.panes[0].active_tab().graph);
    }

    #[test]
    fn the_canvas_cursor_follows_hover_and_drag() {
        let mut rt = graph_shell();
        open_graph(&mut rt);
        let index = node_named(&rt, "Welcome");
        let (x, y) = node_window_point(&rt, index);

        rt.pointer_move(x, y);
        rt.frame(0.0);
        assert_eq!(rt.cursor(), Cursor::Pointer, "a note is a click target");

        rt.pointer_down(x, y);
        rt.frame(0.0);
        rt.pointer_move(x + 40.0, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.cursor(), Cursor::Grabbing, "a drag holds the note");
        rt.pointer_up(x + 40.0, y);
        rt.frame(0.0);

        let (empty_x, empty_y) = empty_canvas_point(&rt);
        rt.pointer_move(empty_x, empty_y);
        rt.frame(0.0);
        assert_eq!(rt.cursor(), Cursor::Grab, "empty canvas offers a pan");

        rt.pointer_down(empty_x, empty_y);
        rt.frame(0.0);
        rt.pointer_move(empty_x + 30.0, empty_y);
        rt.frame(0.0);
        assert_eq!(rt.cursor(), Cursor::Grabbing, "panning holds the canvas");
    }

    #[test]
    #[ignore = "benchmark: cargo test -p margen --release ten_thousand -- --ignored --nocapture"]
    fn ten_thousand_notes_settle_in_bounded_time() {
        use crate::theme::Theme;
        use std::time::{Duration, Instant};

        let count = 10_000usize;
        let mut pairs = BTreeSet::new();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for from in 0..count as u32 {
            for _ in 0..4 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let to = ((seed >> 33) as usize % count) as u32;
                if to != from {
                    pairs.insert((from.min(to), from.max(to)));
                }
            }
        }
        let edges: Vec<[u32; 2]> = pairs.into_iter().map(|(a, b)| [a, b]).collect();
        let mut nodes = vec![
            GraphNode {
                path: String::new(),
                title: String::new(),
                folder: String::new(),
                tags: Vec::new(),
                neighbors: Vec::new(),
                search: String::new(),
            };
            count
        ];
        for [a, b] in &edges {
            nodes[*a as usize].neighbors.push(*b);
            nodes[*b as usize].neighbors.push(*a);
        }
        for (index, node) in nodes.iter_mut().enumerate() {
            node.path = format!("Notes/{index}.md");
            node.title = format!("Note {index}");
        }
        let data = GraphData {
            nodes,
            edge_dirs: vec![1; edges.len()],
            edges,
        };

        let start = Instant::now();
        let mut positions = layout::spiral(count);
        let mut ticks = 0;
        layout::settle(
            &mut positions,
            &data.edges,
            layout::planned_iterations(count),
            |_, done| {
                ticks += 1;
                assert!(ticks <= 16 || done);
            },
        );
        let layout_time = start.elapsed();
        let spread = positions
            .iter()
            .map(|p| p[0].hypot(p[1]))
            .fold(0.0_f32, f32::max);
        assert!(positions.iter().all(|point| point[0].is_finite()));
        assert!(
            layout_time < Duration::from_secs(10),
            "layout took {layout_time:?}"
        );

        let mut graph = GraphState {
            positions,
            view_size: DEFAULT_VIEW,
            pane_sizes: BTreeMap::new(),
            ..GraphState::default()
        };
        graph.data = Some(Arc::new(data));
        graph.fit();
        let start = Instant::now();
        let shape = view::shape(&Theme::obsidian_dark(), &graph, 0);
        let shape_time = start.elapsed();
        eprintln!(
            "10k: layout {:?} ({ticks} ticks), shape {:?} ({} ops), radial spread {spread:.1}, scale {}",
            layout_time,
            shape_time,
            shape.ops.len(),
            graph.camera.scale
        );
        assert!(!shape.ops.is_empty());
    }

    /// A chain of four notes, `Root - A/One - A/B/Two - C/Three`, with the folders each lives in.
    fn chain() -> GraphData {
        let node = |path: &str, folder: &str, neighbors: Vec<u32>| GraphNode {
            path: path.to_owned(),
            title: path.to_owned(),
            folder: folder.to_owned(),
            tags: Vec::new(),
            neighbors,
            search: String::new(),
        };
        GraphData {
            nodes: vec![
                node("Root.md", "", vec![1]),
                node("A/One.md", "A", vec![0, 2]),
                node("A/B/Two.md", "A/B", vec![1, 3]),
                node("C/Three.md", "C", vec![2]),
            ],
            edges: vec![[0, 1], [1, 2], [2, 3]],
            edge_dirs: vec![1, 2, 3],
        }
    }

    fn graph_of(data: GraphData) -> GraphState {
        let mut graph = GraphState::default();
        graph.set_data(Arc::new(data));
        graph
    }

    fn local_graph(depth: u8, current: &str) -> GraphState {
        let mut graph = graph_of(chain());
        graph.set_current(Some(current.to_owned()));
        graph.set_scope(GraphScope::Local { depth });
        graph
    }

    #[test]
    fn a_local_scope_shows_one_or_two_links_around_the_current_note() {
        assert_eq!(local_graph(1, "A/One.md").visible_nodes(), vec![0, 1, 2]);
        assert_eq!(
            local_graph(2, "A/One.md").visible_nodes(),
            vec![0, 1, 2, 3],
            "two hops reach the far end of the chain"
        );
        assert!(
            local_graph(1, "Missing.md").visible_nodes().is_empty(),
            "a note that is not in the topology shows nothing"
        );
    }

    #[test]
    fn a_local_graph_lays_out_only_its_neighbourhood() {
        let mut graph = local_graph(1, "Root.md");
        graph.positions = vec![[60_000.0, 90_000.0]; 4];
        graph.start_layout(true);
        assert_eq!(graph.positions[2..], [[60_000.0, 90_000.0]; 2]);
        for index in graph.visible_nodes() {
            let at = graph.screen(graph.positions[index]);
            assert_eq!(graph.hit(at), Some(index));
        }
        graph.set_folder_filter(Some("A".to_owned()));
        graph.fit();
        assert_eq!(graph.camera.center, graph.positions[1]);
    }

    #[test]
    fn the_latest_layout_snapshot_does_not_refit_after_a_pan() {
        let mut graph = graph_of(chain());
        graph.positions = layout::spiral(4);
        graph.pan(100.0, 40.0);
        let camera = graph.camera;
        let mut tx = Tx::default();
        for offset in [10.0, 20.0] {
            assert!(
                graph
                    .engine
                    .deliver(graph.generation, || LayoutMessage::Positions {
                        generation: graph.generation,
                        positions: vec![[offset, offset]; 4],
                        done: offset == 20.0,
                    })
            );
        }
        graph.poll(0.0, &mut tx);
        graph.poll(0.1, &mut tx);
        assert!(graph.layout_done);
        assert_eq!(graph.positions, [[20.0, 20.0]; 4]);
        assert_eq!(graph.camera, camera);
    }

    #[test]
    fn a_local_depth_is_clamped_to_one_or_two_hops() {
        let mut graph = local_graph(1, "Root.md");
        assert_eq!(graph.scope, GraphScope::Local { depth: 1 });
        graph.set_local_depth(0);
        assert_eq!(graph.scope, GraphScope::Local { depth: 1 });
        assert_eq!(graph.visible_nodes(), vec![0, 1]);
        graph.set_local_depth(9);
        assert_eq!(graph.scope, GraphScope::Local { depth: 2 });
        assert_eq!(graph.visible_nodes(), vec![0, 1, 2]);
        graph.set_scope(GraphScope::Local { depth: 0 });
        assert_eq!(graph.scope, GraphScope::Local { depth: 1 });
    }

    #[test]
    fn toggling_local_goes_global_and_back_to_one_hop() {
        let mut graph = graph_of(chain());
        graph.set_current(Some("A/B/Two.md".to_owned()));
        assert_eq!(graph.scope, GraphScope::Global);
        assert_eq!(graph.visible_nodes(), vec![0, 1, 2, 3]);
        graph.toggle_local();
        assert_eq!(graph.scope, GraphScope::Local { depth: 1 });
        assert_eq!(graph.visible_nodes(), vec![1, 2, 3]);
        graph.toggle_local();
        assert_eq!(graph.scope, GraphScope::Global);
        assert_eq!(graph.visible_nodes(), vec![0, 1, 2, 3]);
    }

    #[test]
    fn changing_the_current_note_rebuilds_the_local_neighbourhood() {
        let mut graph = local_graph(1, "A/One.md");
        assert_eq!(graph.visible_nodes(), vec![0, 1, 2]);
        graph.set_current(Some("C/Three.md".to_owned()));
        assert_eq!(graph.visible_nodes(), vec![2, 3]);
    }

    #[test]
    fn seeding_a_new_topology_keeps_the_local_scope_in_sync() {
        let mut graph = GraphState::default();
        graph.set_current(Some("A/One.md".to_owned()));
        graph.set_scope(GraphScope::Local { depth: 1 });
        assert!(
            graph.visible_nodes().is_empty(),
            "the neighbourhood needs a topology"
        );
        graph.seed(1, chain(), false);
        assert_eq!(graph.visible_nodes(), vec![0, 1, 2]);
        graph.seed(2, chain(), true);
        assert!(
            graph.visible_nodes().is_empty(),
            "a new vault clears the note the local graph was built around"
        );
    }

    #[test]
    fn the_folder_filter_keeps_a_folder_and_its_subfolders() {
        let mut graph = graph_of(chain());
        graph.set_folder_filter(Some("A/".to_owned()));
        assert_eq!(graph.folder_filter.as_deref(), Some("A"));
        assert_eq!(graph.visible_nodes(), vec![1, 2]);
        graph.set_folder_filter(Some("A/B".to_owned()));
        assert_eq!(graph.visible_nodes(), vec![2]);
        graph.set_folder_filter(Some("  ".to_owned()));
        assert_eq!(graph.folder_filter, None);
        assert_eq!(graph.visible_count(), 4);
        assert_eq!(graph.available_folders(), ["A", "A/B", "C"]);
    }

    #[test]
    fn the_tag_filter_keeps_notes_with_the_tag_or_a_nested_one() {
        let data = GraphData::from_index(&index(&[
            ("Cells.md", "#bio/cells\n"),
            ("Other.md", "#chem\n"),
            ("Plants.md", "#Bio\n"),
        ]));
        let mut graph = graph_of(data);
        assert_eq!(graph.available_tags(), ["Bio", "bio/cells", "chem"]);
        graph.set_tag_filter(Some("#bio".to_owned()));
        assert_eq!(graph.tag_filter.as_deref(), Some("bio"));
        assert_eq!(graph.visible_nodes(), vec![0, 2], "nested tags match too");
        graph.set_tag_filter(Some("#cells".to_owned()));
        assert!(
            graph.visible_nodes().is_empty(),
            "a tag must start the match"
        );
        graph.set_tag_filter(None);
        assert_eq!(graph.visible_count(), 3);
    }

    #[test]
    fn folder_groups_are_distinct_and_the_root_gets_its_own() {
        let graph = graph_of(chain());
        let data = graph.data.as_ref().expect("data");
        let groups: Vec<usize> = data
            .nodes
            .iter()
            .map(|node| graph.node_group_index(node))
            .collect();
        assert_eq!(groups, vec![3, 0, 1, 2], "one index per folder, root last");
        assert_eq!(graph.available_folders(), ["A", "A/B", "C"]);
    }

    #[test]
    fn coloring_by_folder_keeps_the_current_note_and_hover_distinct() {
        let theme = Theme::obsidian_dark();
        let mut graph = graph_of(chain());
        let data = graph.data.clone().expect("data");
        let plain = node_color(&theme, &graph, &data, 1, None, None);
        assert_eq!(plain, theme.graph_node);
        graph.toggle_color_by_folder();
        let one = node_color(&theme, &graph, &data, 1, None, None);
        let two = node_color(&theme, &graph, &data, 2, None, None);
        assert_ne!(one, theme.graph_node, "a folder has its own colour");
        assert_ne!(one, two, "two folders differ");
        assert_eq!(
            node_color(&theme, &graph, &data, 1, Some("A/One.md"), None),
            theme.accent
        );
        assert_eq!(
            node_color(&theme, &graph, &data, 3, None, Some(3)),
            theme.accent
        );
    }
}
