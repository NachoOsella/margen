//! Force-directed layout for the graph view.
//!
//! Damped springs with repulsion from a Barnes-Hut quadtree, so a vault with ten thousand
//! notes settles in bounded time: O(n log n) per step instead of O(n²). Positions are world
//! coordinates and deterministic for a given node count and edge list, which keeps headless
//! snapshots repeatable. Notes without links are placed on a ring around the settled graph (the
//! way Obsidian shows orphans) instead of drifting away from it.
//!
//! [`Followers`] is the other half of the animation: while the pointer drags one note, only that
//! note's direct neighbours relax, so the vault keeps its arrangement and a drag stays cheap on
//! a large graph.

/// World area the layout spreads into. The ideal edge length is `sqrt(AREA / nodes)`.
const AREA: f32 = 1_000_000.0;
/// Cells smaller than this stop splitting; coincident points aggregate instead.
const MAX_DEPTH: usize = 24;
/// Barnes-Hut approximation threshold: a cell counts as one body when its width over the
/// distance to the point is below this.
const THETA: f32 = 0.85;
/// Per-step pull toward the centre, as a fraction of the distance. Weak enough to leave connected
/// notes alone and strong enough to keep separate components from drifting apart.
const GRAVITY: f32 = 0.12;
use super::GraphForces;

/// Number of batches a settle publishes while cooling.
const TICKS: usize = 8;
/// Neighbours that follow a dragged note. A hub with hundreds of links would otherwise pull
/// its whole neighbourhood on every frame; the rest of the vault keeps its arrangement.
const FOLLOW_LIMIT: usize = 48;
/// How fast the neighbourhood closes on its rest lengths: the share of an error it covers per
/// second. A first-order relaxation, so it eases in without overshooting.
const FOLLOW_STIFFNESS: f32 = 10.0;
/// Rest length of a dragged note's links, as a fraction of the settled edge length. Slightly
/// shorter than the settled distance, so neighbours lean toward a note pulled away.
const FOLLOW_REST: f32 = 0.9;
/// Notes closer than this fraction of the settled edge length push apart while dragging, so a
/// dragged note never buries its neighbours under another dot.
const FOLLOW_CLEARANCE: f32 = 0.55;
/// Share of the settled edge length a note may travel per step, so a neighbour far from its
/// rest length never jumps.
const FOLLOW_TRAVEL: f32 = 0.3;
/// Seconds the neighbourhood keeps relaxing after the note is dropped.
const RELEASE_SECONDS: f32 = 0.35;

/// Ideal edge length for a graph of `nodes` notes.
pub fn spacing(nodes: usize) -> f32 {
    (AREA / nodes.max(1) as f32).sqrt()
}

/// Steps to run for a graph of `nodes` notes. Larger graphs take longer per step; the cap keeps
/// the background task bounded.
pub fn planned_iterations(nodes: usize) -> usize {
    match nodes {
        0..=256 => 144,
        257..=2000 => 112,
        _ => 80,
    }
}

/// Deterministic starting positions on a golden-angle spiral from the centre.
pub fn spiral(nodes: usize) -> Vec<[f32; 2]> {
    if nodes == 0 {
        return Vec::new();
    }
    let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    let spacing = (AREA / nodes as f32).sqrt();
    (0..nodes)
        .map(|index| {
            let radius = spacing * (index as f32).sqrt() * 0.9;
            let angle = index as f32 * golden;
            [radius * angle.cos(), radius * angle.sin()]
        })
        .collect()
}

/// Settle `positions` with `iterations` damped steps, reporting the positions
/// every few steps and once at the end (`done`). Notes without links are ringed around the
/// connected graph before each report, so intermediate frames stay legible.
pub fn settle(
    positions: &mut [[f32; 2]],
    edges: &[[u32; 2]],
    iterations: usize,
    mut tick: impl FnMut(&[[f32; 2]], bool),
) {
    settle_while(positions, edges, iterations, |points, done| {
        tick(points, done);
        true
    });
}

