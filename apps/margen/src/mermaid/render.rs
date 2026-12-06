//! Paints laid-out diagrams with Rune shapes and text.
//!
//! One canvas carries every box, line and arrowhead in paint order (containers, then nodes, then
//! edges); the text sits in absolutely positioned elements above it so labels use the app's real
//! typography instead of a stroked approximation. Coordinates come from [`super::layout`], so a
//! label lands exactly where it was measured.

use rune::{Color, El, LineCap, Path, Shape, TextStyle, canvas, el, row, text};

use crate::theme::Theme;

use super::layout::{self, CLASS_ROW_LINE, CLASS_TITLE_BAND, Metrics, PlacedEdge, PlacedNode};
use super::parse::{Diagram, Error as DiagramError, Graph, Marker, NodeShape, Pie, Sequence};

/// The surfaces and inks a diagram paints with, derived from Obsidian's Material Gruvbox palette.
struct Palette {
    card: Color,
    node: Color,
    node_stroke: Color,
    decision: Color,
    decision_stroke: Color,
    class_head: Color,
    actor: Color,
    edge: Color,
    edge_pill: Color,
    edge_pill_stroke: Color,
    text: Color,
    muted: Color,
    cluster: Color,
    cluster_stroke: Color,
    cluster_title: Color,
    note: Color,
    note_stroke: Color,
    frame_stroke: Color,
    frame_tab: Color,
    frame_title: Color,
    start_fill: Color,
}

impl Palette {
    fn new(theme: &Theme) -> Self {
        let lift = |dark: f32, light: f32| if theme.dark { dark } else { light };
        Self {
            card: theme.bg_elevated,
            node: if theme.dark {
                crate::theme::hex("#2c2b29")
            } else {
                theme.bg_elevated.mix(theme.text_normal, 0.03)
            },
            node_stroke: theme.accent.mix(theme.border, lift(0.18, 0.12)),
            decision: if theme.dark {
                crate::theme::hex("#332c25")
            } else {
                theme.bg_elevated.mix(theme.md.bold, 0.10)
            },
            decision_stroke: theme.md.bold.mix(theme.border, lift(0.15, 0.12)),
            class_head: theme.accent.alpha(lift(0.14, 0.12)),
            // Mirrors Obsidian Material Gruvbox `--mermaid-actor` (`#504945` dark / `#d5c4a1` light).
            actor: if theme.dark {
                crate::theme::hex("#504945")
            } else {
                crate::theme::hex("#d5c4a1")
            },
            edge: theme.text_muted.mix(theme.text_normal, lift(0.15, 0.10)),
            edge_pill: theme.bg_elevated,
            edge_pill_stroke: theme.border,
            text: theme.text_normal,
            muted: theme.text_muted,
            cluster: theme.bg_primary.mix(theme.bg_elevated, 0.45),
            cluster_stroke: theme.accent.alpha(lift(0.45, 0.40)),
            cluster_title: theme.md.headings[1],
            // Mirrors Obsidian Material Gruvbox `--mermaid-note` (`#7daea3`).
            note: theme.bg_elevated.mix(theme.accent, lift(0.16, 0.14)),
            note_stroke: theme.accent,
            // Mirrors Obsidian Material Gruvbox `--mermaid-loopline` (`#7daea3`).
            frame_stroke: theme.accent.mix(theme.border, lift(0.15, 0.10)),
            frame_tab: theme.accent.alpha(lift(0.18, 0.14)),
            frame_title: theme.accent,
            start_fill: theme.md.headings[0],
        }
    }
}

/// The painted body of a parsed diagram; the caller frames it.
pub fn diagram(
    theme: &Theme,
    pane: usize,
    start: usize,
    diagram: &Diagram,
    available: Option<f32>,
) -> Result<El, DiagramError> {
    let key = format!("pane:{pane}:mermaid-{start}");
    let (frame, size) = match diagram {
        Diagram::Flow(graph) => graph_frame(theme, &key, graph),
        Diagram::Sequence(sequence) => sequence_frame(theme, &key, sequence),
        Diagram::Pie(pie) => pie_frame(theme, &key, pie),
    }?;
    Ok(fit(frame, size, available))
}

