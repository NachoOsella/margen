//! Deterministic layout for the parsed diagrams.
//!
//! Graph diagrams (flowcharts, state machines and class diagrams) share one layered layout: units
//! are assigned to layers along the reading direction, ordered to reduce crossings, and placed
//! without overlap. Subgraphs are containers laid out recursively, so their members stay inside
//! their box and the box is one unit in the outer layout. Sequence diagrams use lanes and rows;
//! pie charts use arcs and a legend. Nothing here paints; [`super::render`] turns the result into
//! Rune elements.

use std::collections::HashMap;

use rune::{TextStyle, text};

use crate::theme::Theme;

use super::parse::{
    Direction, Error, Event, Graph, Marker, MessageStyle, NodeShape, NotePosition, Pie, Sequence,
};

/// The diagram typography, shared with the renderer so a label sits exactly where it was
/// measured.
pub struct Metrics {
    pub label: TextStyle,
    pub small: TextStyle,
    pub strong: TextStyle,
    pub title: TextStyle,
}

impl Metrics {
    pub fn new(theme: &Theme) -> Self {
        Self {
            label: theme.ui_at(12.5, 400.0).lh(17.0),
            small: theme.ui_at(11.5, 400.0).lh(15.0),
            strong: theme.ui_at(12.5, 600.0).lh(17.0),
            title: theme.ui_at(14.0, 600.0).lh(19.0),
        }
    }
}

const NODE_LABEL_MAX: f32 = 172.0;
const NODE_PAD_X: f32 = 14.0;
const NODE_PAD_Y: f32 = 10.0;
const NODE_MIN_W: f32 = 66.0;
const NODE_MIN_H: f32 = 36.0;
/// The title band of a class box between its top and its member rule.
pub const CLASS_TITLE_BAND: f32 = 28.0;
/// Class members sit on this pitch below the rule.
pub const CLASS_ROW_LINE: f32 = 17.0;
const CLUSTER_PAD: f32 = 16.0;
const CLUSTER_HEADER: f32 = 26.0;
const CROSS_GAP: f32 = 24.0;
const LAYER_GAP: f32 = 44.0;
const OUTER_PAD: f32 = 4.0;
const EDGE_LABEL_MAX: f32 = 120.0;
const MAX_DIMENSION: f32 = 3600.0;

/// One measured label: text broken at explicit and measured line breaks.
#[derive(Clone, Debug)]
pub struct Label {
    pub text: String,
    pub size: [f32; 2],
}

/// Break `text` at the renderer's line breaks and fit it to `max_width` points.
fn wrapped(text: &str, style: TextStyle, max_width: f32) -> Label {
    if text.is_empty() {
        return Label {
            text: String::new(),
            size: [0.0, 0.0],
        };
    }
    let lines: Vec<&str> = text::measure_lines(text, style, Some(max_width))
        .into_iter()
        .map(|(range, _)| &text[range])
        .collect();
    let joined = if lines.is_empty() {
        text.to_owned()
    } else {
        lines.join("\n")
    };
    let (width, height) = text::measure(&joined, &[], style, None);
    Label {
        text: joined,
        size: [width, height],
    }
}

fn measured(text: &str, style: TextStyle) -> [f32; 2] {
    if text.is_empty() {
        return [0.0, 0.0];
    }
    let (width, height) = text::measure(text, &[], style, None);
    [width, height]
}

fn finite(size: [f32; 2]) -> bool {
    size.iter().all(|value| value.is_finite())
}

// ---------------------------------------------------------------------------------------------
// Layered graph layout.

#[derive(Clone, Debug)]
pub struct PlacedNode {
    pub index: usize,
    pub rect: [f32; 4],
    pub label: Label,
}

#[derive(Clone, Debug)]
pub struct PlacedCluster {
    pub index: usize,
    pub rect: [f32; 4],
    pub title: Label,
}