/// Stop cooling as soon as the receiver no longer needs this layout.
pub fn settle_while(
    positions: &mut [[f32; 2]],
    edges: &[[u32; 2]],
    iterations: usize,
    tick: impl FnMut(&[[f32; 2]], bool) -> bool,
) {
    settle_while_with_forces(positions, edges, iterations, GraphForces::default(), tick);
}

pub fn settle_while_with_forces(
    positions: &mut [[f32; 2]],
    edges: &[[u32; 2]],
    iterations: usize,
    forces: GraphForces,
    mut tick: impl FnMut(&[[f32; 2]], bool) -> bool,
) {
    if edges.is_empty() {
        tick(positions, true);
        return;
    }
    let iterations = iterations.max(1);
    let chunk = (iterations / TICKS).max(1);
    let mut sim = LiveSim::new(positions.len(), edges, forces, iterations);
    for step in 1..=iterations {
        sim.step(positions, edges);
        if step % chunk == 0 || step == iterations {
            ring_orphans(positions, &sim.connected, sim.spacing, 1.0);
            if !tick(positions, step == iterations) {
                return;
            }
        }
    }
}

/// A fixed-step simulation. The caller schedules one step per animation frame and stops
/// scheduling when alpha is below the cooling threshold.
pub(super) struct LiveSim {
    connected: Vec<bool>,
    direct: bool,
    displacement: Vec<[f32; 2]>,
    velocity: Vec<[f32; 2]>,
    tree: Tree,
    spacing: f32,
    forces: GraphForces,
    alpha: f32,
    cooling: f32,
    has_orphans: bool,
}

impl LiveSim {
    pub(super) fn new(nodes: usize, edges: &[[u32; 2]], forces: GraphForces, steps: usize) -> Self {
        let mut connected = vec![false; nodes];
        for &[a, b] in edges {
            connected[a as usize] = true;
            connected[b as usize] = true;
        }
        let linked = connected.iter().filter(|&&linked| linked).count();
        Self {
            connected,
            direct: linked <= 64 && nodes <= 256,
            displacement: vec![[0.0; 2]; nodes],
            velocity: vec![[0.0; 2]; nodes],
            tree: Tree::default(),
            spacing: spacing(nodes),
            forces,
            alpha: 1.0,
            cooling: 0.004_f32.powf(1.0 / steps.max(1) as f32),
            has_orphans: linked < nodes,
        }
    }

    pub(super) fn reheat(&mut self, forces: GraphForces) {
        self.forces = forces;
        self.alpha = 1.0;
    }

    pub(super) fn cooled(&self) -> bool {
        self.alpha < 0.005
    }

    pub(super) fn advance(&mut self, positions: &mut [[f32; 2]], edges: &[[u32; 2]]) {
        self.step(positions, edges);
        if self.has_orphans {
            let blend = if self.cooled() { 1.0 } else { 0.12 };
            ring_orphans(positions, &self.connected, self.spacing, blend);
        }
    }

    fn step(&mut self, positions: &mut [[f32; 2]], edges: &[[u32; 2]]) {
        let k = self.spacing;
        let k2 = k * k * (self.forces.repel_force / 10.0);
        let rest = k * self.forces.link_distance;
        self.displacement.fill([0.0; 2]);
        if k2 > 0.0 {
            if self.direct {
                repulse_direct(positions, &self.connected, k2, &mut self.displacement);
            } else {
                self.tree.rebuild(positions, &self.connected);
                self.tree
                    .repel(positions, &self.connected, k2, &mut self.displacement);
            }
        }
        if self.forces.link_force > 0.0 {
            for &[a, b] in edges {
                attract(
                    positions,
                    &mut self.displacement,
                    a as usize,
                    b as usize,
                    rest,
                    self.forces.link_force,
                );
            }
        }
        let gravity = GRAVITY * self.forces.center_force / 0.5;
        let limit = AREA.sqrt() * 4.0;
        let max_speed = k * 0.55;
        for (index, point) in positions.iter_mut().enumerate() {
            if !self.connected[index] {
                continue;
            }
            let speed = &mut self.velocity[index];
            for axis in 0..2 {
                let force = self.displacement[index][axis] - point[axis] * gravity;
                speed[axis] = speed[axis] * 0.65 + force * 0.085;
            }
            let length = (speed[0] * speed[0] + speed[1] * speed[1]).sqrt();
            if length > max_speed {
                for axis_speed in speed.iter_mut() {
                    *axis_speed *= max_speed / length;
                }
            }
            for axis in 0..2 {
                point[axis] = (point[axis] + speed[axis] * self.alpha).clamp(-limit, limit);
            }
        }
        self.alpha *= self.cooling;
    }
}