/// A drawing wider than the reading pane shrinks to fit it; below half size it scrolls instead,
/// so a wide diagram never turns into unreadable text.
fn fit(frame: El, size: [f32; 2], available: Option<f32>) -> El {
    let scale = available.map_or(1.0, |available| (available / size[0]).clamp(0.5, 1.0));
    if scale < 0.999 {
        let scaled = frame.scale(scale).origin(0.0, 0.0);
        return centered(
            el().size(size[0] * scale, size[1] * scale)
                .clip_soft(0.0)
                .child(scaled),
        );
    }
    centered(frame)
}

/// The scroll viewport for a diagram, with a drawing narrower than the pane centered in it.
fn centered(frame: El) -> El {
    el().w_full()
        .scroll_x()
        .child(row().w_full().justify_center().child(frame))
}

// ---------------------------------------------------------------------------------------------
// Graph diagrams.

fn graph_frame(theme: &Theme, key: &str, graph: &Graph) -> Result<(El, [f32; 2]), DiagramError> {
    let layout = layout::graph(graph, theme)?;
    let metrics = Metrics::new(theme);
    let palette = Palette::new(theme);
    let mut shape = Shape::new();
    for cluster in &layout.clusters {
        shape = draw_cluster(shape, cluster.rect, &palette);
    }
    for node in &layout.nodes {
        shape = draw_node(shape, node, graph.nodes[node.index].shape, &palette);
    }
    for edge in &layout.edges {
        shape = draw_edge(shape, edge, &palette);
    }
    let description = format!(
        "{} with {} nodes and {} connections. Switch to Source to read or copy the Mermaid text.",
        graph.kind.label(),
        layout.nodes.len(),
        layout.edges.len()
    );
    let mut frame = el()
        .key(format!("{key}:frame"))
        .size(layout.width, layout.height)
        .child(
            canvas(shape)
                .key(format!("{key}:canvas"))
                .role("img")
                .label(description)
                .size(layout.width, layout.height),
        );
    for cluster in &layout.clusters {
        frame = frame.child(label_at(
            format!("{key}:cluster-{}", cluster.index),
            &cluster.title.text,
            [cluster.rect[0] + 14.0, cluster.rect[1] + 7.0],
            metrics.strong,
            palette.cluster_title,
        ));
    }
    for node in &layout.nodes {
        let data = &graph.nodes[node.index];
        if matches!(data.shape, NodeShape::Start | NodeShape::End) {
            continue;
        }
        let rect = node.rect;
        if data.shape == NodeShape::Class {
            let band = CLASS_TITLE_BAND.min(rect[3]);
            frame = frame.child(label_at(
                format!("{key}:node-{}-title", node.index),
                &node.label.text,
                [
                    rect[0] + (rect[2] - node.label.size[0]) / 2.0,
                    rect[1] + (band - node.label.size[1]) / 2.0,
                ],
                metrics.strong,
                palette.text,
            ));
            for (index, row) in data.rows.iter().enumerate() {
                frame = frame.child(label_at(
                    format!("{key}:node-{}-row-{index}", node.index),
                    row,
                    [
                        rect[0] + 12.0,
                        rect[1] + CLASS_TITLE_BAND + 4.0 + index as f32 * CLASS_ROW_LINE,
                    ],
                    metrics.label,
                    palette.muted,
                ));
            }
            continue;
        }
        frame = frame.child(label_at(
            format!("{key}:node-{}", node.index),
            &node.label.text,
            [
                rect[0] + (rect[2] - node.label.size[0]) / 2.0,
                rect[1] + (rect[3] - node.label.size[1]) / 2.0,
            ],
            metrics.label,
            palette.text,
        ));
    }
    for (index, edge) in layout.edges.iter().enumerate() {
        let Some(label) = &edge.label else {
            continue;
        };
        if label.text.is_empty() {
            continue;
        }
        frame = frame.child(label_at(
            format!("{key}:edge-label-{index}"),
            &label.text,
            [
                edge.label_at[0] - label.size[0] / 2.0,
                edge.label_at[1] - label.size[1] / 2.0,
            ],
            metrics.small,
            palette.muted,
        ));
    }
    Ok((frame, [layout.width, layout.height]))
}

