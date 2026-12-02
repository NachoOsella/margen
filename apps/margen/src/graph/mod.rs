//! The graph view: notes as nodes, resolved wiki links as edges, drawn in a pane.
//!
//! Data comes from [`core_index::Index`]: every indexed note is a node (orphans included) and a
//! link that resolves to another note is an edge. Unresolved links and self links are dropped.
//! Layout runs on Rune's task threads (see [`GraphEngine`]); the pane draws the positions that
//! come back and animates between snapshots, so opening a large vault never blocks the window.

mod layout;
mod view;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_index::Index;
use rune::{Color, Cursor, Key, KeyEvent, Mods, TextEdit, TextStyle, Tx, Waker, task};

use crate::theme::Theme;
use crate::{State, pane_key};

pub use view::view;

/// Nodes smaller than this many points radius would vanish at a glance.
const MIN_RADIUS: f32 = 3.0;
/// The busiest notes stop growing here, so one hub cannot dwarf the graph.
const MAX_RADIUS: f32 = 10.0;
/// Screen spacing between notes at which labels start fading in.
const LABEL_SPACING_MIN: f32 = 18.0;
/// Labels go fully opaque once notes sit this far apart on screen.
const LABEL_SPACING_FULL: f32 = 30.0;
/// Most labels drawn at once; hovered nodes and their neighbours are always labelled.
const LABEL_LIMIT: usize = 160;
/// Graphs larger than this do not animate between layout snapshots: rebuilding ten thousand
/// nodes every frame would cost more than the settle shows.
const ANIMATE_LIMIT: usize = 1500;
/// Seconds an animated settle takes between snapshots.
const SETTLE_SECONDS: f32 = 0.22;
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
    /// Indices of linked notes, ascending.
    pub neighbors: Vec<u32>,
    /// Lowercased title and path, for the "Search files" filter.
    search: String,
}

/// The global graph: every indexed note, plus one edge per linked pair.
#[derive(Clone, Debug, Default)]
pub struct GraphData {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<[u32; 2]>,
}

impl GraphData {
    pub fn from_index(index: &Index) -> Self {
        let mut nodes: Vec<GraphNode> = index
            .notes()
            .map(|note| GraphNode {
                path: note.path.as_str().to_owned(),
                title: note.title.clone(),
                neighbors: Vec::new(),
                search: format!("{} {}", note.title, note.path.as_str()).to_lowercase(),
            })
            .collect();
        let mut positions = HashMap::with_capacity(nodes.len());
        for (slot, node) in nodes.iter().enumerate() {
            positions.insert(node.path.clone(), slot as u32);
        }

        let mut pairs = BTreeSet::new();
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
                    pairs.insert((from.min(to), from.max(to)));
                }
            }
        }
        let edges: Vec<[u32; 2]> = pairs.into_iter().map(|(from, to)| [from, to]).collect();
        for [from, to] in &edges {
            nodes[*from as usize].neighbors.push(*to);
            nodes[*to as usize].neighbors.push(*from);
        }
        Self { nodes, edges }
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
    messages: Vec<LayoutMessage>,
}

impl GraphEngine {
    pub fn set_waker(&self, waker: Waker) {
        let pending = {
            let mut inner = self.inner.lock().unwrap();
            inner.waker = Some(waker);
            !inner.messages.is_empty()
        };
        if pending {
            self.wake();
        }
    }

    fn invalidate(&self, generation: u64) {
        let mut inner = self.inner.lock().unwrap();
        inner.generation = generation;
        inner.messages.clear();
    }

    fn build_topology(&self, generation: u64, index: Arc<Index>) -> bool {
        let engine = self.clone();
        task::spawn("margen-graph-topology", move || {
            let data = Arc::new(GraphData::from_index(&index));
            engine.deliver(generation, || LayoutMessage::Topology(data));
        })
        .is_ok()
    }

    /// Start settling `positions` on a task thread. Older batches are dropped when they land.
    fn start(&self, generation: u64, data: Arc<GraphData>, positions: Vec<[f32; 2]>) {
        let engine = self.clone();
        let iterations = layout::planned_iterations(positions.len());
        let initial = layout::spiral(positions.len());
        self.invalidate(generation);
        let fallback = engine.clone();
        let spawned = task::spawn("margen-graph", move || {
            let mut positions = positions;
            layout::settle(&mut positions, &data.edges, iterations, |points, done| {
                engine.deliver_positions(generation, points, done)
            });
        });
        if spawned.is_err() {
            // Layout is derived data: without a task thread the spiral still draws something.
            fallback.deliver_positions(generation, &initial, true);
        }
    }