fn repulse_direct(
    positions: &[[f32; 2]],
    connected: &[bool],
    k2: f32,
    displacement: &mut [[f32; 2]],
) {
    for a in 0..positions.len() {
        if !connected[a] {
            continue;
        }
        for b in (a + 1)..positions.len() {
            if !connected[b] {
                continue;
            }
            let dx = positions[a][0] - positions[b][0];
            let dy = positions[a][1] - positions[b][1];
            let force = k2 / (dx * dx + dy * dy).max(0.0001);
            displacement[a][0] += dx * force;
            displacement[a][1] += dy * force;
            displacement[b][0] -= dx * force;
            displacement[b][1] -= dy * force;
        }
    }
}

/// A spring with a rest length and a stronger pull on long links.
fn attract(
    positions: &[[f32; 2]],
    displacement: &mut [[f32; 2]],
    a: usize,
    b: usize,
    rest: f32,
    strength: f32,
) {
    let dx = positions[a][0] - positions[b][0];
    let dy = positions[a][1] - positions[b][1];
    let distance = (dx * dx + dy * dy).sqrt().max(0.01);
    let force = (distance - rest) * (1.0 + distance / rest) * strength;
    let ux = dx / distance;
    let uy = dy / distance;
    displacement[a][0] -= ux * force;
    displacement[a][1] -= uy * force;
    displacement[b][0] += ux * force;
    displacement[b][1] += uy * force;
}

/// Place the notes without links evenly on a ring outside the connected graph.
fn ring_orphans(positions: &mut [[f32; 2]], connected: &[bool], k: f32, blend: f32) {
    let mut extent: f32 = 0.0;
    for (index, point) in positions.iter().enumerate() {
        if connected[index] {
            extent = extent.max(point[0].hypot(point[1]));
        }
    }
    let count = connected.iter().filter(|linked| !**linked).count();
    if count == 0 {
        return;
    }
    let orbit = if extent > 0.0 {
        extent * 1.12 + k * 0.4
    } else {
        k * (positions.len() as f32).sqrt() * 0.6 + k
    };
    let step = std::f32::consts::TAU / count as f32;
    let mut placed = 0;
    for (index, point) in positions.iter_mut().enumerate() {
        if connected[index] {
            continue;
        }
        // A halo, not a perfect ring: a cheap deterministic jitter keyed by the note's slot.
        let jitter = jitter(index);
        let angle = placed as f32 * step - std::f32::consts::FRAC_PI_2 + jitter * 0.6;
        let radius = orbit * (0.94 + jitter * 0.14);
        point[0] += (radius * angle.cos() - point[0]) * blend;
        point[1] += (radius * angle.sin() - point[1]) * blend;
        placed += 1;
    }
}

/// Stable pseudo-random value in `[0, 1)` for a note slot, so orphan placement repeats between
/// runs.
fn jitter(slot: usize) -> f32 {
    let mut value = slot as u64 ^ 0x9e37_79b9_7f4a_7c15;
    value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value ^= value >> 33;
    ((value >> 40) as f32) / (1u64 << 24) as f32
}