fn draw_cluster(mut shape: Shape, rect: [f32; 4], palette: &Palette) -> Shape {
    let path = rounded_path(rect, 8.0);
    shape = shape.fill_path(&path, palette.cluster);
    let [x, y, w, h] = rect;
    let perimeter = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
    shape = dashed(shape, &perimeter, 1.15, palette.cluster_stroke);
    shape
}

fn draw_node(shape: Shape, node: &PlacedNode, kind: NodeShape, palette: &Palette) -> Shape {
    let rect = node.rect;
    match kind {
        NodeShape::Start => {
            let at = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
            shape.fill(circle(at, 9.5, 24), palette.start_fill)
        }
        NodeShape::End => {
            let at = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
            shape
                .stroke_with(
                    circle(at, 10.0, 24),
                    true,
                    1.5,
                    LineCap::Round,
                    palette.node_stroke,
                )
                .fill(circle(at, 5.0, 18), palette.node_stroke)
        }
        NodeShape::Class => {
            let path = rounded_path(rect, 6.0);
            let mut shape = shape.fill_path(&path, palette.node);
            let band = CLASS_TITLE_BAND.min(rect[3]);
            let head = top_rounded_path([rect[0], rect[1], rect[2], band], 6.0);
            shape = shape.fill_path(&head, palette.class_head);
            shape = shape.stroke_path(&path, 1.35, LineCap::Butt, palette.node_stroke);
            if rect[3] > CLASS_TITLE_BAND + 12.0 {
                shape = shape.line(
                    [rect[0], rect[1] + CLASS_TITLE_BAND],
                    [rect[0] + rect[2], rect[1] + CLASS_TITLE_BAND],
                    1.1,
                    LineCap::Butt,
                    palette.node_stroke,
                );
            }
            shape
        }
        NodeShape::Diamond => {
            let points = vec![
                [rect[0] + rect[2] / 2.0, rect[1]],
                [rect[0] + rect[2], rect[1] + rect[3] / 2.0],
                [rect[0] + rect[2] / 2.0, rect[1] + rect[3]],
                [rect[0], rect[1] + rect[3] / 2.0],
            ];
            shape.fill(points.clone(), palette.decision).stroke_with(
                points,
                true,
                1.35,
                LineCap::Round,
                palette.decision_stroke,
            )
        }
        NodeShape::Circle => {
            let at = [rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0];
            let radius = (rect[2].min(rect[3]) / 2.0).max(1.0);
            let points = circle(at, radius, 32);
            shape.fill(points.clone(), palette.node).stroke_with(
                points,
                true,
                1.35,
                LineCap::Round,
                palette.node_stroke,
            )
        }
        NodeShape::Stadium => rounded_node(shape, rect, rect[3] / 2.0, palette),
        NodeShape::Rounded => rounded_node(shape, rect, 10.0, palette),
        NodeShape::Subroutine => {
            let mut shape = rounded_node(shape, rect, 4.0, palette);
            for x in [rect[0] + 8.0, rect[0] + rect[2] - 8.0] {
                shape = shape.line(
                    [x, rect[1] + 1.0],
                    [x, rect[1] + rect[3] - 1.0],
                    1.2,
                    LineCap::Butt,
                    palette.node_stroke,
                );
            }
            shape
        }
        NodeShape::Database => database(shape, rect, palette),
        NodeShape::Rect => rounded_node(shape, rect, 5.0, palette),
    }
}

fn rounded_node(shape: Shape, rect: [f32; 4], radius: f32, palette: &Palette) -> Shape {
    let path = rounded_path(rect, radius);
    shape.fill_path(&path, palette.node).stroke_path(
        &path,
        1.35,
        LineCap::Butt,
        palette.node_stroke,
    )
}