    pub fn take(&self) -> Vec<LayoutMessage> {
        std::mem::take(&mut self.inner.lock().unwrap().messages)
    }

    fn deliver_positions(&self, generation: u64, positions: &[[f32; 2]], done: bool) {
        self.deliver(generation, || LayoutMessage::Positions {
            generation,
            positions: positions.to_vec(),
            done,
        });
    }

    fn deliver(&self, generation: u64, message: impl FnOnce() -> LayoutMessage) {
        let waker = {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                return;
            }
            inner.messages.push(message());
            inner.waker.clone()
        };
        if let Some(waker) = waker {
            waker();
        }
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
    /// Pointer travel so far, in points.
    travel: f32,
    /// Whether the press passed the click slop and is moving a note or the camera.
    moved: bool,
}

/// Everything the graph tab keeps: the topology, the settled positions, the camera and filters.
pub struct GraphState {
    /// Topology built off the UI thread with the vault index.
    pub data: Option<Arc<GraphData>>,
    /// World positions being drawn.
    pub positions: Vec<[f32; 2]>,
    from: Vec<[f32; 2]>,
    to: Vec<[f32; 2]>,
    settle: f32,
    pub camera: Camera,
    /// The note the graph was opened from: its dot takes the accent colour.
    pub current: Option<String>,
    pub hovered: Option<usize>,
    hovered_tab: Option<u64>,
    /// "Search files" text.
    pub filter: TextEdit,
    /// Whether notes without links are shown.
    pub show_orphans: bool,
    /// Pane size in points, reported by the canvas layout.
    pub view_size: [f32; 2],
    pane_sizes: BTreeMap<usize, [f32; 2]>,
    fit_pending: bool,
    index_revision: Option<u64>,
    generation: u64,
    pub layout_done: bool,
    /// Snapshots received for the running layout, out of `layout::TICKS`, for the progress label.
    pub layout_ticks: usize,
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
            from: Vec::new(),
            to: Vec::new(),
            settle: 1.0,
            camera: Camera::default(),
            current: None,
            hovered: None,
            hovered_tab: None,
            filter: TextEdit::new(""),
            show_orphans: true,
            view_size: DEFAULT_VIEW,
            pane_sizes: BTreeMap::new(),
            fit_pending: true,
            index_revision: None,
            generation: 0,
            layout_done: false,
            layout_ticks: 0,
            press: None,
            springs: None,
            clock: None,
            engine: GraphEngine::default(),
        }
    }
}

impl GraphState {
    /// Layout progress in percent, for the label shown while the task thread settles.
    pub fn layout_percent(&self) -> usize {
        (self.layout_ticks * 100 / layout::TICKS).min(99)
    }

    pub fn set_engine_waker(&self, waker: Waker) {
        self.engine.set_waker(waker);
    }

    /// Seed topology already built by the vault loader. Layout runs only for a visible graph.
    pub fn seed(&mut self, revision: u64, data: GraphData, new_vault: bool) {
        self.invalidate(revision);
        self.data = Some(Arc::new(data));
        if new_vault {
            self.current = None;
            self.filter = TextEdit::new("");
            self.camera = Camera::default();
        }
    }