#[derive(Clone, Debug)]
pub struct PlacedEdge {
    pub points: Vec<[f32; 2]>,
    pub start: Marker,
    pub end: Marker,
    pub dashed: bool,
    pub width: f32,
    pub label: Option<Label>,
    pub label_at: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct GraphLayout {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<PlacedNode>,
    pub clusters: Vec<PlacedCluster>,
    pub edges: Vec<PlacedEdge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnitKind {
    Node(usize),
    Cluster(usize),
}

#[derive(Clone, Debug)]
struct Unit {
    kind: UnitKind,
    size: [f32; 2],
    rect: [f32; 4],
}

#[derive(Clone, Debug, Default)]
struct Local {
    nodes: Vec<PlacedNode>,
    clusters: Vec<PlacedCluster>,
    edges: Vec<PlacedEdge>,
    size: [f32; 2],
}

/// Lay out a flowchart, state machine or class diagram.
pub fn graph(graph: &Graph, theme: &Theme) -> Result<GraphLayout, Error> {
    let metrics = Metrics::new(theme);
    let texts: Vec<Label> = graph
        .nodes
        .iter()
        .map(|node| node_text(node, &metrics))
        .collect();
    let mut local = container_layout(graph, &texts, &metrics, None)?;
    if !finite(local.size) || local.size[0] > MAX_DIMENSION || local.size[1] > MAX_DIMENSION {
        return Err(Error::plain("the diagram is too large to draw"));
    }
    if graph.direction.reversed() {
        mirror(&mut local, graph.direction);
    }
    for node in &mut local.nodes {
        node.rect = offset(node.rect, OUTER_PAD, OUTER_PAD);
    }
    for cluster in &mut local.clusters {
        cluster.rect = offset(cluster.rect, OUTER_PAD, OUTER_PAD);
    }
    for edge in &mut local.edges {
        for point in &mut edge.points {
            *point = [point[0] + OUTER_PAD, point[1] + OUTER_PAD];
        }
        edge.label_at = [edge.label_at[0] + OUTER_PAD, edge.label_at[1] + OUTER_PAD];
    }
    Ok(GraphLayout {
        width: local.size[0] + OUTER_PAD * 2.0,
        height: local.size[1] + OUTER_PAD * 2.0,
        nodes: local.nodes,
        clusters: local.clusters,
        edges: local.edges,
    })
}

fn node_text(node: &super::parse::Node, metrics: &Metrics) -> Label {
    match node.shape {
        NodeShape::Start | NodeShape::End => Label {
            text: String::new(),
            size: [0.0, 0.0],
        },
        NodeShape::Class => wrapped(&node.label, metrics.strong, NODE_LABEL_MAX),
        _ => wrapped(&node.label, metrics.label, NODE_LABEL_MAX),
    }
}

fn node_size(node: &super::parse::Node, text: &Label, row_width: f32) -> [f32; 2] {
    let size = match node.shape {
        NodeShape::Start | NodeShape::End => [22.0, 22.0],
        NodeShape::Class => {
            let width = text.size[0].max(row_width) + NODE_PAD_X * 2.0;
            let rows = node.rows.len() as f32;
            let height = if rows > 0.0 {
                CLASS_TITLE_BAND + rows * CLASS_ROW_LINE + 12.0
            } else {
                CLASS_TITLE_BAND + 10.0
            };
            [width.max(140.0), height]
        }
        NodeShape::Diamond => [
            (text.size[0] + NODE_PAD_X * 4.0).max(104.0),
            (text.size[1] + NODE_PAD_Y * 3.5).max(62.0),
        ],
        NodeShape::Circle => {
            let span = (text.size[0].max(text.size[1]) + NODE_PAD_X * 2.5).max(60.0);
            [span, span]
        }
        NodeShape::Database => [
            (text.size[0] + NODE_PAD_X * 2.0).max(NODE_MIN_W),
            (text.size[1] + NODE_PAD_Y * 2.0 + 12.0).max(46.0),
        ],
        _ => [
            (text.size[0] + NODE_PAD_X * 2.0).max(NODE_MIN_W),
            (text.size[1] + NODE_PAD_Y * 2.0).max(NODE_MIN_H),
        ],
    };
    if finite(size) {
        size
    } else {
        [NODE_MIN_W, NODE_MIN_H]
    }
}

/// The widest class member, so the box reads as a code block rather than wrapping attributes.
fn class_row_width(node: &super::parse::Node, metrics: &Metrics) -> f32 {
    node.rows
        .iter()
        .map(|row| measured(row, metrics.label)[0])
        .fold(0.0, f32::max)
}

fn container_layout(
    graph: &Graph,
    texts: &[Label],
    metrics: &Metrics,
    container: Option<usize>,
) -> Result<Local, Error> {
    let mut units: Vec<Unit> = Vec::new();
    let mut node_units: HashMap<usize, usize> = HashMap::new();
    let mut cluster_units: HashMap<usize, usize> = HashMap::new();

    for (index, node) in graph.nodes.iter().enumerate() {
        if node.cluster != container {
            continue;
        }
        let text = &texts[index];
        let size = node_size(node, text, class_row_width(node, metrics));
        node_units.insert(index, units.len());
        units.push(Unit {
            kind: UnitKind::Node(index),
            size,
            rect: [0.0; 4],
        });
    }

    let mut children: Vec<(usize, Local)> = Vec::new();
    for (index, cluster) in graph.clusters.iter().enumerate() {
        if cluster.parent != container {
            continue;
        }
        let inner = container_layout(graph, texts, metrics, Some(index))?;
        let title = wrapped(&cluster.title, metrics.strong, inner.size[0].max(120.0));
        let size = [
            (inner.size[0] + CLUSTER_PAD * 2.0).max(title.size[0] + CLUSTER_PAD * 2.0),
            inner.size[1] + CLUSTER_HEADER + CLUSTER_PAD,
        ];
        if !finite(size) {
            return Err(Error::plain("the diagram is too large to draw"));
        }
        cluster_units.insert(index, units.len());
        units.push(Unit {
            kind: UnitKind::Cluster(index),
            size,
            rect: [0.0; 4],
        });
        children.push((index, inner));
    }

    if units.is_empty() {
        return Ok(Local {
            size: [0.0, 0.0],
            ..Local::default()
        });
    }

    // Every edge whose endpoints sit in this container, mapped to its direct units.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut level: Vec<(usize, usize, usize)> = Vec::new();
    for (index, edge) in graph.edges.iter().enumerate() {
        let from = unit_for(graph, edge.from, container, &node_units, &cluster_units);
        let to = unit_for(graph, edge.to, container, &node_units, &cluster_units);
        let (Some(from), Some(to)) = (from, to) else {
            continue;
        };
        if from == to && edge.from != edge.to {
            // Both endpoints live inside the same child container, which lays this edge out.
            continue;
        }
        pairs.push((from, to));
        level.push((index, from, to));
    }

    let layers = assign_layers(units.len(), &pairs);
    let order = order_layers(units.len(), &layers, &pairs);
    let gaps = layer_gaps(&layers, &level, graph, metrics);

    place_units(&mut units, &order, &gaps, graph.direction.vertical());

    let mut local = Local::default();
    for unit in &units {
        match unit.kind {
            UnitKind::Node(index) => local.nodes.push(PlacedNode {
                index,
                rect: unit.rect,
                label: texts[index].clone(),
            }),
            UnitKind::Cluster(index) => local.clusters.push(PlacedCluster {
                index,
                rect: unit.rect,
                title: wrapped(
                    &graph.clusters[index].title,
                    metrics.strong,
                    (unit.rect[2] - CLUSTER_PAD * 2.0).max(40.0),
                ),
            }),
        }
    }
    // Place each child layout inside its box, below the title.
    for (index, inner) in children {
        let Some(unit) = units
            .iter()
            .find(|unit| unit.kind == UnitKind::Cluster(index))
        else {
            continue;
        };
        let left = unit.rect[0] + CLUSTER_PAD;
        let top = unit.rect[1] + CLUSTER_HEADER;
        local.nodes.extend(inner.nodes.into_iter().map(|mut node| {
            node.rect = offset(node.rect, left, top);
            node
        }));
        local
            .clusters
            .extend(inner.clusters.into_iter().map(|mut cluster| {
                cluster.rect = offset(cluster.rect, left, top);
                cluster
            }));
        local.edges.extend(inner.edges.into_iter().map(|mut edge| {
            for point in &mut edge.points {
                *point = [point[0] + left, point[1] + top];
            }
            edge.label_at = [edge.label_at[0] + left, edge.label_at[1] + top];
            edge
        }));
    }

    let rects: HashMap<usize, [f32; 4]> = local
        .nodes
        .iter()
        .map(|node| (node.index, node.rect))
        .collect();
    let mut pairs: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (index, _, _) in &level {
        let edge = &graph.edges[*index];
        if edge.from != edge.to {
            pairs
                .entry((edge.from.min(edge.to), edge.from.max(edge.to)))
                .or_default()
                .push(*index);
        }
    }
    let mut outside = [0.0f32, 0.0f32];
    for unit in &units {
        outside[0] = outside[0].max(unit.rect[0] + unit.rect[2]);
        outside[1] = outside[1].max(unit.rect[1] + unit.rect[3]);
    }
    // A node with several edges on one side spreads their anchors instead of stacking the
    // markers on its centre.
    let mut leaving: HashMap<usize, usize> = HashMap::new();
    let mut entering: HashMap<usize, usize> = HashMap::new();
    for (index, _, _) in &level {
        let edge = &graph.edges[*index];
        if edge.from != edge.to {
            *leaving.entry(edge.from).or_default() += 1;
            *entering.entry(edge.to).or_default() += 1;
        }
    }
    for (index, from_unit, to_unit) in level {
        let edge = &graph.edges[index];
        let (Some(&from_rect), Some(&to_rect)) = (rects.get(&edge.from), rects.get(&edge.to))
        else {
            continue;
        };
        let group = pairs
            .get(&(edge.from.min(edge.to), edge.from.max(edge.to)))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let slot = group.iter().position(|item| *item == index).unwrap_or(0) as f32;
        let count = group.len().max(1) as f32;
        // Two edges between the same boxes would draw on top of each other, and a state machine
        // reads as broken when a transition pair shares one label. Give each its own line and
        // stack the labels in the gap.
        let offset = if count > 1.0 {
            (slot - (count - 1.0) / 2.0) * 18.0
        } else {
            0.0
        };
        // An edge that climbs back more than one layer goes around the drawing instead of
        // cutting through the boxes between its endpoints.
        let detour = layers[to_unit] + 1 < layers[from_unit];
        let start_bias = if leaving.get(&edge.from).copied().unwrap_or(0) > 1 {
            0.3
        } else {
            0.0
        };
        let end_bias = if entering.get(&edge.to).copied().unwrap_or(0) > 1 {
            0.3
        } else {
            0.0
        };
        let points = route(
            from_rect,
            to_rect,
            &RouteSpec {
                vertical: graph.direction.vertical(),
                self_loop: edge.from == edge.to,
                offset,
                detour,
                outside,
                start_bias,
                end_bias,
            },
        );
        let label = edge
            .label
            .as_deref()
            .map(|label| wrapped(label, metrics.small, EDGE_LABEL_MAX))
            .filter(|label| !label.text.is_empty());
        let mut label_at = label_center(&points, graph.direction.vertical());
        if count > 1.0
            && let Some(label) = &label
        {
            let shift = (slot - (count - 1.0) / 2.0) * (label.size[1] + 5.0);
            if graph.direction.vertical() {
                label_at[1] += shift;
            } else {
                label_at[0] += shift;
            }
        }
        local.edges.push(PlacedEdge {
            points,
            start: edge.start,
            end: edge.end,
            dashed: edge.dashed,
            width: if edge.thick { 2.2 } else { 1.3 },
            label,
            label_at,
        });
    }

    local.size = bounds(&local, &units);
    Ok(local)
}

fn unit_for(
    graph: &Graph,
    node: usize,
    container: Option<usize>,
    node_units: &HashMap<usize, usize>,
    cluster_units: &HashMap<usize, usize>,
) -> Option<usize> {
    let mut cluster = graph.nodes[node].cluster;
    if cluster == container {
        return node_units.get(&node).copied();
    }
    while let Some(index) = cluster {
        if graph.clusters[index].parent == container {
            return cluster_units.get(&index).copied();
        }
        cluster = graph.clusters[index].parent;
    }
    None
}

/// Longest-path layering on the unit graph, with back edges removed so cycles terminate.
fn assign_layers(count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut layer = vec![0usize; count];
    if count == 0 || edges.is_empty() {
        return layer;
    }
    let back = back_edges(count, edges);
    for _ in 0..count {
        let mut changed = false;
        for (index, &(from, to)) in edges.iter().enumerate() {
            if back[index] {
                continue;
            }
            if layer[to] < layer[from] + 1 {
                layer[to] = layer[from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    layer
}

/// Edges that close a cycle, found with an iterative depth-first walk.
fn back_edges(count: usize, edges: &[(usize, usize)]) -> Vec<bool> {
    let mut adjacency: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
    for (index, &(from, to)) in edges.iter().enumerate() {
        adjacency[from].push((to, index));
    }
    let mut state = vec![0u8; count];
    let mut back = vec![false; edges.len()];
    for root in 0..count {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&(node, cursor)) = stack.last() {
            if cursor < adjacency[node].len() {
                let (next, edge) = adjacency[node][cursor];
                if let Some(entry) = stack.last_mut() {
                    entry.1 += 1;
                }
                match state[next] {
                    0 => {
                        state[next] = 1;
                        stack.push((next, 0));
                    }
                    1 => back[edge] = true,
                    _ => {}
                }
            } else {
                state[node] = 2;
                stack.pop();
            }
        }
    }
    back
}

/// Layer order with two barycenter sweeps in each direction, so edges cross less.
fn order_layers(count: usize, layers: &[usize], edges: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let depth = layers.iter().copied().max().map_or(0, |max| max + 1);
    let mut order: Vec<Vec<usize>> = vec![Vec::new(); depth];
    for unit in 0..count {
        order[layers[unit]].push(unit);
    }
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(from, to) in edges {
        if from != to {
            neighbors[from].push(to);
            neighbors[to].push(from);
        }
    }
    let mut position = vec![0f32; count];
    refresh_positions(&order, &mut position);
    for _ in 0..2 {
        for layer in 1..order.len() {
            let above = position.clone();
            sort_layer(
                &mut order[layer],
                layers,
                layer - 1,
                &neighbors,
                &above,
                &position,
            );
            refresh_positions(&order, &mut position);
        }
        for layer in (0..order.len().saturating_sub(1)).rev() {
            let below = position.clone();
            sort_layer(
                &mut order[layer],
                layers,
                layer + 1,
                &neighbors,
                &below,
                &position,
            );
            refresh_positions(&order, &mut position);
        }
    }
    order
}

fn refresh_positions(order: &[Vec<usize>], position: &mut [f32]) {
    for list in order {
        let span = list.len();
        for (index, unit) in list.iter().enumerate() {
            position[*unit] = if span <= 1 {
                0.5
            } else {
                index as f32 / (span - 1) as f32
            };
        }
    }
}

fn sort_layer(
    list: &mut [usize],
    layers: &[usize],
    target: usize,
    neighbors: &[Vec<usize>],
    reference: &[f32],
    current: &[f32],
) {
    let mut keyed: Vec<(f32, usize)> = list
        .iter()
        .map(|&unit| {
            let mut sum = 0.0;
            let mut weight = 0.0;
            for &neighbor in &neighbors[unit] {
                if layers[neighbor] == target {
                    sum += reference[neighbor];
                    weight += 1.0;
                }
            }
            let barycenter = if weight > 0.0 {
                sum / weight
            } else {
                current[unit]
            };
            (barycenter, unit)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (slot, (_, unit)) in list.iter_mut().zip(keyed) {
        *slot = unit;
    }
}

/// Room between adjacent layers: a labeled edge needs its label to fit between the boxes.
fn layer_gaps(
    layers: &[usize],
    level: &[(usize, usize, usize)],
    graph: &Graph,
    metrics: &Metrics,
) -> Vec<f32> {
    let vertical = graph.direction.vertical();
    let depth = layers.iter().copied().max().map_or(0, |max| max + 1);
    let mut gaps = vec![
        if vertical {
            LAYER_GAP
        } else {
            LAYER_GAP + 16.0
        };
        depth
    ];
    for &(index, from, to) in level {
        let Some(label) = graph.edges[index].label.as_deref() else {
            continue;
        };
        if label.is_empty() {
            continue;
        }
        let (of, ot) = (layers[from], layers[to]);
        let (near, far) = if of <= ot { (of, ot) } else { (ot, of) };
        if far != near + 1 {
            continue;
        }
        let label = wrapped(label, metrics.small, EDGE_LABEL_MAX);
        gaps[near] = gaps[near].max(if vertical {
            label.size[1] + 26.0
        } else {
            label.size[0] + 34.0
        });
    }
    gaps
}

fn place_units(units: &mut [Unit], order: &[Vec<usize>], gaps: &[f32], vertical: bool) {
    let depth = order.len();
    let mut layer_main = vec![0f32; depth];
    for (layer, list) in order.iter().enumerate() {
        for unit in list {
            let main = if vertical {
                units[*unit].size[1]
            } else {
                units[*unit].size[0]
            };
            layer_main[layer] = layer_main[layer].max(main);
        }
    }
    let mut main_position = vec![0f32; depth];
    let mut cursor = 0.0;
    for layer in 0..depth {
        main_position[layer] = cursor;
        cursor += layer_main[layer] + gaps.get(layer).copied().unwrap_or(LAYER_GAP);
    }
    let mut layer_cross = vec![0f32; depth];
    for (layer, list) in order.iter().enumerate() {
        let mut total = 0.0;
        for (index, unit) in list.iter().enumerate() {
            if index > 0 {
                total += CROSS_GAP;
            }
            total += if vertical {
                units[*unit].size[0]
            } else {
                units[*unit].size[1]
            };
        }
        layer_cross[layer] = total;
    }
    let extent = layer_cross.iter().copied().fold(0.0, f32::max);
    for (layer, list) in order.iter().enumerate() {
        let mut cross = (extent - layer_cross[layer]) / 2.0;
        for unit in list {
            let size = units[*unit].size;
            let main = if vertical { size[1] } else { size[0] };
            let start = main_position[layer] + (layer_main[layer] - main) / 2.0;
            units[*unit].rect = if vertical {
                [cross, start, size[0], size[1]]
            } else {
                [start, cross, size[0], size[1]]
            };
            cross += if vertical { size[0] } else { size[1] } + CROSS_GAP;
        }
    }
}

/// The painted extent of one container: its units, its child layouts and its edge labels.
fn bounds(local: &Local, units: &[Unit]) -> [f32; 2] {
    let mut width: f32 = units
        .iter()
        .map(|unit| unit.rect[0] + unit.rect[2])
        .fold(0.0, f32::max);
    let mut height: f32 = units
        .iter()
        .map(|unit| unit.rect[1] + unit.rect[3])
        .fold(0.0, f32::max);
    for edge in &local.edges {
        for point in &edge.points {
            width = width.max(point[0]);
            height = height.max(point[1]);
        }
        if let Some(label) = &edge.label {
            width = width.max(edge.label_at[0] + label.size[0] / 2.0 + 2.0);
            height = height.max(edge.label_at[1] + label.size[1] / 2.0 + 2.0);
        }
    }
    [
        if width.is_finite() {
            width.max(1.0)
        } else {
            1.0
        },
        if height.is_finite() {
            height.max(1.0)
        } else {
            1.0
        },
    ]
}

/// How one edge leaves and enters its boxes.
struct RouteSpec {
    vertical: bool,
    self_loop: bool,
    /// A sideways shift so edges between the same boxes don't share one line.
    offset: f32,
    /// A long edge that climbs back more than one layer goes around the drawing.
    detour: bool,
    /// The painted extent, which the detour runs outside of.
    outside: [f32; 2],
    /// How far a node with several edges on one side spreads its anchors toward the other end.
    start_bias: f32,
    end_bias: f32,
}

/// The orthogonal route between two boxes: leave the facing side, jog once across, enter.
fn route(from: [f32; 4], to: [f32; 4], spec: &RouteSpec) -> Vec<[f32; 2]> {
    let vertical = spec.vertical;
    let mut from_center = center(from);
    let mut to_center = center(to);
    if vertical {
        let limit = (from[2] / 2.0 - 10.0).max(0.0);
        from_center[0] += ((to_center[0] - from_center[0]) * spec.start_bias).clamp(-limit, limit);
        let limit = (to[2] / 2.0 - 10.0).max(0.0);
        to_center[0] += ((from_center[0] - to_center[0]) * spec.end_bias).clamp(-limit, limit);
        from_center[0] += spec.offset;
        to_center[0] += spec.offset;
    } else {
        let limit = (from[3] / 2.0 - 10.0).max(0.0);
        from_center[1] += ((to_center[1] - from_center[1]) * spec.start_bias).clamp(-limit, limit);
        let limit = (to[3] / 2.0 - 10.0).max(0.0);
        to_center[1] += ((from_center[1] - to_center[1]) * spec.end_bias).clamp(-limit, limit);
        from_center[1] += spec.offset;
        to_center[1] += spec.offset;
    }
    if spec.detour {
        return if vertical {
            let right = spec.outside[0] + 22.0;
            vec![
                [from[0] + from[2], from_center[1]],
                [right, from_center[1]],
                [right, to_center[1]],
                [to[0] + to[2], to_center[1]],
            ]
        } else {
            let bottom = spec.outside[1] + 22.0;
            vec![
                [from_center[0], from[1] + from[3]],
                [from_center[0], bottom],
                [to_center[0], bottom],
                [to_center[0], to[1] + to[3]],
            ]
        };
    }
    if spec.self_loop {
        return if vertical {
            let y0 = from[1] + from[3] * 0.30;
            let y1 = from[1] + from[3] * 0.74;
            let right = from[0] + from[2];
            vec![
                [right, y0],
                [right + 30.0, y0],
                [right + 30.0, y1],
                [right, y1],
            ]
        } else {
            let x0 = from[0] + from[2] * 0.30;
            let x1 = from[0] + from[2] * 0.74;
            let bottom = from[1] + from[3];
            vec![
                [x0, bottom],
                [x0, bottom + 26.0],
                [x1, bottom + 26.0],
                [x1, bottom],
            ]
        };
    }
    if vertical {
        if (from_center[1] - to_center[1]).abs() < 1.0 {
            let right = (from[0] + from[2]).max(to[0] + to[2]) + 26.0;
            return vec![
                [from[0] + from[2], from_center[1]],
                [right, from_center[1]],
                [right, to_center[1]],
                [to[0] + to[2], to_center[1]],
            ];
        }
        let (start, end) = if from_center[1] < to_center[1] {
            ([from_center[0], from[1] + from[3]], [to_center[0], to[1]])
        } else {
            ([from_center[0], from[1]], [to_center[0], to[1] + to[3]])
        };
        if (start[0] - end[0]).abs() < 0.75 {
            return vec![start, end];
        }
        let middle = (start[1] + end[1]) / 2.0;
        vec![start, [start[0], middle], [end[0], middle], end]
    } else {
        if (from_center[0] - to_center[0]).abs() < 1.0 {
            let bottom = (from[1] + from[3]).max(to[1] + to[3]) + 26.0;
            return vec![
                [from_center[0], from[1] + from[3]],
                [from_center[0], bottom],
                [to_center[0], bottom],
                [to_center[0], to[1] + to[3]],
            ];
        }
        let (start, end) = if from_center[0] < to_center[0] {
            ([from[0] + from[2], from_center[1]], [to[0], to_center[1]])
        } else {
            ([from[0], from_center[1]], [to[0] + to[2], to_center[1]])
        };
        if (start[1] - end[1]).abs() < 0.75 {
            return vec![start, end];
        }
        let middle = (start[0] + end[0]) / 2.0;
        vec![start, [middle, start[1]], [middle, end[1]], end]
    }
}

fn label_center(points: &[[f32; 2]], vertical: bool) -> [f32; 2] {
    if points.len() >= 4 {
        let first = points[1];
        let second = points[2];
        return if vertical {
            [(first[0] + second[0]) / 2.0, first[1]]
        } else {
            [first[0], (first[1] + second[1]) / 2.0]
        };
    }
    match (points.first(), points.last()) {
        (Some(first), Some(last)) => [(first[0] + last[0]) / 2.0, (first[1] + last[1]) / 2.0],
        _ => [0.0, 0.0],
    }
}

fn center(rect: [f32; 4]) -> [f32; 2] {
    [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0]
}

fn offset(rect: [f32; 4], x: f32, y: f32) -> [f32; 4] {
    [rect[0] + x, rect[1] + y, rect[2], rect[3]]
}

fn mirror(local: &mut Local, direction: Direction) {
    let [width, height] = local.size;
    let vertical = direction.vertical();
    let flip = |rect: [f32; 4]| -> [f32; 4] {
        if vertical {
            [rect[0], height - rect[1] - rect[3], rect[2], rect[3]]
        } else {
            [width - rect[0] - rect[2], rect[1], rect[2], rect[3]]
        }
    };
    for node in &mut local.nodes {
        node.rect = flip(node.rect);
    }
    for cluster in &mut local.clusters {
        cluster.rect = flip(cluster.rect);
    }
    for edge in &mut local.edges {
        for point in &mut edge.points {
            if vertical {
                point[1] = height - point[1];
            } else {
                point[0] = width - point[0];
            }
        }
        if vertical {
            edge.label_at[1] = height - edge.label_at[1];
        } else {
            edge.label_at[0] = width - edge.label_at[0];
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Sequence diagrams.

#[derive(Clone, Debug)]
pub struct ParticipantBox {
    pub rect: [f32; 4],
    pub label: Label,
    pub actor: bool,
}

#[derive(Clone, Debug)]
pub struct SequenceEdge {
    pub points: Vec<[f32; 2]>,
    pub label: Label,
    pub label_at: [f32; 2],
    pub style: MessageStyle,
}

#[derive(Clone, Debug)]
pub struct SequenceNote {
    pub rect: [f32; 4],
    pub label: Label,
}

#[derive(Clone, Debug)]
pub struct SequenceFrame {
    pub rect: [f32; 4],
    pub label: Label,
    pub divider_label: Option<Label>,
    pub divider_at: Option<[f32; 2]>,
}

#[derive(Clone, Debug)]
pub struct SequenceLayout {
    pub width: f32,
    pub height: f32,
    pub title: Option<Label>,
    pub participants: Vec<ParticipantBox>,
    pub lifelines: Vec<[f32; 3]>,
    pub edges: Vec<SequenceEdge>,
    pub notes: Vec<SequenceNote>,
    pub frames: Vec<SequenceFrame>,
}

struct OpenFrame {
    label: Label,
    top: f32,
    first: Option<usize>,
    last: Option<usize>,
    divider: Option<(f32, Label)>,
}

/// Lay out a sequence diagram: participant lanes, then one row per message, note or frame line.
pub fn sequence(sequence: &Sequence, theme: &Theme) -> Result<SequenceLayout, Error> {
    if sequence.participants.is_empty() {
        return Err(Error::plain("the sequence diagram has no participants"));
    }
    let metrics = Metrics::new(theme);
    let mut participants = Vec::with_capacity(sequence.participants.len());
    let mut x = 0.0;
    let lane_gap = 46.0;
    for participant in &sequence.participants {
        let label = wrapped(&participant.name, metrics.strong, 150.0);
        let width = (label.size[0] + 30.0).max(96.0);
        participants.push(ParticipantBox {
            rect: [x, 0.0, width, 0.0],
            label,
            actor: participant.actor,
        });
        x += width + lane_gap;
    }
    let lanes_width = (x - lane_gap).max(160.0);
    let title = sequence
        .title
        .as_deref()
        .map(|title| wrapped(title, metrics.title, lanes_width))
        .filter(|title| !title.text.is_empty());
    let mut y = title.as_ref().map_or(0.0, |title| title.size[1] + 14.0);
    let top_height = participants
        .iter()
        .map(|box_| box_.label.size[1] + if box_.actor { 34.0 } else { 22.0 })
        .fold(0.0, f32::max)
        .max(38.0);
    for box_ in &mut participants {
        box_.rect[1] = y;
        box_.rect[3] = top_height;
    }
    y += top_height + 34.0;

    let mut edges = Vec::new();
    let mut notes = Vec::new();
    let mut frames = Vec::new();
    let mut stack: Vec<OpenFrame> = Vec::new();

    for event in &sequence.events {
        match event {
            Event::Message {
                from,
                to,
                label,
                style,
            } => {
                let label = wrapped(label, metrics.label, 220.0);
                let label_height = label.size[1];
                let arrow = y + label_height + 6.0;
                if from == to {
                    // A message to itself loops out from its lane and back into it.
                    let x = participants[*from].rect[0] + participants[*from].rect[2] / 2.0;
                    edges.push(SequenceEdge {
                        points: vec![
                            [x, arrow],
                            [x + 30.0, arrow],
                            [x + 30.0, arrow + 18.0],
                            [x, arrow + 18.0],
                        ],
                        label,
                        label_at: [x + 15.0, y + label_height / 2.0],
                        style: *style,
                    });
                    y = arrow + 28.0;
                } else {
                    let a = &participants[*from].rect;
                    let b = &participants[*to].rect;
                    let ax = a[0] + a[2] / 2.0;
                    let bx = b[0] + b[2] / 2.0;
                    edges.push(SequenceEdge {
                        points: vec![[ax, arrow], [bx, arrow]],
                        label,
                        label_at: [(ax + bx) / 2.0, y + label_height / 2.0],
                        style: *style,
                    });
                    y = arrow + 20.0;
                }
                touch(&mut stack, (*from).min(*to), (*from).max(*to));
            }
            Event::Note {
                over,
                position,
                text,
            } => {
                let label = wrapped(text, metrics.small, 220.0);
                let first = over.iter().copied().min().unwrap_or(0);
                let last = over.iter().copied().max().unwrap_or(0);
                let left = participants[first].rect[0];
                let right = participants[last].rect[0] + participants[last].rect[2];
                let (rect_left, width) = match position {
                    NotePosition::Over if over.len() > 1 => {
                        let lane_left = left + participants[first].rect[2] / 2.0 - 10.0;
                        let lane_right = right - participants[last].rect[2] / 2.0 + 10.0;
                        let width = (lane_right - lane_left).max(label.size[0] + 24.0);
                        ((lane_left + lane_right - width) / 2.0, width)
                    }
                    NotePosition::Over => {
                        let center = left + (right - left) / 2.0;
                        let width = (label.size[0] + 26.0).max(120.0);
                        (center - width / 2.0, width)
                    }
                    NotePosition::Left => {
                        (left - 16.0 - label.size[0] - 20.0, label.size[0] + 20.0)
                    }
                    NotePosition::Right => (right + 16.0, label.size[0] + 20.0),
                };
                let height = label.size[1] + 16.0;
                notes.push(SequenceNote {
                    rect: [rect_left, y, width, height],
                    label,
                });
                touch(&mut stack, first, last);
                y += height + 14.0;
            }
            Event::FrameStart { kind, label } => {
                let text = if label.is_empty() {
                    kind.clone()
                } else {
                    format!("{kind} {label}")
                };
                stack.push(OpenFrame {
                    label: wrapped(&text, metrics.strong, 220.0),
                    top: y,
                    first: None,
                    last: None,
                    divider: None,
                });
                y += 26.0;
            }
            Event::FrameElse { label } => {
                if let Some(frame) = stack.last_mut() {
                    let text = wrapped(label, metrics.small, 200.0);
                    frame.divider = Some((y + 6.0, text));
                    y += 26.0;
                }
            }
            Event::FrameEnd => {
                let Some(frame) = stack.pop() else {
                    continue;
                };
                let bottom = y + 6.0;
                let first = frame.first.unwrap_or(0);
                let last = frame.last.unwrap_or(participants.len() - 1);
                let left = participants[first].rect[0] - 14.0;
                let right = participants[last].rect[0] + participants[last].rect[2] + 14.0;
                let rect = [left, frame.top, right - left, bottom - frame.top];
                if let Some(parent) = stack.last_mut() {
                    parent.first = Some(parent.first.map_or(first, |value| value.min(first)));
                    parent.last = Some(parent.last.map_or(last, |value| value.max(last)));
                }
                frames.push(SequenceFrame {
                    rect,
                    label: frame.label,
                    divider_label: frame.divider.as_ref().map(|(_, label)| label.clone()),
                    divider_at: frame.divider.map(|(at, _)| [left + 10.0, at]),
                });
                y = bottom + 12.0;
            }
        }
    }
    // An unbalanced `alt` still draws: close what is left at the bottom.
    while let Some(frame) = stack.pop() {
        let bottom = y + 6.0;
        let first = frame.first.unwrap_or(0);
        let last = frame.last.unwrap_or(participants.len() - 1);
        let left = participants[first].rect[0] - 14.0;
        let right = participants[last].rect[0] + participants[last].rect[2] + 14.0;
        frames.push(SequenceFrame {
            rect: [left, frame.top, right - left, bottom - frame.top],
            label: frame.label,
            divider_label: frame.divider.as_ref().map(|(_, label)| label.clone()),
            divider_at: frame.divider.map(|(at, _)| [left + 10.0, at]),
        });
        y = bottom + 12.0;
    }

    let mut width: f32 = participants
        .iter()
        .map(|box_| box_.rect[0] + box_.rect[2])
        .fold(0.0, f32::max);
    for edge in &edges {
        for point in &edge.points {
            width = width.max(point[0]);
        }
        if edge.points.len() == 4 {
            width = width.max(edge.label_at[0] + edge.label.size[0] / 2.0);
        }
    }
    for note in &notes {
        width = width.max(note.rect[0] + note.rect[2]);
    }
    for frame in &frames {
        width = width.max(frame.rect[0] + frame.rect[2]);
    }
    let mut minimum = 0.0f32;
    for note in &notes {
        minimum = minimum.min(note.rect[0]);
    }
    for frame in &frames {
        minimum = minimum.min(frame.rect[0]);
    }
    if minimum < 0.0 {
        let shift = -minimum + 8.0;
        for box_ in &mut participants {
            box_.rect[0] += shift;
        }
        for edge in &mut edges {
            for point in &mut edge.points {
                point[0] += shift;
            }
            edge.label_at[0] += shift;
        }
        for note in &mut notes {
            note.rect[0] += shift;
        }
        for frame in &mut frames {
            frame.rect[0] += shift;
            if let Some(at) = &mut frame.divider_at {
                at[0] += shift;
            }
        }
        width += shift;
    }
    let lifelines: Vec<[f32; 3]> = participants
        .iter()
        .map(|box_| {
            [
                box_.rect[0] + box_.rect[2] / 2.0,
                box_.rect[1] + box_.rect[3],
                y + 6.0,
            ]
        })
        .collect();
    if !width.is_finite() || !y.is_finite() || width > MAX_DIMENSION || y > MAX_DIMENSION {
        return Err(Error::plain("the sequence diagram is too large to draw"));
    }
    Ok(SequenceLayout {
        width: width + 16.0,
        height: y + 14.0,
        title,
        participants,
        lifelines,
        edges,
        notes,
        frames,
    })
}

fn touch(stack: &mut [OpenFrame], first: usize, last: usize) {
    for frame in stack.iter_mut() {
        frame.first = Some(frame.first.map_or(first, |value| value.min(first)));
        frame.last = Some(frame.last.map_or(last, |value| value.max(last)));
    }
}

// ---------------------------------------------------------------------------------------------
// Pie charts.

#[derive(Clone, Debug)]
pub struct PieLayout {
    pub width: f32,
    pub height: f32,
    pub title: Option<Label>,
    pub center: [f32; 2],
    pub radius: f32,
    /// Start and end angle of each slice in radians, clockwise from twelve o'clock.
    pub slices: Vec<[f32; 2]>,
    pub legend: Vec<LegendRow>,
}

#[derive(Clone, Debug)]
pub struct LegendRow {
    pub swatch: [f32; 4],
    pub label: Label,
    pub value: Label,
    pub at: [f32; 2],
}

/// Lay out a pie chart: the disc on the left, its legend on the right.
pub fn pie(pie: &Pie, theme: &Theme) -> Result<PieLayout, Error> {
    let metrics = Metrics::new(theme);
    let total: f32 = pie.slices.iter().map(|slice| slice.value).sum();
    if !(total.is_finite() && total > 0.0) {
        return Err(Error::plain("the pie chart adds up to zero"));
    }
    let radius = 92.0;
    let legend_rows: Vec<(Label, Label)> = pie
        .slices
        .iter()
        .map(|slice| {
            let percent = slice.value / total * 100.0;
            let value = if pie.show_data {
                format!("{:.1} ({percent:.1}%)", slice.value)
            } else {
                format!("{percent:.1}%")
            };
            (
                wrapped(&slice.label, metrics.label, 180.0),
                Label {
                    size: measured(&value, metrics.small),
                    text: value,
                },
            )
        })
        .collect();
    let name_width = legend_rows
        .iter()
        .map(|(name, _)| name.size[0])
        .fold(0.0, f32::max);
    let value_width = legend_rows
        .iter()
        .map(|(_, value)| value.size[0])
        .fold(0.0, f32::max);
    let row_height = legend_rows
        .iter()
        .map(|(name, value)| name.size[1].max(value.size[1]))
        .fold(18.0, f32::max)
        + 6.0;
    let legend_height = row_height * legend_rows.len() as f32;
    let legend_left = 16.0 + radius * 2.0 + 30.0;
    let width = legend_left + name_width + 24.0 + value_width + 12.0;
    let title = pie
        .title
        .as_deref()
        .map(|title| wrapped(title, metrics.title, width.max(220.0)))
        .filter(|title| !title.text.is_empty());
    let title_height = title.as_ref().map_or(0.0, |title| title.size[1] + 16.0);
    let height = title_height + 12.0 + (radius * 2.0).max(legend_height) + 12.0;
    if !width.is_finite() || !height.is_finite() || width > MAX_DIMENSION || height > MAX_DIMENSION
    {
        return Err(Error::plain("the pie chart is too large to draw"));
    }
    let center = [16.0 + radius, title_height + 12.0 + radius];
    let mut angle = -std::f32::consts::FRAC_PI_2;
    let mut slices = Vec::with_capacity(pie.slices.len());
    for slice in &pie.slices {
        let span = slice.value / total * std::f32::consts::TAU;
        slices.push([angle, angle + span]);
        angle += span;
    }
    let legend = legend_rows
        .into_iter()
        .enumerate()
        .map(|(index, (label, value))| LegendRow {
            swatch: [
                legend_left,
                title_height + 12.0 + index as f32 * row_height + 2.0,
                10.0,
                10.0,
            ],
            at: [
                legend_left + 18.0,
                title_height + 12.0 + index as f32 * row_height,
            ],
            label,
            value,
        })
        .collect();
    Ok(PieLayout {
        width,
        height,
        title,
        center,
        radius,
        slices,
        legend,
    })
}