fn database(shape: Shape, rect: [f32; 4], palette: &Palette) -> Shape {
    let rim = (rect[3] * 0.16).clamp(4.0, 9.0);
    let cx = rect[0] + rect[2] / 2.0;
    let rx = rect[2] / 2.0;
    let mut points: Vec<[f32; 2]> = Vec::new();
    for step in 0..=14 {
        let angle = std::f32::consts::PI + std::f32::consts::PI * step as f32 / 14.0;
        points.push([cx + rx * angle.cos(), rect[1] + rim + rim * angle.sin()]);
    }
    points.push([rect[0] + rect[2], rect[1] + rect[3] - rim]);
    for step in 0..=14 {
        let angle = std::f32::consts::PI * step as f32 / 14.0;
        points.push([
            cx + rx * angle.cos(),
            rect[1] + rect[3] - rim + rim * angle.sin(),
        ]);
    }
    points.push([rect[0], rect[1] + rim]);
    let mut shape = shape.fill(points.clone(), palette.node).stroke_with(
        points,
        true,
        1.0,
        LineCap::Round,
        palette.node_stroke,
    );
    // The front rim: the lower half of the top ellipse.
    let mut rim_line = Vec::new();
    for step in 0..=14 {
        let angle = std::f32::consts::PI * step as f32 / 14.0;
        rim_line.push([cx + rx * angle.cos(), rect[1] + rim + rim * angle.sin()]);
    }
    shape = shape.stroke(rim_line, 1.0, palette.node_stroke);
    shape
}

fn draw_edge(shape: Shape, edge: &PlacedEdge, palette: &Palette) -> Shape {
    let stroke_w = edge.width.max(1.45);
    let mut shape = if edge.dashed {
        dashed(shape, &edge.points, stroke_w, palette.edge)
    } else if edge.points.len() >= 3 {
        let path = smooth_polyline(&edge.points, 9.0);
        shape.stroke_path(&path, stroke_w, LineCap::Round, palette.edge)
    } else {
        shape.stroke(edge.points.clone(), stroke_w, palette.edge)
    };
    if edge.points.len() >= 2 {
        let last = edge.points[edge.points.len() - 1];
        let before = edge.points[edge.points.len() - 2];
        shape = marker(shape, last, direction(before, last), edge.end, palette);
        let first = edge.points[0];
        let after = edge.points[1];
        shape = marker(shape, first, direction(after, first), edge.start, palette);
    }
    if let Some(label) = &edge.label
        && !label.text.is_empty()
    {
        let pill = rounded_path(
            [
                edge.label_at[0] - label.size[0] / 2.0 - 6.0,
                edge.label_at[1] - label.size[1] / 2.0 - 2.5,
                label.size[0] + 12.0,
                label.size[1] + 5.0,
            ],
            4.0,
        );
        shape = shape.fill_path(&pill, palette.edge_pill).stroke_path(
            &pill,
            1.0,
            LineCap::Butt,
            palette.edge_pill_stroke,
        );
    }
    shape
}

/// Builds a smooth polyline path with rounded quadratic corners at intermediate waypoints.
fn smooth_polyline(points: &[[f32; 2]], radius: f32) -> Path {
    let mut path = Path::new();
    if points.is_empty() {
        return path;
    }
    path = path.move_to(points[0]);
    if points.len() == 2 {
        return path.line_to(points[1]);
    }
    for i in 1..points.len() - 1 {
        let prev = points[i - 1];
        let curr = points[i];
        let next = points[i + 1];
        let d1 = ((curr[0] - prev[0]).powi(2) + (curr[1] - prev[1]).powi(2)).sqrt();
        let d2 = ((next[0] - curr[0]).powi(2) + (next[1] - curr[1]).powi(2)).sqrt();
        let r = radius.min(d1 * 0.45).min(d2 * 0.45);
        if !r.is_finite() || r < 0.5 {
            path = path.line_to(curr);
            continue;
        }
        let before = [
            curr[0] - (curr[0] - prev[0]) / d1 * r,
            curr[1] - (curr[1] - prev[1]) / d1 * r,
        ];
        let after = [
            curr[0] + (next[0] - curr[0]) / d2 * r,
            curr[1] + (next[1] - curr[1]) / d2 * r,
        ];
        path = path.line_to(before).quad_to(curr, after);
    }
    path.line_to(*points.last().unwrap())
}