    fn invalidate(&mut self, revision: u64) {
        self.index_revision = Some(revision);
        self.data = None;
        self.positions.clear();
        self.from.clear();
        self.to.clear();
        self.settle = 1.0;
        self.layout_done = false;
        self.layout_ticks = 0;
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
            self.data = Some(Arc::new(GraphData::from_index(index)));
            self.start_layout(sync);
            return true;
        }
        if self
            .data
            .as_ref()
            .is_some_and(|data| self.positions.len() != data.len())
        {
            self.start_layout(sync);
            return true;
        }
        false
    }

    fn start_layout(&mut self, sync: bool) {
        // A fresh spiral has nothing in common with the notes a press was holding.
        self.drop_press();
        let Some(data) = &self.data else {
            return;
        };
        let nodes = data.nodes.len();
        self.generation += 1;
        self.layout_done = false;
        self.layout_ticks = 0;
        self.positions = layout::spiral(nodes);
        self.settle = 1.0;
        self.fit_pending = true;
        if nodes == 0 {
            self.layout_done = true;
        } else if sync {
            // Headless snapshots and tests settle inline: there is no window to keep responsive,
            // and a snapshot must contain the finished layout.
            let mut positions = self.positions.clone();
            layout::settle(
                &mut positions,
                &data.edges,
                layout::planned_iterations(nodes),
                |_, _| {},
            );
            self.positions = positions;
            self.from = self.positions.clone();
            self.to = self.positions.clone();
            self.layout_done = true;
            self.fit();
        } else {
            self.from.clear();
            self.to.clear();
            self.engine
                .start(self.generation, Arc::clone(data), self.positions.clone());
        }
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
        for message in self.engine.take() {
            let (generation, positions, done) = match message {
                LayoutMessage::Topology(data) => {
                    self.data = Some(data);
                    self.start_layout(false);
                    changed = true;
                    continue;
                }
                LayoutMessage::Positions {
                    generation,
                    positions,
                    done,
                } => (generation, positions, done),
            };
            if generation != self.generation {
                continue;
            }
            let Some(data) = &self.data else {
                continue;
            };
            if positions.len() != data.len() {
                continue;
            }
            self.layout_done = done;
            self.layout_ticks += 1;
            if done {
                self.fit_pending = true;
            }
            self.from = std::mem::take(&mut self.positions);
            if self.from.len() != positions.len() {
                self.from = vec![[0.0; 2]; positions.len()];
            }
            self.to = positions;
            self.settle = 0.0;
            changed = true;
        }
        if self.settle < 1.0 {
            if self.to.len() > ANIMATE_LIMIT {
                self.positions = std::mem::take(&mut self.to);
                self.settle = 1.0;
            } else {
                self.settle = (self.settle + dt / SETTLE_SECONDS).clamp(0.0, 1.0);
                let t = ease(self.settle);
                let mut next = Vec::with_capacity(self.to.len());
                for (index, target) in self.to.iter().enumerate() {
                    let start = self.from.get(index).copied().unwrap_or(*target);
                    next.push([
                        start[0] + (target[0] - start[0]) * t,
                        start[1] + (target[1] - start[1]) * t,
                    ]);
                }
                self.positions = next;
                if self.settle < 1.0 {
                    tx.wake_after(Duration::ZERO);
                }
            }
            changed = true;
        }
        if self.settle >= 1.0
            && self.fit_pending
            && self.press.is_none()
            && !self.positions.is_empty()
        {
            changed |= self.fit();
        }
        changed |= self.relax(dt, tx);
        changed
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
            tx.wake_after(Duration::ZERO);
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
        if self.positions.is_empty() {
            return false;
        }
        let mut min = [f32::MAX; 2];
        let mut max = [f32::MIN; 2];
        for point in &self.positions {
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        let [width, height] = view_size;
        let padding = 64.0;
        let extent = [(max[0] - min[0]).max(1.0), (max[1] - min[1]).max(1.0)];
        let scale = ((width - padding * 2.0) / extent[0])
            .min((height - padding * 2.0) / extent[1])
            .clamp(MIN_ZOOM, 1.6);
        let camera = Camera {
            scale,
            center: [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
        };
        if camera == self.camera {
            return false;
        }
        self.camera = camera;
        true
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
        let filter = normalized_filter(&self.filter.text);
        let mut found = None;
        let mut best = f32::MAX;
        for index in 0..data.len() {
            let Some((_, at, radius)) = self.visible_dot_in(data, index, &filter, view_size) else {
                continue;
            };
            let distance = (screen[0] - at[0]).hypot(screen[1] - at[1]);
            if distance <= radius + 4.0 && distance < best {
                best = distance;
                found = Some(index);
            }
        }
        found
    }

    /// The drawn dot, excluding nodes hidden by the filters or outside the canvas.
    fn visible_dot_in<'a>(
        &self,
        data: &'a GraphData,
        index: usize,
        filter: &str,
        view_size: [f32; 2],
    ) -> Option<(&'a GraphNode, [f32; 2], f32)> {
        let node = data.nodes.get(index)?;
        if !self.is_visible(node, filter) {
            return None;
        }
        let at = self.screen_in(*self.positions.get(index)?, view_size);
        let radius = drawn_radius(data, index, self.camera.scale);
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

    /// The note a live press holds on a tab, so the highlight stays on it while it follows the
    /// pointer instead of jumping to whatever dot passes underneath.
    pub fn pressed_node(&self, tab: u64) -> Option<usize> {
        let press = self.press.as_ref().filter(|press| press.tab == tab)?;
        press.grab.map(|(index, _)| index)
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
            travel: 0.0,
            moved: false,
        });
        self.springs = None;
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
            if let Some(springs) = self.springs.take() {
                springs.restore(&mut self.positions);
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

    fn set_hover(&mut self, tab: u64, hit: Option<usize>) {
        self.hovered = hit;
        self.hovered_tab = hit.map(|_| tab);
    }

    fn clear_hover(&mut self, tab: u64) {
        if self.hovered_tab == Some(tab) {
            self.reset_hover();
        }
    }

    fn reset_hover(&mut self) {
        self.hovered = None;
        self.hovered_tab = None;
    }

    pub fn is_visible(&self, node: &GraphNode, filter: &str) -> bool {
        if !self.show_orphans && node.neighbors.is_empty() {
            return false;
        }
        if !filter.is_empty() && !node.search.contains(filter) {
            return false;
        }
        true
    }

    /// Visible node indices in path order.
    pub fn visible_nodes(&self) -> Vec<usize> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let filter = normalized_filter(&self.filter.text);
        (0..data.nodes.len())
            .filter(|index| self.is_visible(&data.nodes[*index], &filter))
            .collect()
    }

    pub fn visible_count(&self) -> usize {
        self.visible_nodes().len()
    }
}