/// Barnes-Hut quadtree over the connected notes.
#[derive(Default)]
struct Tree {
    cells: Vec<Cell>,
}

struct Cell {
    cx: f32,
    cy: f32,
    half: f32,
    mass: f32,
    com: [f32; 2],
    body: i32,
    leaf: bool,
    children: [i32; 4],
}

impl Cell {
    fn new(cx: f32, cy: f32, half: f32) -> Self {
        Self {
            cx,
            cy,
            half,
            mass: 0.0,
            com: [0.0; 2],
            body: -1,
            leaf: true,
            children: [-1; 4],
        }
    }

    fn child(&self, point: [f32; 2]) -> usize {
        let mut index = 0;
        if point[0] >= self.cx {
            index |= 1;
        }
        if point[1] >= self.cy {
            index |= 2;
        }
        index
    }

    fn add_mass(&mut self, point: [f32; 2]) {
        let mass = self.mass;
        self.com[0] = (self.com[0] * mass + point[0]) / (mass + 1.0);
        self.com[1] = (self.com[1] * mass + point[1]) / (mass + 1.0);
        self.mass = mass + 1.0;
    }
}

impl Tree {
    fn rebuild(&mut self, positions: &[[f32; 2]], connected: &[bool]) {
        let mut min = [f32::MAX; 2];
        let mut max = [f32::MIN; 2];
        for (index, point) in positions.iter().enumerate() {
            if !connected[index] {
                continue;
            }
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        if min[0] > max[0] {
            min = [0.0; 2];
            max = [0.0; 2];
        }
        let cx = (min[0] + max[0]) / 2.0;
        let cy = (min[1] + max[1]) / 2.0;
        let half = ((max[0] - min[0]).max(max[1] - min[1]) / 2.0 + 0.01).max(0.01);
        self.cells.clear();
        self.cells.push(Cell::new(cx, cy, half));
        for (index, linked) in connected.iter().enumerate() {
            if *linked {
                self.insert(index, positions, 0, 0);
            }
        }
    }

    /// Add `body` to cell `at` and its descendants. Ancestors already counted it, so nothing
    /// above `at` changes.
    fn insert(&mut self, body: usize, positions: &[[f32; 2]], mut at: usize, mut depth: usize) {
        let point = positions[body];
        loop {
            self.cells[at].add_mass(point);
            if self.cells[at].leaf {
                if self.cells[at].body < 0 {
                    self.cells[at].body = body as i32;
                    return;
                }
                if depth >= MAX_DEPTH {
                    // Coincident notes: aggregate instead of splitting forever. Traversal counts
                    // their mass as a cluster.
                    return;
                }
                let previous = self.cells[at].body;
                self.cells[at].body = -1;
                self.cells[at].leaf = false;
                let (cx, cy, half) = {
                    let cell = &self.cells[at];
                    (cell.cx, cell.cy, cell.half)
                };
                let mut children = [-1; 4];
                for (slot, child) in children.iter_mut().enumerate() {
                    let dx = if slot & 1 == 1 { 0.5 } else { -0.5 };
                    let dy = if slot & 2 == 2 { 0.5 } else { -0.5 };
                    self.cells
                        .push(Cell::new(cx + dx * half, cy + dy * half, half / 2.0));
                    *child = (self.cells.len() - 1) as i32;
                }
                self.cells[at].children = children;
                let previous = previous as usize;
                let quadrant = self.cells[at].child(positions[previous]);
                let child = self.cells[at].children[quadrant] as usize;
                self.insert(previous, positions, child, depth + 1);
            }
            let quadrant = self.cells[at].child(point);
            at = self.cells[at].children[quadrant] as usize;
            depth += 1;
        }
    }

    fn repel(
        &self,
        positions: &[[f32; 2]],
        connected: &[bool],
        k2: f32,
        displacement: &mut [[f32; 2]],
    ) {
        for (index, &point) in positions.iter().enumerate() {
            if connected[index] {
                self.force_at(0, index as i32, point, k2, &mut displacement[index]);
            }
        }
    }

    fn force_at(&self, at: usize, me: i32, point: [f32; 2], k2: f32, out: &mut [f32; 2]) {
        let cell = &self.cells[at];
        if cell.mass == 0.0 {
            return;
        }
        let dx = point[0] - cell.com[0];
        let dy = point[1] - cell.com[1];
        let distance2 = (dx * dx + dy * dy).max(0.0001);
        let width2 = cell.half * cell.half * 4.0;
        if cell.leaf || width2 < distance2 * (THETA * THETA) {
            let mass = cell.mass - if cell.body == me { 1.0 } else { 0.0 };
            let force = k2 * mass / distance2;
            out[0] += dx * force;
            out[1] += dy * force;
            return;
        }
        for child in cell.children {
            if child >= 0 {
                self.force_at(child as usize, me, point, k2, out);
            }
        }
    }
}

/// The local relaxation around a note dragged with the pointer.
///
/// The dragged note stays pinned under the pointer and only its direct neighbours move: they
/// are pulled toward their rest length from it and pushed out of overlap, so the neighbourhood
/// follows the gesture a little instead of snapping around it. Everything else in the vault
/// keeps its arrangement, and a step costs O(local notes) rather than O(vault edges).
pub struct Followers {
    /// The dragged note, pinned to the pointer.
    grabbed: usize,
    /// Notes that follow it, nearest link first, capped by [`FOLLOW_LIMIT`].
    members: Vec<usize>,
    /// Edges among the local notes.
    links: Vec<[u32; 2]>,
    /// Where the local notes were when the drag began: the dragged note, then its neighbours.
    origin: Vec<[f32; 2]>,
    /// World point the dragged note is pinned to.
    pinned: [f32; 2],
    /// 1.0 while the pointer holds the note, decaying to 0.0 after release.
    energy: f32,
    /// Whether the pointer still holds the note.
    held: bool,
}

impl Followers {
    /// The neighbourhood of `grabbed`, or `None` when it has no neighbours, so dragging a note
    /// without links costs nothing but its own movement.
    pub fn new(data: &super::GraphData, positions: &[[f32; 2]], grabbed: usize) -> Option<Self> {
        let node = data.nodes.get(grabbed)?;
        let pinned = *positions.get(grabbed)?;
        let members: Vec<usize> = node
            .neighbors
            .iter()
            .map(|neighbor| *neighbor as usize)
            .filter(|member| *member != grabbed && positions.get(*member).is_some())
            .take(FOLLOW_LIMIT)
            .collect();
        if members.is_empty() {
            return None;
        }
        let mut local = vec![false; data.len()];
        local[grabbed] = true;
        for &member in &members {
            local[member] = true;
        }
        let links = data
            .edges
            .iter()
            .copied()
            .filter(|[from, to]| local[*from as usize] && local[*to as usize])
            .collect();
        let origin = std::iter::once(grabbed)
            .chain(members.iter().copied())
            .map(|index| positions[index])
            .collect();
        Some(Self {
            grabbed,
            members,
            links,
            origin,
            pinned,
            energy: 1.0,
            held: true,
        })
    }