fn direction(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length < 0.001 {
        [0.0, -1.0]
    } else {
        [dx / length, dy / length]
    }
}

fn marker(shape: Shape, at: [f32; 2], dir: [f32; 2], marker: Marker, palette: &Palette) -> Shape {
    let normal = [-dir[1], dir[0]];
    let point = |length: f32, spread: f32| -> [f32; 2] {
        [
            at[0] - dir[0] * length + normal[0] * spread,
            at[1] - dir[1] * length + normal[1] * spread,
        ]
    };
    match marker {
        Marker::None => shape,
        Marker::Arrow => shape.fill(vec![at, point(10.0, 4.8), point(10.0, -4.8)], palette.edge),
        Marker::OpenArrow => {
            let left = point(9.0, 4.6);
            let right = point(9.0, -4.6);
            shape
                .line(at, left, 1.4, LineCap::Round, palette.edge)
                .line(at, right, 1.4, LineCap::Round, palette.edge)
        }
        Marker::Triangle => {
            let points = vec![at, point(10.0, 5.0), point(10.0, -5.0)];
            shape.fill(points.clone(), palette.card).stroke_with(
                points,
                true,
                1.2,
                LineCap::Round,
                palette.edge,
            )
        }
        Marker::Diamond | Marker::FilledDiamond => {
            let points = vec![at, point(6.0, 4.0), point(12.0, 0.0), point(6.0, -4.0)];
            if marker == Marker::Diamond {
                shape.fill(points.clone(), palette.card).stroke_with(
                    points,
                    true,
                    1.1,
                    LineCap::Round,
                    palette.edge,
                )
            } else {
                shape.fill(points, palette.edge)
            }
        }
        Marker::Cross => {
            let a = point(-5.0, 4.5);
            let b = point(5.0, -4.5);
            let c = point(5.0, 4.5);
            let d = point(-5.0, -4.5);
            shape.line(a, b, 1.4, LineCap::Round, palette.edge).line(
                c,
                d,
                1.4,
                LineCap::Round,
                palette.edge,
            )
        }
    }
}

fn dashed(shape: Shape, points: &[[f32; 2]], width: f32, color: Color) -> Shape {
    const DASH: f32 = 6.0;
    const GAP: f32 = 4.0;
    let cycle = DASH + GAP;
    let mut shape = shape;
    let mut phase = 0.0f32;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if !length.is_finite() || length < 0.01 {
            continue;
        }
        let unit = [(b[0] - a[0]) / length, (b[1] - a[1]) / length];
        let mut walked = 0.0;
        while walked < length - 0.01 {
            let run = if phase < DASH {
                (DASH - phase).min(length - walked)
            } else {
                (cycle - phase).min(length - walked)
            };
            if phase < DASH {
                shape = shape.line(
                    [a[0] + unit[0] * walked, a[1] + unit[1] * walked],
                    [
                        a[0] + unit[0] * (walked + run),
                        a[1] + unit[1] * (walked + run),
                    ],
                    width,
                    LineCap::Butt,
                    color,
                );
            }
            walked += run;
            phase += run;
            if phase >= cycle {
                phase -= cycle;
            }
        }
    }
    shape
}

// ---------------------------------------------------------------------------------------------
// Sequence diagrams.