pub(super) fn circle_intersects_view(at: [f32; 2], radius: f32, view_size: [f32; 2]) -> bool {
    let dx = at[0] - at[0].clamp(0.0, view_size[0]);
    let dy = at[1] - at[1].clamp(0.0, view_size[1]);
    dx * dx + dy * dy <= radius * radius
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
                tx.wake_after(Duration::ZERO);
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
    let size = graph.view_size_for(pane);
    let Some((node, _, _)) = graph.data.as_ref().and_then(|data| {
        graph.visible_dot_in(data, index, &normalized_filter(&graph.filter.text), size)
    }) else {
        return false;
    };
    let path = node.path.clone();
    let new_tab = tx.mods().cmd || tx.mods().ctrl;
    state.set_active_pane(pane);
    state.open_path(&path, new_tab, tx);
    true
}

pub(super) fn normalized_filter(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Radius of a note's dot in screen points: three for a note without links, growing with the
/// square root of its link count up to ten.
pub fn node_radius(data: &GraphData, index: usize) -> f32 {
    let degree = data.nodes.get(index).map_or(0, |node| node.neighbors.len());
    (MIN_RADIUS + 2.2 * (degree as f32).sqrt()).min(MAX_RADIUS)
}

/// Radius in points as drawn: the link-count radius, shrunk when a large graph packs notes
/// tighter than their dots at the current zoom, so a ten-thousand-note vault is a texture of
/// dots instead of a solid disc.
pub fn drawn_radius(data: &GraphData, index: usize, scale: f32) -> f32 {
    let spacing = layout::spacing(data.len()) * scale;
    // Dots never take more than a little under half the space between notes, so a packed
    // vault shows texture instead of one grey disc.
    node_radius(data, index).min(spacing * 0.4).max(1.0)
}

/// Label opacity: hidden while notes are packed tight on screen, fading in once they spread
/// apart. Notes per screen area is what matters, so a thirty-note vault labels at its fit zoom
/// and a ten-thousand-note vault needs to be zoomed in first.
pub fn label_alpha(data: &GraphData, scale: f32) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let spacing = layout::spacing(data.len()) * scale;
    ((spacing - LABEL_SPACING_MIN) / (LABEL_SPACING_FULL - LABEL_SPACING_MIN)).clamp(0.0, 1.0)
}

/// Colour of a node's dot.
pub fn node_color(
    theme: &Theme,
    graph: &GraphState,
    data: &GraphData,
    index: usize,
    current: Option<&str>,
) -> Color {
    let node = &data.nodes[index];
    let is_current = current == Some(node.path.as_str());
    let hovered = graph.hovered;
    if hovered == Some(index) {
        return theme.accent;
    }
    match hovered {
        Some(hover) => {
            let neighbour = data.nodes[hover].neighbors.contains(&(index as u32));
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
            } else {
                theme.graph_node
            }
        }
    }
}