    /// Whether the pointer still holds the note.
    pub fn held(&self) -> bool {
        self.held
    }

    /// Pin the dragged note at `pinned`, so it tracks the pointer without a spring lag.
    pub fn pin(&mut self, positions: &mut [[f32; 2]], pinned: [f32; 2]) {
        self.pinned = pinned;
        if let Some(at) = positions.get_mut(self.grabbed) {
            *at = pinned;
        }
    }

    /// The pointer let go: keep relaxing for a moment, then leave the notes where they are.
    pub fn release(&mut self) {
        self.held = false;
    }

    /// Whether the neighbourhood has stopped relaxing and can be dropped.
    pub fn finished(&self) -> bool {
        self.energy <= 0.0
    }

    /// One relaxation step: the dragged note stays on its pinned point and its neighbours ease
    /// toward their rest length while the energy decays after release. Returns how far a note
    /// moved, so the caller can stop waking frames once the neighbourhood has settled.
    pub fn step(&mut self, positions: &mut [[f32; 2]], dt: f32) -> f32 {
        if positions.len() <= self.grabbed {
            return 0.0;
        }
        positions[self.grabbed] = self.pinned;
        if !self.held {
            self.energy = (self.energy - dt / RELEASE_SECONDS).max(0.0);
        }
        if self.energy <= 0.0 {
            return 0.0;
        }
        let spacing = spacing(positions.len());
        let rest = spacing * FOLLOW_REST;
        let clearance = spacing * FOLLOW_CLEARANCE;
        let limit = spacing * FOLLOW_TRAVEL;
        let gain = (FOLLOW_STIFFNESS * self.energy * dt).min(0.5);
        let mut moved: f32 = 0.0;
        for &member in &self.members {
            let mut pull = [0.0_f32; 2];
            for [from, to] in &self.links {
                let other = match (*from as usize, *to as usize) {
                    (from, _) if from == member => *to as usize,
                    (_, to) if to == member => *from as usize,
                    _ => continue,
                };
                let here = positions[member];
                let there = positions[other];
                let dx = there[0] - here[0];
                let dy = there[1] - here[1];
                let distance = (dx * dx + dy * dy).sqrt();
                if distance < 1.0e-3 {
                    continue;
                }
                let (ux, uy) = (dx / distance, dy / distance);
                if distance > rest {
                    let force = (distance - rest).min(spacing);
                    pull[0] += ux * force;
                    pull[1] += uy * force;
                } else if distance < clearance {
                    let force = clearance - distance;
                    pull[0] -= ux * force;
                    pull[1] -= uy * force;
                }
            }
            let length = (pull[0] * pull[0] + pull[1] * pull[1]).sqrt();
            if length > 1.0e-6 {
                let travel = (length * gain).min(limit);
                positions[member][0] += pull[0] / length * travel;
                positions[member][1] += pull[1] / length * travel;
                moved = moved.max(travel);
            }
        }
        moved
    }