fn sequence_frame(
    theme: &Theme,
    key: &str,
    sequence: &Sequence,
) -> Result<(El, [f32; 2]), DiagramError> {
    let layout = layout::sequence(sequence, theme)?;
    let metrics = Metrics::new(theme);
    let palette = Palette::new(theme);
    let mut shape = Shape::new();
    for frame in &layout.frames {
        shape = draw_frame(shape, frame, &palette);
    }
    for lifeline in &layout.lifelines {
        shape = dashed(
            shape,
            &[[lifeline[0], lifeline[1]], [lifeline[0], lifeline[2]]],
            1.0,
            palette.cluster_stroke,
        );
    }
    for participant in &layout.participants {
        let path = rounded_path(participant.rect, 5.0);
        shape = shape.fill_path(&path, palette.actor).stroke_path(
            &path,
            1.35,
            LineCap::Butt,
            palette.node_stroke,
        );
        if participant.actor {
            let inner = [
                participant.rect[0] + 3.0,
                participant.rect[1] + 3.0,
                participant.rect[2] - 6.0,
                participant.rect[3] - 6.0,
            ];
            let path = rounded_path(inner, 3.0);
            shape = shape.stroke_path(&path, 1.0, LineCap::Butt, palette.node_stroke);
        }
    }
    for note in &layout.notes {
        let path = rounded_path(note.rect, 4.0);
        shape = shape.fill_path(&path, palette.note).stroke_path(
            &path,
            1.0,
            LineCap::Butt,
            palette.note_stroke,
        );
        let [x, y, width, _] = note.rect;
        let fold = 9.0f32.min(note.rect[2] / 3.0).min(note.rect[3] / 3.0);
        shape = shape
            .line(
                [x + width - fold, y],
                [x + width - fold, y + fold],
                1.0,
                LineCap::Butt,
                palette.note_stroke,
            )
            .line(
                [x + width - fold, y + fold],
                [x + width, y + fold],
                1.0,
                LineCap::Butt,
                palette.note_stroke,
            );
    }
    for edge in &layout.edges {
        shape = if edge.style.dashed {
            dashed(shape, &edge.points, 1.2, palette.edge)
        } else {
            shape.stroke(edge.points.clone(), 1.2, palette.edge)
        };
        if edge.points.len() >= 2 {
            let last = edge.points[edge.points.len() - 1];
            let before = edge.points[edge.points.len() - 2];
            let dir = direction(before, last);
            let end = if edge.style.cross {
                Marker::Cross
            } else if edge.style.open {
                Marker::OpenArrow
            } else {
                Marker::Arrow
            };
            shape = marker(shape, last, dir, end, &palette);
        }
    }
    // A message label sits over the lane it crosses; a card-colored pill keeps it legible.
    for edge in &layout.edges {
        if edge.label.text.is_empty() {
            continue;
        }
        shape = shape.rounded_rect(
            [
                edge.label_at[0] - edge.label.size[0] / 2.0 - 4.0,
                edge.label_at[1] - edge.label.size[1] / 2.0 - 1.0,
                edge.label.size[0] + 8.0,
                edge.label.size[1] + 2.0,
            ],
            3.0,
            palette.card,
        );
    }
    for frame in &layout.frames {
        if let (Some(label), Some(at)) = (&frame.divider_label, frame.divider_at) {
            shape = shape.rounded_rect(
                [
                    at[0] - 4.0,
                    at[1] - label.size[1] / 2.0 - 1.0,
                    label.size[0] + 8.0,
                    label.size[1] + 2.0,
                ],
                3.0,
                palette.card,
            );
        }
    }

    let description = format!(
        "Sequence diagram with {} participants and {} messages.",
        layout.participants.len(),
        layout.edges.len()
    );
    let mut frame = el()
        .key(format!("{key}:frame"))
        .size(layout.width, layout.height)
        .child(
            canvas(shape)
                .key(format!("{key}:canvas"))
                .role("img")
                .label(description)
                .size(layout.width, layout.height),
        );
    if let Some(title) = &layout.title {
        frame = frame.child(label_at(
            format!("{key}:title"),
            &title.text,
            [(layout.width - title.size[0]) / 2.0, 2.0],
            metrics.title,
            palette.text,
        ));
    }
    for (index, participant) in layout.participants.iter().enumerate() {
        frame = frame.child(label_at(
            format!("{key}:participant-{index}"),
            &participant.label.text,
            [
                participant.rect[0] + (participant.rect[2] - participant.label.size[0]) / 2.0,
                participant.rect[1] + (participant.rect[3] - participant.label.size[1]) / 2.0,
            ],
            metrics.strong,
            palette.text,
        ));
    }
    for (index, edge) in layout.edges.iter().enumerate() {
        if edge.label.text.is_empty() {
            continue;
        }
        frame = frame.child(label_at(
            format!("{key}:message-{index}"),
            &edge.label.text,
            [
                edge.label_at[0] - edge.label.size[0] / 2.0,
                edge.label_at[1] - edge.label.size[1] / 2.0,
            ],
            metrics.label,
            palette.text,
        ));
    }
    for (index, note) in layout.notes.iter().enumerate() {
        frame = frame.child(label_at(
            format!("{key}:note-{index}"),
            &note.label.text,
            [
                note.rect[0] + (note.rect[2] - note.label.size[0]) / 2.0,
                note.rect[1] + (note.rect[3] - note.label.size[1]) / 2.0,
            ],
            metrics.small,
            palette.text,
        ));
    }
    for (index, frame_box) in layout.frames.iter().enumerate() {
        frame = frame.child(label_at(
            format!("{key}:frame-label-{index}"),
            &frame_box.label.text,
            [frame_box.rect[0] + 10.0, frame_box.rect[1] + 4.0],
            metrics.strong,
            palette.frame_title,
        ));
        if let (Some(label), Some(at)) = (&frame_box.divider_label, frame_box.divider_at) {
            frame = frame.child(label_at(
                format!("{key}:frame-divider-{index}"),
                &label.text,
                [at[0], at[1] - label.size[1] / 2.0],
                metrics.small,
                palette.muted,
            ));
        }
    }
    Ok((frame, [layout.width, layout.height]))
}