/// Colour of an edge, dimmed unless it touches the hovered node.
pub fn edge_color(theme: &Theme, graph: &GraphState, edge: [u32; 2]) -> Color {
    match graph.hovered {
        Some(hover) => {
            let hover = hover as u32;
            if edge[0] == hover || edge[1] == hover {
                theme.graph_edge.alpha(0.95)
            } else {
                theme.graph_edge.alpha(0.3)
            }
        }
        None => theme.graph_edge,
    }
}

/// Focus the graph tab in the active pane, creating it when needed. Returns the pane.
pub fn open(state: &mut State) -> usize {
    let pane = state.active_pane;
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
    if state.panes[pane].tabs[active].graph {
        // Already showing the graph: keep its camera and ring.
    } else if state.panes[pane].tabs[active].note.is_none()
        && state.panes[pane].tabs[active].history.is_empty()
    {
        state.panes[pane].tabs[active].graph = true;
    } else {
        let from = state.panes[pane].tabs[active]
            .note
            .as_ref()
            .map(|note| note.path.clone());
        state.graph.current = from;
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
    let plain =
        event.mods == Mods::default() || (event.mods.shift && !event.mods.cmd && !event.mods.ctrl);
    if !plain {
        return false;
    }
    let step = if event.mods.shift { 240.0 } else { 72.0 };
    let size = state.graph.view_size_for(pane);
    match &event.key {
        Key::Left => {
            state.graph.pan(step, 0.0);
            true
        }
        Key::Right => {
            state.graph.pan(-step, 0.0);
            true
        }
        Key::Up => {
            state.graph.pan(0.0, step);
            true
        }
        Key::Down => {
            state.graph.pan(0.0, -step);
            true
        }
        Key::Text(text) => match text.as_str() {
            "+" | "=" => {
                state.graph.zoom_in(1.2, center_of(size), size);
                true
            }
            "-" => {
                state.graph.zoom_in(1.0 / 1.2, center_of(size), size);
                true
            }
            "0" => state.graph.fit_in(size),
            _ => false,
        },
        Key::Enter => {
            state.graph.hovered_tab == Some(tab)
                && state
                    .graph
                    .hovered
                    .is_some_and(|index| open_node(state, pane, index, tx))
        }
        Key::Escape if state.graph.hovered_tab == Some(tab) => {
            state.graph.clear_hover(tab);
            true
        }
        _ => false,
    }
}

fn center_of(size: [f32; 2]) -> [f32; 2] {
    [size[0] / 2.0, size[1] / 2.0]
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

/// The label style: 11 point muted text under a dot.
pub fn label_style() -> TextStyle {
    TextStyle::new(11.0, 400.0).lh(14.0)
}

/// The graph's palette and hotkey entry.
pub fn commands() -> Vec<crate::commands::Command> {
    vec![crate::commands::Command::new(
        core_config::commands::OPEN_GRAPH,
        "Open graph view",
        |state, tx| {
            let pane = open(state);
            tx.focus(canvas_key(pane), true);
        },
    )]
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
    fn node_radius_grows_with_links_and_stays_in_range() {
        let node = |links: usize| GraphNode {
            path: format!("{links}.md"),
            title: links.to_string(),
            neighbors: (0..links as u32).collect(),
            search: String::new(),
        };
        let data = GraphData {
            nodes: vec![node(0), node(1), node(9), node(200)],
            edges: Vec::new(),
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
                    neighbors: Vec::new(),
                    search: String::new(),
                })
                .collect(),
            edges: Vec::new(),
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
                    neighbors: vec![1],
                    search: "near near.md".to_owned(),
                },
                GraphNode {
                    path: "Far.md".to_owned(),
                    title: "Far".to_owned(),
                    neighbors: vec![0],
                    search: "far far.md".to_owned(),
                },
            ],
            edges: vec![[0, 1]],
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
                neighbors: Vec::new(),
                search: "corner corner.md".to_owned(),
            }],
            edges: Vec::new(),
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
            "a click closes the graph tab"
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
        let data = GraphData { nodes, edges };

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
            "10k: layout {:?} ({ticks} ticks), shape {:?} ({} ops), scale {}",
            layout_time,
            shape_time,
            shape.ops.len(),
            graph.camera.scale
        );
        assert!(!shape.ops.is_empty());
    }
}