    /// Put the local notes back where they were when the drag began.
    pub fn restore(&self, positions: &mut [[f32; 2]]) {
        let local = std::iter::once(self.grabbed).chain(self.members.iter().copied());
        for (index, origin) in local.zip(&self.origin) {
            if let Some(point) = positions.get_mut(index) {
                *point = *origin;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(nodes: usize) -> Vec<[u32; 2]> {
        (1..nodes as u32).map(|index| [index - 1, index]).collect()
    }

    fn finite(positions: &[[f32; 2]]) -> bool {
        positions
            .iter()
            .all(|point| point[0].is_finite() && point[1].is_finite())
    }

    #[test]
    fn the_spiral_is_deterministic_and_finite() {
        let first = spiral(64);
        let second = spiral(64);
        assert_eq!(first, second);
        assert!(finite(&first));
        assert!(spiral(0).is_empty());
    }

    #[test]
    fn empty_graphs_report_one_finished_tick() {
        let mut positions = Vec::new();
        let mut ticks = 0;
        settle(&mut positions, &[], 10, |_, done| {
            ticks += 1;
            assert!(done);
        });
        assert_eq!(ticks, 1);
    }

    #[test]
    fn settle_reports_progress_and_finishes_once() {
        let mut positions = spiral(40);
        let edges = chain(40);
        let mut ticks = 0;
        let mut done_ticks = 0;
        settle(&mut positions, &edges, 32, |_, done| {
            ticks += 1;
            if done {
                done_ticks += 1;
            }
        });
        assert!(ticks > 1, "a settle animates in steps");
        assert_eq!(done_ticks, 1, "the last report is the finished layout");
        assert!(finite(&positions));
    }

    #[test]
    fn linked_notes_settle_closer_than_unrelated_ones() {
        let mut positions = spiral(24);
        let edges: Vec<[u32; 2]> = (0..12_u32).map(|index| [index, index + 12]).collect();
        settle(&mut positions, &edges, 200, |_, _| {});
        let linked: f32 = edges
            .iter()
            .map(|[a, b]| {
                let (a, b) = (*a as usize, *b as usize);
                (positions[a][0] - positions[b][0]).hypot(positions[a][1] - positions[b][1])
            })
            .sum::<f32>()
            / edges.len() as f32;
        let unrelated =
            (positions[0][0] - positions[1][0]).hypot(positions[0][1] - positions[1][1]);
        assert!(
            linked < unrelated,
            "linked notes settle closer: {linked} < {unrelated}"
        );
    }

    #[test]
    fn orphans_are_ringed_outside_the_connected_graph() {
        let mut positions = spiral(12);
        let edges = chain(6);
        settle(&mut positions, &edges, 120, |_, _| {});
        let extent = positions[..6]
            .iter()
            .map(|point| point[0].hypot(point[1]))
            .fold(0.0_f32, f32::max);
        for point in &positions[6..] {
            assert!(
                point[0].hypot(point[1]) > extent,
                "orphans sit outside the linked notes: {point:?}"
            );
        }
    }

    #[test]
    fn barnes_hut_repels_connected_notes_outward_like_direct_repulsion() {
        let count = 96;
        let mut positions: Vec<_> = (0..count)
            .map(|index| {
                let angle = index as f32 / count as f32 * std::f32::consts::TAU;
                [100.0 * angle.cos(), 100.0 * angle.sin()]
            })
            .collect();
        positions.push([200.0, 200.0]);
        let mut connected = vec![true; count];
        connected.push(false);
        let mut tree = Tree::default();
        tree.rebuild(&positions, &connected);
        let mut approximate = vec![[0.0; 2]; positions.len()];
        let mut exact = approximate.clone();
        tree.repel(&positions, &connected, 500.0, &mut approximate);
        repulse_direct(&positions, &connected, 500.0, &mut exact);
        let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
        for index in 0..count {
            assert!(
                dot(approximate[index], positions[index]) > 0.0,
                "slot {index} must move outward"
            );
            assert!(
                dot(approximate[index], exact[index]) > 0.0,
                "slot {index} must agree with direct repulsion"
            );
        }
        assert_eq!(approximate[count], [0.0; 2]);
    }

    #[test]
    fn the_quadtree_path_stays_finite_for_large_graphs() {
        let mut positions = spiral(1200);
        let edges: Vec<[u32; 2]> = (0..1199_u32).map(|index| [index, index + 1]).collect();
        settle(&mut positions, &edges, 12, |_, _| {});
        assert!(finite(&positions));
        assert!(
            positions.iter().all(|point| point[0].abs() < 1.0e6),
            "positions stay bounded"
        );
    }

    fn two_notes() -> super::super::GraphData {
        use super::super::GraphNode;
        let node = |path: &str, neighbors: Vec<u32>| GraphNode {
            path: path.to_owned(),
            title: path.to_owned(),
            folder: String::new(),
            tags: Vec::new(),
            neighbors,
            search: String::new(),
        };
        super::super::GraphData {
            nodes: vec![
                node("Hub.md", vec![1]),
                node("Peer.md", vec![0]),
                node("Far.md", vec![]),
            ],
            edges: vec![[0, 1]],
            edge_dirs: vec![1],
        }
    }

    #[test]
    fn a_dragged_note_pulls_its_neighbour_and_leaves_the_rest_alone() {
        let data = two_notes();
        let k = spacing(data.len());
        let rest = k * FOLLOW_REST;
        let mut positions = vec![[0.0, 0.0], [rest, 0.0], [k * 4.0, k * 4.0]];
        let far = positions[2];
        let mut followers = Followers::new(&data, &positions, 0).expect("the hub has a neighbour");
        let pinned = [-k * 1.5, 0.0];
        followers.pin(&mut positions, pinned);
        assert_eq!(positions[0], pinned, "the note tracks the pointer");
        let before = positions[1];
        for _ in 0..40 {
            followers.step(&mut positions, 1.0 / 60.0);
        }
        assert!(
            positions[1][0] < before[0] - 1.0,
            "the neighbour follows the dragged note: {before:?} -> {:?}",
            positions[1]
        );
        assert_eq!(positions[2], far, "unrelated notes never move");
        for _ in 0..200 {
            followers.step(&mut positions, 1.0 / 60.0);
        }
        let distance = (positions[1][0] - positions[0][0]).abs();
        assert!(
            (distance - rest).abs() < rest * 0.05,
            "the neighbourhood settles at its rest length: {distance} vs {rest}"
        );
        assert_eq!(positions[2], far, "unrelated notes still never move");
    }

    #[test]
    fn a_dropped_note_stays_put_while_its_neighbours_settle() {
        let data = two_notes();
        let k = spacing(data.len());
        let mut positions = vec![[0.0, 0.0], [k, 0.0], [k * 4.0, k * 4.0]];
        let mut followers = Followers::new(&data, &positions, 0).expect("neighbourhood");
        let dropped = [k * 2.0, k * 0.5];
        followers.pin(&mut positions, dropped);
        followers.release();
        assert!(!followers.held());
        let mut steps = 0;
        while !followers.finished() {
            followers.step(&mut positions, 1.0 / 60.0);
            assert_eq!(positions[0], dropped, "a dropped note never snaps back");
            steps += 1;
            assert!(steps < 120, "the release settles in bounded time");
        }
        assert!(finite(&positions));
    }

    #[test]
    fn cancel_puts_the_neighbourhood_back_where_it_started() {
        let data = two_notes();
        let k = spacing(data.len());
        let start = vec![[0.0, 0.0], [k, 0.0], [k * 4.0, 0.0]];
        let mut positions = start.clone();
        let followers = Followers::new(&data, &positions, 0).expect("neighbourhood");
        positions[0] = [k * 3.0, k];
        positions[1] = [k * 2.0, k];
        followers.restore(&mut positions);
        assert_eq!(positions, start);
    }

    #[test]
    fn a_note_without_links_has_no_neighbourhood() {
        let data = two_notes();
        let positions = vec![[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
        assert!(Followers::new(&data, &positions, 2).is_none());
        assert!(Followers::new(&data, &positions, 9).is_none());
    }

    #[test]
    fn a_hub_keeps_only_a_capped_neighbourhood() {
        use super::super::GraphNode;
        let count = FOLLOW_LIMIT + 20;
        let mut nodes = vec![GraphNode {
            path: "Hub.md".to_owned(),
            title: "Hub".to_owned(),
            folder: String::new(),
            tags: Vec::new(),
            neighbors: (1..=count as u32).collect(),
            search: String::new(),
        }];
        nodes.extend((1..=count).map(|index| GraphNode {
            path: format!("Leaf{index}.md"),
            title: String::new(),
            folder: String::new(),
            tags: Vec::new(),
            neighbors: vec![0],
            search: String::new(),
        }));
        let data = super::super::GraphData {
            nodes,
            edges: (1..=count as u32).map(|index| [0, index]).collect(),
            edge_dirs: vec![1; count],
        };
        let mut positions = spiral(count + 1);
        let k = spacing(count + 1);
        let mut followers = Followers::new(&data, &positions, 0).expect("the hub has neighbours");
        let before = positions.clone();
        followers.pin(&mut positions, [k * 6.0, 0.0]);
        followers.step(&mut positions, 1.0 / 60.0);
        let moved = before
            .iter()
            .zip(&positions)
            .filter(|(from, to)| from != to)
            .count();
        assert!(
            (1..=FOLLOW_LIMIT).contains(&moved),
            "only the capped neighbourhood moves: {moved}"
        );
    }
}