fn draw_frame(mut shape: Shape, frame: &layout::SequenceFrame, palette: &Palette) -> Shape {
    let path = rounded_path(frame.rect, 6.0);
    shape = shape.stroke_path(&path, 1.0, LineCap::Butt, palette.frame_stroke);
    let tab = [
        frame.rect[0],
        frame.rect[1],
        (frame.label.size[0] + 20.0).min(frame.rect[2]),
        20.0,
    ];
    let tab_path = top_rounded_path(tab, 6.0);
    shape = shape.fill_path(&tab_path, palette.frame_tab).stroke_path(
        &tab_path,
        1.0,
        LineCap::Butt,
        palette.frame_stroke,
    );
    if let Some(at) = frame.divider_at {
        shape = dashed(
            shape,
            &[
                [frame.rect[0], at[1]],
                [frame.rect[0] + frame.rect[2], at[1]],
            ],
            1.0,
            palette.frame_stroke,
        );
    }
    shape
}

// ---------------------------------------------------------------------------------------------
// Pie charts.

fn pie_frame(theme: &Theme, key: &str, pie: &Pie) -> Result<(El, [f32; 2]), DiagramError> {
    let layout = layout::pie(pie, theme)?;
    let metrics = Metrics::new(theme);
    let palette = Palette::new(theme);
    let slices = slice_colors(theme, pie.slices.len());
    let mut shape = Shape::new();
    for (index, [start, end]) in layout.slices.iter().enumerate() {
        let points = wedge(layout.center, layout.radius, *start, *end);
        shape = shape.fill(points, slices[index]);
    }
    for [start, _] in &layout.slices {
        let edge = [
            layout.center[0] + layout.radius * start.cos(),
            layout.center[1] + layout.radius * start.sin(),
        ];
        shape = shape.line(layout.center, edge, 1.5, LineCap::Butt, palette.card);
    }
    for (index, row) in layout.legend.iter().enumerate() {
        shape = shape.rounded_rect(row.swatch, 2.0, slices[index]);
    }
    let mut frame = el()
        .key(format!("{key}:frame"))
        .size(layout.width, layout.height)
        .child(
            canvas(shape)
                .key(format!("{key}:canvas"))
                .role("img")
                .label(format!("Pie chart with {} slices.", pie.slices.len()))
                .size(layout.width, layout.height),
        );
    if let Some(title) = &layout.title {
        frame = frame.child(label_at(
            format!("{key}:title"),
            &title.text,
            [(layout.width - title.size[0]) / 2.0, 2.0],
            metrics.title,
            palette.text,
        ));
    }
    for (index, row) in layout.legend.iter().enumerate() {
        frame = frame.child(label_at(
            format!("{key}:legend-{index}"),
            &row.label.text,
            [row.at[0], row.at[1] + 1.0],
            metrics.label,
            palette.text,
        ));
        frame = frame.child(label_at(
            format!("{key}:value-{index}"),
            &row.value.text,
            [layout.width - 14.0 - row.value.size[0], row.at[1] + 2.0],
            metrics.small,
            palette.muted,
        ));
    }
    Ok((frame, [layout.width, layout.height]))
}

fn wedge(center: [f32; 2], radius: f32, start: f32, end: f32) -> Vec<[f32; 2]> {
    let span = end - start;
    let steps = ((span / 0.08).ceil() as usize).clamp(2, 96);
    let mut points = vec![center];
    for step in 0..=steps {
        let angle = start + span * step as f32 / steps as f32;
        points.push([
            center[0] + radius * angle.cos(),
            center[1] + radius * angle.sin(),
        ]);
    }
    points
}

/// Material Gruvbox categorical palette for pie slices (matches Obsidian's Gruvbox hues).
fn slice_colors(theme: &Theme, count: usize) -> Vec<Color> {
    let dark = [
        crate::theme::hex("#7daea3"),
        crate::theme::hex("#e78a4e"),
        crate::theme::hex("#a9b665"),
        crate::theme::hex("#d3869b"),
        crate::theme::hex("#d8a657"),
        crate::theme::hex("#ea6962"),
        crate::theme::hex("#89b482"),
    ];
    let light = [
        crate::theme::hex("#45707a"),
        crate::theme::hex("#c35e0a"),
        crate::theme::hex("#6c782e"),
        crate::theme::hex("#945e80"),
        crate::theme::hex("#b47109"),
        crate::theme::hex("#c14a4a"),
        crate::theme::hex("#4c7a5d"),
    ];
    let palette = if theme.dark { dark } else { light };
    (0..count)
        .map(|index| palette[index % palette.len()])
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Source.

/// The raw Mermaid block, styled like a code block so a reader can copy it.
pub fn source(theme: &Theme, pane: usize, start: usize, source: &str) -> El {
    el().key(format!("pane:{pane}:mermaid-{start}:source-block"))
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(6.0)
        .px(12.0)
        .py(10.0)
        .child(
            text(source.to_owned())
                .font(theme.code())
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        )
}

// ---------------------------------------------------------------------------------------------
// Shared helpers.

fn label_at(key: String, value: &str, at: [f32; 2], style: TextStyle, color: Color) -> El {
    text(value.to_owned())
        .key(key)
        .inert()
        .absolute(at[0], at[1])
        .font(style)
        .color(color)
        .nowrap()
}

fn circle(center: [f32; 2], radius: f32, segments: usize) -> Vec<[f32; 2]> {
    (0..segments)
        .map(|step| {
            let angle = step as f32 / segments as f32 * std::f32::consts::TAU;
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect()
}

/// A box with rounded top corners and square bottom edges, for a frame's label tab.
fn top_rounded_path([x, y, width, height]: [f32; 4], radius: f32) -> Path {
    let radius = radius.max(0.0).min(width / 2.0).min(height);
    Path::new()
        .move_to([x + radius, y])
        .line_to([x + width - radius, y])
        .quad_to([x + width, y], [x + width, y + radius])
        .line_to([x + width, y + height])
        .line_to([x, y + height])
        .line_to([x, y + radius])
        .quad_to([x, y], [x + radius, y])
        .close()
}

fn rounded_path([x, y, width, height]: [f32; 4], radius: f32) -> Path {
    let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0).max(0.0);
    Path::new()
        .move_to([x + radius, y])
        .line_to([x + width - radius, y])
        .quad_to([x + width, y], [x + width, y + radius])
        .line_to([x + width, y + height - radius])
        .quad_to([x + width, y + height], [x + width - radius, y + height])
        .line_to([x + radius, y + height])
        .quad_to([x, y + height], [x, y + height - radius])
        .line_to([x, y + radius])
        .quad_to([x, y], [x + radius, y])
        .close()
}
