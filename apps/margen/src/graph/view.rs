//! The graph pane: a canvas of dots and edges, node labels, the floating toolbar, a count HUD,
//! and the settings popover.
//!
//! Painting reads the visibility cache [`GraphState`] keeps (no per-frame filter matching) and
//! stacks five layers, back to front: muted edges and their arrowheads, muted dots, the links of
//! the hovered note with their arrowheads, then the hovered note, its neighbours and the current
//! note. Every edge is clipped to the pane and long diagonals are split into short collinear
//! pieces before they become GPU segments, so a zoomed-in vault never paints huge bounding boxes.

use rune::{
    Align, Color, Drag, El, Icon, LineCap, MagnifyEvent, Phase, PointerEvent, ScrollSpec, Shape,
    Tx, WheelEvent, canvas, col, el, icon, row, text, text_input,
};

use crate::i18n::{Msg, t};
use crate::icons;
use crate::notes_ops::localized;
use crate::theme::{self, Theme};
use crate::{State, pane_key, pane_viewport};

use super::{
    GraphColorMode, GraphData, GraphScope, GraphState, LABEL_LIMIT, alpha_at_spacing,
    circle_intersects_view, edge_color, folder_color, node_color, radius_at_spacing, tag_color,
};

/// Settings sections, as bits of [`GraphState::settings_sections`].
pub(super) const SECTION_FILTERS: u8 = 1;
pub(super) const SECTION_GROUPS: u8 = 1 << 1;
pub(super) const SECTION_DISPLAY: u8 = 1 << 2;
pub(super) const SECTION_FORCES: u8 = 1 << 3;
/// Filters and groups start open: they hold the controls people reach for first.
pub(super) const SECTIONS_OPEN_BY_DEFAULT: u8 = SECTION_FILTERS | SECTION_GROUPS;

/// Largest screen bounding box, in square points, one edge segment may cover. Rune shades a
/// segment's whole AABB, so a long diagonal is split into collinear pieces under this area.
const SEGMENT_AABB_AREA: f32 = 6000.0;
/// Cell size, in points, of the grid that rejects overlapping labels.
const LABEL_CELL: f32 = 8.0;
const LABEL_HEIGHT: f32 = 16.0;

/// A target with a ring around a dot: the neighbourhood of one note.
static LOCAL_ICON: Icon = Icon {
    name: "margen-graph-local",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="1.9" stroke="currentColor"/>
        <circle cx="8" cy="8" r="5.2" stroke="currentColor"/>
        <path d="M8 1v1.4M8 13.6V15M1 8h1.4M13.6 8H15" stroke="currentColor" stroke-linecap="round"/>"#,
};

pub fn view(theme: &Theme, state: &State, pane: usize, tab_id: u64) -> El {
    let graph = &state.graph;
    let mut root = col()
        .key(pane_viewport(pane))
        .role("tabpanel")
        .label(t(Msg::GraphView))
        .labelled_by(format!("pane:{pane}:tab:{tab_id}"))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .fill(theme.bg_primary)
        .on_key_preview(move |state: &mut State, event, tx| {
            if event.key != rune::Key::Escape
                || tx.key_repeat()
                || !state.graph.settings_open(tab_id)
            {
                return false;
            }
            state.graph.toggle_settings(tab_id);
            tx.focus(pane_key(pane, "graph-settings"), true);
            true
        });
    let frame = graph
        .data
        .as_deref()
        .map(|data| GraphFrame::new(graph, data, pane, tab_id));
    let shape = frame
        .as_ref()
        .map_or_else(Shape::new, |frame| frame.shape(theme));
    root = root.child(canvas_view(state, pane, tab_id, shape));
    match &frame {
        None => {
            root = root.child(empty(
                theme,
                localized("Loading graph...", "Cargando el grafo..."),
            ))
        }
        Some(frame) if !frame.has_matches => {
            let message = if frame.data.is_empty() {
                localized("No notes to graph yet", "Aún no hay notas para el grafo")
            } else if graph.scope_len(frame.data.len()) == 0 {
                localized(
                    "Open a note to use the local graph",
                    "Abrí una nota para ver su grafo local",
                )
            } else {
                localized("No matching notes", "No hay notas que coincidan")
            };
            root = root.child(empty(theme, message));
        }
        Some(frame) => {
            for label in frame.labels(theme, pane) {
                root = root.child(label);
            }
            root = root.child(hud(theme, graph, frame.data, frame.focus, pane));
        }
    }
    root = root.child(toolbar(theme, graph, pane, tab_id));
    if graph.settings_open(tab_id) {
        root = root.child(filters(theme, state, pane));
    }
    root
}

fn empty(theme: &Theme, message: &str) -> El {
    col()
        .w_full()
        .h_full()
        .inert()
        .center()
        .child(text(message).font(theme.ui(400.0)).color(theme.text_faint))
}

/// Floating top-right controls: local scope, re-layout, fit and the settings popover.
fn toolbar(theme: &Theme, graph: &GraphState, pane: usize, tab: u64) -> El {
    let open = graph.settings_open(tab);
    let local = matches!(graph.scope, GraphScope::Local { .. });
    row()
        .key(pane_key(pane, "graph-toolbar"))
        .role("toolbar")
        .label(localized("Graph controls", "Controles del grafo"))
        .pin(None, Some(GRAPH_INSET), Some(GRAPH_INSET), None)
        .gap(2.0)
        .padding(2.0)
        .radius(theme::CONTROL_RADIUS + 2.0)
        .fill(theme.bg_primary.alpha(0.88))
        .border(1.0, theme.border.alpha(0.55))
        .child(
            crate::widgets::icon_toggle(
                theme,
                &pane_key(pane, "graph-local"),
                if local {
                    localized("Show global graph", "Ver grafo global")
                } else {
                    localized("Show local graph", "Ver grafo local")
                },
                &LOCAL_ICON,
                local,
            )
            .role("switch")
            .checked(local)
            .on_press(|state: &mut State| state.graph.toggle_local()),
        )
        .child(
            crate::widgets::icon_button(
                theme,
                &pane_key(pane, "graph-animate"),
                localized("Animate layout", "Animar distribución"),
                &icons::REFRESH,
            )
            .on_press(|state: &mut State| state.graph.reanimate()),
        )
        .child(
            crate::widgets::icon_button(
                theme,
                &pane_key(pane, "graph-fit"),
                localized("Fit graph", "Centrar grafo"),
                &icons::FIT,
            )
            .help_keys(["0"])
            .on_press_tx(move |state: &mut State, tx| {
                let size = state.graph.view_size_for(pane);
                state.graph.fit_animated(size);
                tx.focus(super::canvas_key(pane), true);
            }),
        )
        .child(
            crate::widgets::icon_toggle(
                theme,
                &pane_key(pane, "graph-settings"),
                localized("Graph settings", "Ajustes del grafo"),
                &icons::SETTINGS,
                open,
            )
            .expanded(open)
            .controls(pane_key(pane, "graph-filters"))
            .on_press_tx(move |state: &mut State, tx| {
                state.graph.toggle_settings(tab);
                if !open {
                    tx.focus(pane_key(pane, "graph-filter"), true);
                }
            }),
        )
}

/// What the bottom-left HUD reads: the filtered counts, then the folder and link count of the
/// hovered note.
fn hud_text(graph: &GraphState, data: &GraphData, focus: Option<usize>) -> String {
    let (notes, links) = graph.visible_stats();
    let es = crate::i18n::active() == crate::i18n::Lang::Es;
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let (note, notes_word, link, links_word) = if es {
        ("nota", "notas", "enlace", "enlaces")
    } else {
        ("note", "notes", "link", "links")
    };
    let mut line = format!(
        "{} · {}",
        count(notes, note, notes_word),
        count(links, link, links_word)
    );
    if let Some(node) = focus.and_then(|index| data.nodes.get(index)) {
        if !node.folder.is_empty() {
            line.push_str(" · ");
            line.push_str(&node.folder);
        }
        line.push_str(" · ");
        line.push_str(&count(node.neighbors.len(), link, links_word));
    }
    line
}

fn hud(
    theme: &Theme,
    graph: &GraphState,
    data: &GraphData,
    focus: Option<usize>,
    pane: usize,
) -> El {
    row()
        .key(pane_key(pane, "graph-hud"))
        .inert()
        .pin(Some(GRAPH_INSET), None, None, Some(GRAPH_INSET))
        .h(24.0)
        .px(10.0)
        .items_center()
        .radius(12.0)
        .fill(theme.bg_elevated.alpha(0.78))
        .border(1.0, theme.border.alpha(0.6))
        .child(
            text(hud_text(graph, data, focus))
                .font(theme.ui_small(400.0).features("'tnum' 1"))
                .color(theme.text_muted)
                .nowrap(),
        )
}

fn canvas_view(state: &State, pane: usize, tab: u64, shape: Shape) -> El {
    let data = state.graph.data.as_ref();
    let count = data.map_or(0, |data| state.graph.scope_len(data.len()));
    let description = match crate::i18n::active() {
        crate::i18n::Lang::Es => format!(
            "Grafo de {count} notas. Las flechas desplazan, más y menos acercan, Intro abre la nota resaltada."
        ),
        crate::i18n::Lang::En => format!(
            "Graph of {count} notes. Arrow keys pan, plus and minus zoom, Enter opens the highlighted note."
        ),
    };
    canvas(shape)
        .key(super::canvas_key(pane))
        .role("img")
        .label(description)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .pixel_snap(false)
        .focusable(true)
        .no_focus_ring()
        .cursor(state.graph.canvas_cursor(tab))
        .on_layout_tx(move |state: &mut State, [_, _, width, height], _tx| {
            let is_active = state.active_pane == pane;
            state
                .graph
                .set_pane_view_size(pane, [width, height], is_active);
        })
        .on_pointer_move_local(move |state: &mut State, event: PointerEvent, tx| {
            if super::canvas_tab(state, pane) != Some(tab) {
                tx.live_only();
                return;
            }
            let graph = &mut state.graph;
            let size = graph.view_size_for(pane);
            let hit = graph.hover_at(tab, [event.x, event.y], size);
            if !graph.set_hover(tab, hit) {
                tx.live_only();
            }
        })
        .on_hover_change(move |state: &mut State, hovered, _| {
            if !hovered {
                state.graph.clear_hover(tab);
            }
        })
        .on_drag(
            move |state: &mut State, drag: &mut rune::Drag, tx: &mut Tx| {
                super::drag(state, pane, tab, drag, tx);
            },
        )
        .on_secondary_press_local(move |state: &mut State, event, tx| {
            if super::canvas_tab(state, pane) != Some(tab) {
                return;
            }
            let graph = &state.graph;
            if let Some(index) = graph.hit_in([event.x, event.y], graph.view_size_for(pane))
                && let Some(data) = &graph.data
            {
                let path = data.nodes[index].path.clone();
                state.set_active_pane(pane);
                state.open_note_menu(path, false, event.window(), tx);
            }
        })
        .on_wheel(move |state: &mut State, event: WheelEvent, tx: &mut Tx| {
            if event.mods.cmd || event.mods.ctrl || (event.dx == 0.0 && event.dy == 0.0) {
                // Ctrl + wheel arrives as a magnify gesture too.
                tx.live_only();
                return true;
            }
            if event.touch {
                state.graph.pan(event.dx, event.dy);
            } else if event.dy != 0.0 {
                let sensitivity = if event.precise { 0.0025 } else { 0.0045 };
                let factor = (-event.dy * sensitivity).exp();
                let size = state.graph.view_size_for(pane);
                state.graph.zoom_in(factor, [event.x, event.y], size);
                let hit = state.graph.hover_at(tab, [event.x, event.y], size);
                state.graph.set_hover(tab, hit);
            }
            true
        })
        .on_magnify(
            move |state: &mut State, event: MagnifyEvent, _tx: &mut Tx| {
                let size = state.graph.view_size_for(pane);
                state
                    .graph
                    .zoom_in(1.0 + event.delta, [event.x, event.y], size);
                true
            },
        )
}

/// Arrowhead triangles batched into one `Shape::triangles` op per layer.
#[derive(Default)]
struct Arrows {
    points: Vec<[f32; 2]>,
    colors: Vec<Color>,
}

impl Arrows {
    /// A chevron whose tip sits just outside the target dot, when the edge is long enough to
    /// carry one without crowding either dot.
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        r_from: f32,
        r_to: f32,
        size: f32,
        view: [f32; 2],
        color: Color,
    ) {
        let delta = [to[0] - from[0], to[1] - from[1]];
        let len = delta[0].hypot(delta[1]);
        if !len.is_finite() || len <= r_from + r_to + 10.0 {
            return;
        }
        let u = [delta[0] / len, delta[1] / len];
        let back = r_to + 2.0;
        let tip = [to[0] - u[0] * back, to[1] - u[1] * back];
        if tip[0] < -size || tip[1] < -size || tip[0] > view[0] + size || tip[1] > view[1] + size {
            return;
        }
        let length = size * 1.7;
        let half = size * 0.82;
        let base = [tip[0] - u[0] * length, tip[1] - u[1] * length];
        let normal = [-u[1], u[0]];
        self.points.extend([
            tip,
            [base[0] + normal[0] * half, base[1] + normal[1] * half],
            [base[0] - normal[0] * half, base[1] - normal[1] * half],
        ]);
        self.colors.push(color);
    }

    fn paint(self, shape: Shape) -> Shape {
        if self.colors.is_empty() {
            shape
        } else {
            shape.triangles(self.points, self.colors)
        }
    }
}

/// Clip a projected edge to the pane and paint it as short collinear segments.
fn segment(
    mut shape: Shape,
    a: [f32; 2],
    b: [f32; 2],
    size: [f32; 2],
    width: f32,
    color: Color,
) -> Shape {
    let Some((a, b)) = super::clip_segment(a, b, size) else {
        return shape;
    };
    if (b[0] - a[0]).abs() < 1.0 || (b[1] - a[1]).abs() < 1.0 {
        // Axis-aligned bounds are already tight.
        return shape.line(a, b, width, LineCap::Butt, color);
    }
    for (from, to) in super::subdivided_segments(a, b, SEGMENT_AABB_AREA) {
        shape = shape.line(from, to, width, LineCap::Butt, color);
    }
    shape
}

fn disc(shape: Shape, at: [f32; 2], radius: f32, color: Color) -> Shape {
    // Rune paints a rounded quad directly. Polygon dots require tessellation per frame.
    let diameter = 2.0 * radius;
    shape.rounded_rect(
        [at[0] - radius, at[1] - radius, diameter, diameter],
        radius,
        color,
    )
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Project once per frame. Edges and labels share the same filtered screen positions as dots.
struct GraphFrame<'a> {
    graph: &'a GraphState,
    data: &'a GraphData,
    dots: Vec<Option<[f32; 2]>>,
    size: [f32; 2],
    spacing: f32,
    /// The note the hover highlight is painted for, fading in and out with `fade`.
    hover: Option<usize>,
    fade: f32,
    /// The note under the pointer or keyboard right now: its label gets the pill.
    focus: Option<usize>,
    current: Option<usize>,
    has_matches: bool,
}

impl<'a> GraphFrame<'a> {
    fn new(graph: &'a GraphState, data: &'a GraphData, pane: usize, tab: u64) -> Self {
        let size = graph.view_size_for(pane);
        let slots = graph.cached_visible_slots();
        let current_path = graph.current.as_deref();
        let mut dots = vec![None; data.len()];
        let mut current = None;
        for &index in slots.iter() {
            if let Some(&point) = graph.positions.get(index) {
                dots[index] = Some(graph.screen_in(point, size));
                if current.is_none() && current_path == Some(data.nodes[index].path.as_str()) {
                    current = Some(index);
                }
            }
        }
        let has_matches = !slots.is_empty();
        drop(slots);
        let shown = |index: &usize| dots.get(*index).is_some_and(Option::is_some);
        let hover = graph
            .hover_visual
            .filter(|_| graph.hover_visual_tab == Some(tab))
            .filter(shown);
        let focus = graph
            .hovered
            .filter(|_| graph.hovered_tab == Some(tab))
            .filter(shown);
        Self {
            graph,
            data,
            size,
            spacing: graph.spacing(data),
            fade: if hover.is_some() {
                graph.hover_fade.clamp(0.0, 1.0)
            } else {
                0.0
            },
            hover,
            focus,
            current,
            has_matches,
            dots,
        }
    }

    fn is_neighbor(&self, index: usize) -> bool {
        self.hover.is_some_and(|hover| {
            self.data.nodes[hover]
                .neighbors
                .binary_search(&(index as u32))
                .is_ok()
        })
    }

    /// Radius as hit testing sees it, kept at least a point wide so a dot never vanishes.
    fn radius(&self, index: usize) -> f32 {
        (radius_at_spacing(self.data, index, self.spacing) * self.graph.display.node_size).max(1.0)
    }

    fn dot(&self, index: usize) -> Option<([f32; 2], f32)> {
        let at = self.dots[index]?;
        let radius = self.radius(index);
        circle_intersects_view(at, radius + 4.0, self.size).then_some((at, radius))
    }

    /// The dot colour before any hover: one colour, or a colour per folder or tag.
    fn base_color(&self, theme: &Theme, index: usize) -> Color {
        let graph = self.graph;
        match color_mode(graph) {
            GraphColorMode::Uniform => theme.graph_node,
            GraphColorMode::Folder => {
                folder_color(graph.node_group_index(&self.data.nodes[index]), theme.dark)
            }
            GraphColorMode::Tag => graph
                .tag_groups
                .get(index)
                .copied()
                .flatten()
                .map_or(theme.graph_node, |group| tag_color(group, theme.dark)),
        }
    }

    fn arrow_size(&self) -> f32 {
        (self.spacing * 0.09).clamp(3.0, 6.0) * self.graph.display.link_thickness.sqrt()
    }

    fn shape(&self, theme: &Theme) -> Shape {
        let graph = self.graph;
        let display = graph.display;
        let thickness = display.link_thickness;
        let fade = self.fade;
        let mut shape = Shape::new();

        // Edges fade smoothly with zoom instead of popping off, and long diagonals fade first
        // at overview zoom so clusters stay readable. A hovered note still shows every link.
        let zoom = smoothstep(1.5, 7.0, self.spacing);
        let detail = alpha_at_spacing(self.spacing);
        let edges = graph.edges(self.data);
        let dirs = graph.edge_dirs(self.data);
        let arrow_size = self.arrow_size();
        let mut highlighted = Vec::new();
        let mut arrows = Arrows::default();

        // 1. Muted edges and their arrowheads.
        for &edge in graph.cached_visible_edges().iter() {
            let [from, to] = edges[edge];
            let (from, to) = (from as usize, to as usize);
            let (Some(a), Some(b)) = (self.dots[from], self.dots[to]) else {
                continue;
            };
            if self.hover.is_some_and(|hover| hover == from || hover == to) {
                highlighted.push(edge);
                continue;
            }
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            let near = (1.5 - length / (self.spacing * 4.0)).clamp(0.0, 1.0);
            let opacity = zoom * detail.powi(2).max(near);
            // Toward the muted link colour while another note is hovered.
            let color = theme
                .graph_edge
                .mix(edge_color(theme, self.hover, edges[edge]), fade);
            if color.a * opacity < 0.012 {
                continue;
            }
            let color = color.alpha(color.a * opacity);
            shape = segment(shape, a, b, self.size, thickness.max(0.5), color);
            if display.show_arrows {
                let dir = dirs.get(edge).copied().unwrap_or(0);
                let ink = color.alpha((color.a * 1.6).min(1.0));
                let (ra, rb) = (self.radius(from), self.radius(to));
                if dir & 1 != 0 {
                    arrows.push(a, b, ra, rb, arrow_size, self.size, ink);
                }
                if dir & 2 != 0 {
                    arrows.push(b, a, rb, ra, arrow_size, self.size, ink);
                }
            }
        }
        shape = arrows.paint(shape);

        // 2. Muted dots: everything but the hovered note, its neighbours and the current note.
        let current_path = graph.current.as_deref();
        let lifted = |index: usize| {
            Some(index) == self.current
                || Some(index) == self.hover
                || (fade > 0.0 && self.is_neighbor(index))
        };
        for &index in graph.cached_visible_slots().iter() {
            if lifted(index) {
                continue;
            }
            let Some((at, radius)) = self.dot(index) else {
                continue;
            };
            let mut color = self.base_color(theme, index);
            if fade > 0.0 {
                let muted = node_color(theme, graph, self.data, index, current_path, self.hover);
                color = color.mix(color.alpha(muted.a), fade);
            }
            shape = disc(shape, at, radius, color);
        }

        // 3. The hovered note's links, in the accent and a little heavier.
        let mut arrows = Arrows::default();
        let hot = self.hover.map_or(theme.graph_edge, |hover| {
            let edge = [hover as u32, hover as u32];
            theme
                .graph_edge
                .mix(edge_color(theme, Some(hover), edge), fade)
        });
        let hot_width = thickness.max(0.5) * (1.0 + 0.45 * fade);
        for edge in highlighted {
            let [from, to] = edges[edge];
            let (from, to) = (from as usize, to as usize);
            let (Some(a), Some(b)) = (self.dots[from], self.dots[to]) else {
                continue;
            };
            shape = segment(shape, a, b, self.size, hot_width, hot);
            // 4. Arrowheads on the highlighted links.
            if display.show_arrows {
                let dir = dirs.get(edge).copied().unwrap_or(0);
                let (ra, rb) = (self.radius(from), self.radius(to));
                let ink = hot.alpha((hot.a * 1.15).min(1.0));
                if dir & 1 != 0 {
                    arrows.push(a, b, ra, rb, arrow_size, self.size, ink);
                }
                if dir & 2 != 0 {
                    arrows.push(b, a, rb, ra, arrow_size, self.size, ink);
                }
            }
        }
        shape = arrows.paint(shape);

        // 5. Neighbours, then the current note, then the hovered note on top.
        if let Some(hover) = self.hover
            && fade > 0.0
        {
            for &neighbor in &self.data.nodes[hover].neighbors {
                let index = neighbor as usize;
                if Some(index) == self.current {
                    continue;
                }
                let Some((at, radius)) = self.dot(index) else {
                    continue;
                };
                let base = self.base_color(theme, index);
                // Uniform dots brighten toward the neighbour ink; group colours stay pure.
                let color = if color_mode(graph) == GraphColorMode::Uniform {
                    let lit = node_color(theme, graph, self.data, index, current_path, Some(hover));
                    base.mix(lit, 0.6 * fade)
                } else {
                    base
                };
                shape = disc(shape, at, radius, color);
            }
        }
        if let Some(index) = self.current
            && Some(index) != self.hover
            && let Some((at, radius)) = self.dot(index)
        {
            shape = disc(shape, at, radius + 3.0, theme.accent.alpha(0.22));
            shape = disc(shape, at, radius, theme.accent);
        }
        if let Some(index) = self.hover
            && let Some((at, radius)) = self.dot(index)
        {
            let base = if Some(index) == self.current {
                theme.accent
            } else {
                self.base_color(theme, index)
            };
            shape = disc(
                shape,
                at,
                radius + 4.5 * fade,
                theme.accent.alpha(0.28 * fade),
            );
            shape = disc(shape, at, radius + 1.0 * fade, base.mix(theme.accent, fade));
        }
        shape
    }

    /// Labels in priority order: the hovered note, its neighbours, the current note, then the
    /// best-linked hubs. Text fades in with zoom, earlier or later by the text fade threshold.
    fn labels(&self, theme: &Theme, pane: usize) -> Vec<El> {
        let threshold = self.graph.display.text_fade_threshold;
        let alpha = alpha_at_spacing(self.spacing * 2f32.powf(threshold * 0.5));
        let normal = alpha > 0.12;
        let lead = self.focus.or(self.hover);
        if lead.is_none() && !normal {
            return Vec::new();
        }
        let neighbors = self
            .hover
            .filter(|_| self.fade > 0.0)
            .map_or(&[][..], |hover| &self.data.nodes[hover].neighbors[..]);
        let order = lead
            .into_iter()
            .chain(neighbors.iter().map(|&index| index as usize))
            .chain(self.current.filter(|_| normal))
            .chain(
                normal
                    .then_some(self.graph.label_order.iter().copied())
                    .into_iter()
                    .flatten(),
            );

        let mut seen = vec![0_u64; self.data.len().div_ceil(64)];
        let mut grid = LabelGrid::new(self.size);
        let mut labels = Vec::new();
        let mut pill = None;
        for index in order {
            let (word, bit) = (index / 64, 1_u64 << (index % 64));
            if seen[word] & bit != 0 {
                continue;
            }
            seen[word] |= bit;
            let Some((at, radius)) = self.dot(index) else {
                continue;
            };
            let node = &self.data.nodes[index];
            let leading = lead == Some(index);
            let width = (node.title.chars().count() as f32 * 7.0 + 8.0)
                .clamp(36.0, 280.0)
                .min(self.size[0]);
            let left = (at[0] - width / 2.0).clamp(0.0, (self.size[0] - width).max(0.0));
            let below = at[1] + radius + 4.0;
            let top = if below + LABEL_HEIGHT <= self.size[1] {
                below
            } else {
                at[1] - radius - LABEL_HEIGHT - 3.0
            };
            let rect = [left - 3.0, top, width + 6.0, LABEL_HEIGHT];
            if !leading && !grid.free(rect) {
                continue;
            }
            grid.mark(rect);
            let key = pane_key(pane, &format!("graph-label-{index}"));
            let font = rune::TextStyle {
                size: 12.0,
                ..theme.ui(if leading { 500.0 } else { 400.0 })
            }
            .lh(LABEL_HEIGHT);
            if leading {
                pill = Some(
                    row()
                        .key(key)
                        .inert()
                        .absolute(left - 6.0, top - 2.0)
                        .w(width + 12.0)
                        .h(LABEL_HEIGHT + 4.0)
                        .px(6.0)
                        .center()
                        .radius(6.0)
                        .fill(theme.bg_elevated.alpha(0.92))
                        .border(1.0, theme.border)
                        .child(
                            text(node.title.clone())
                                .font(font)
                                .color(theme.text_normal)
                                .align(Align::Center)
                                .nowrap()
                                .truncate(),
                        ),
                );
                continue;
            }
            let neighbor = self.is_neighbor(index);
            let (color, opacity) = if neighbor {
                (
                    theme.text_muted.mix(theme.text_normal, self.fade),
                    alpha + (1.0 - alpha) * self.fade,
                )
            } else if Some(index) == self.current {
                (theme.text_normal, alpha * (1.0 - 0.5 * self.fade))
            } else {
                (theme.text_muted, alpha * (1.0 - 0.7 * self.fade))
            };
            if opacity < 0.02 {
                continue;
            }
            labels.push(
                text(node.title.clone())
                    .key(key)
                    .inert()
                    .absolute(left, top)
                    .w(width)
                    .align(Align::Center)
                    .font(font)
                    .color(color)
                    .opacity(opacity)
                    .nowrap()
                    .truncate(),
            );
            if labels.len() + usize::from(pill.is_some()) >= LABEL_LIMIT {
                break;
            }
        }
        // The pill paints last so it sits above every other label.
        labels.extend(pill);
        labels
    }
}

/// A coarse occupancy bitmap of the pane: a label is placed only where no earlier label sits,
/// in constant time per label instead of a scan of every placed one.
struct LabelGrid {
    cols: usize,
    rows: usize,
    bits: Vec<u64>,
}

impl LabelGrid {
    fn new(size: [f32; 2]) -> Self {
        let cols = (size[0].max(0.0) / LABEL_CELL).ceil().max(1.0) as usize;
        let rows = (size[1].max(0.0) / LABEL_CELL).ceil().max(1.0) as usize;
        Self {
            cols,
            rows,
            bits: vec![0; (cols * rows).div_ceil(64)],
        }
    }

    /// The rows and columns `[x, y, w, h]` covers, clamped to the pane.
    fn span(&self, [x, y, w, h]: [f32; 4]) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let span = |start: f32, len: f32, count: usize| {
            let first = (start / LABEL_CELL).floor().max(0.0) as usize;
            let last = ((start + len) / LABEL_CELL).ceil().max(0.0) as usize;
            first.min(count)..last.min(count)
        };
        (span(y, h, self.rows), span(x, w, self.cols))
    }

    fn free(&self, rect: [f32; 4]) -> bool {
        let (rows, cols) = self.span(rect);
        rows.into_iter().all(|row| {
            cols.clone().all(|col| {
                let cell = row * self.cols + col;
                self.bits[cell / 64] & (1 << (cell % 64)) == 0
            })
        })
    }

    fn mark(&mut self, rect: [f32; 4]) {
        let (rows, cols) = self.span(rect);
        for row in rows {
            for col in cols.clone() {
                let cell = row * self.cols + col;
                self.bits[cell / 64] |= 1 << (cell % 64);
            }
        }
    }
}

#[cfg(test)]
pub(super) fn shape(theme: &Theme, graph: &GraphState, pane: usize) -> Shape {
    graph.data.as_deref().map_or_else(Shape::new, |data| {
        GraphFrame::new(graph, data, pane, graph.hovered_tab.unwrap_or(0)).shape(theme)
    })
}

const GRAPH_INSET: f32 = 12.0;
const FILTERS_TOP: f32 = GRAPH_INSET + theme::BUTTON_SIZE + 12.0;
const FILTERS_WIDTH: f32 = 264.0;
const FILTERS_PADDING: f32 = 12.0;
const SHOW_LISTS_MIN_WIDTH: f32 = 480.0;
const OPTION_LIST_HEIGHT: f32 = 120.0;
const OPTION_ROW_HEIGHT: f32 = 24.0;
/// Folders or tags the colour legend lists before it summarizes the rest.
const LEGEND_LIMIT: usize = 6;
/// Depths the local graph offers. `GraphState::set_scope` clamps deeper requests to two.
const LOCAL_DEPTHS: [u8; 2] = [1, 2];
const SLIDER_TRACK_HEIGHT: f32 = 18.0;
const SLIDER_KNOB: f32 = 12.0;

/// A narrow pane hides the folder and tag lists, unless one of them holds the active filter:
/// a filter that applies stays visible where it can be cleared.
fn show_filter_lists(graph: &super::GraphState, width: f32) -> bool {
    width <= 0.0
        || width >= SHOW_LISTS_MIN_WIDTH
        || graph.folder_filter.is_some()
        || graph.tag_filter.is_some()
}

/// The settings popover: Filters, Groups, Display and Forces as collapsible sections in one
/// scrolling card bounded by the pane.
fn filters(theme: &Theme, state: &State, pane: usize) -> El {
    let graph = &state.graph;
    let view_size = graph.view_size_for(pane);
    let width = FILTERS_WIDTH.min((view_size[0] - 2.0 * GRAPH_INSET).max(0.0));
    let inner = (width - 2.0 * FILTERS_PADDING).max(60.0);

    let mut card = col()
        .key(pane_key(pane, "graph-filters"))
        .role("group")
        .label(localized("Graph settings", "Ajustes del grafo"))
        .pin(None, Some(FILTERS_TOP), Some(GRAPH_INSET), None)
        .w(width)
        .padding(FILTERS_PADDING)
        .gap(6.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(10.0)
        .box_shadow(theme.menu_shadow());

    let sections: [(u8, &str, &str, &str); 4] = [
        (SECTION_FILTERS, "filters", "Filters", "Filtros"),
        (SECTION_GROUPS, "groups", "Groups", "Grupos"),
        (SECTION_DISPLAY, "display", "Display", "Visualización"),
        (SECTION_FORCES, "forces", "Forces", "Fuerzas"),
    ];
    for (position, (bit, name, en, es)) in sections.into_iter().enumerate() {
        let open = graph.section_open(bit);
        if position > 0 {
            card = card.child(hairline(theme));
        }
        card = card.child(section_header(
            theme,
            pane,
            bit,
            name,
            localized(en, es),
            open,
        ));
        if !open {
            continue;
        }
        let body = match bit {
            SECTION_FILTERS => filters_section(theme, graph, pane, view_size),
            SECTION_GROUPS => groups_section(theme, graph, pane),
            SECTION_DISPLAY => display_section(theme, graph, pane, inner),
            _ => forces_section(theme, graph, pane, inner),
        };
        card = card.child(
            body.key(pane_key(pane, &format!("graph-section-{name}-body")))
                .w_full()
                .gap(10.0)
                .pb(6.0),
        );
    }

    // A short pane scrolls the card instead of cutting off its last controls.
    if view_size[1] > 0.0 {
        card = card
            .max_h((view_size[1] - FILTERS_TOP - GRAPH_INSET).max(180.0))
            .scroll(ScrollSpec::default())
            .scroll_edge_fade(12.0);
    }
    card
}

/// An accordion header: the chevron turns down while the section is open.
fn section_header(theme: &Theme, pane: usize, bit: u8, name: &str, title: &str, open: bool) -> El {
    row()
        .key(pane_key(pane, &format!("graph-section-{name}")))
        .role("button")
        .label(title)
        .expanded(open)
        .controls(pane_key(pane, &format!("graph-section-{name}-body")))
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(28.0)
        .px(4.0)
        .mx(-4.0)
        .gap(6.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .hover_group_pointer()
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .focus_border(theme.text_faint)
        .on_press(move |state: &mut State| state.graph.toggle_section(bit))
        .child(
            icon(
                if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                },
                12.0,
            )
            .color(theme.text_faint)
            .group_color(theme.text_muted),
        )
        .child(
            text(title.to_owned())
                .font(theme.ui(600.0))
                .color(if open {
                    theme.text_normal
                } else {
                    theme.text_muted
                })
                .group_color(theme.text_normal)
                .grow(1.0)
                .nowrap(),
        )
}

fn filters_section(theme: &Theme, graph: &GraphState, pane: usize, view_size: [f32; 2]) -> El {
    let field = text_input(&graph.filter, theme.ui(400.0))
        .key(pane_key(pane, "graph-filter"))
        .label(localized("Search files", "Buscar archivos"))
        .placeholder(
            localized("Search files...", "Buscar archivos..."),
            theme.text_faint,
        )
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.3))
        .single_line()
        .h(theme::CONTROL_HEIGHT)
        .px(9.0)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .focus_border(theme.text_faint)
        .radius(theme::CONTROL_RADIUS)
        .on_edit(|state: &mut State| {
            state.graph.reset_hover();
            &mut state.graph.filter
        });

    let mut body = col()
        .child(field)
        .child(scope_switch(theme, graph.scope, pane));
    if let GraphScope::Local { depth } = graph.scope {
        body = body.child(depth_row(theme, depth, pane));
    }

    let show_lists = show_filter_lists(graph, view_size[0]);
    let folders = graph.available_folders();
    if show_lists && !folders.is_empty() {
        let options = folders
            .iter()
            .map(|folder| {
                // A nested folder names its parents, as the list only holds folders that have
                // notes: `Notes/UX` must not read as a child of the row above it.
                let (parent, name) = match folder.rsplit_once('/') {
                    Some((parent, name)) => (Some(parent.replace('/', " / ")), name),
                    None => (None, folder.as_str()),
                };
                (folder.clone(), name.to_owned(), parent)
            })
            .collect();
        body = body.child(option_list(
            theme,
            pane,
            "graph-folder",
            t(Msg::GraphFolder),
            graph.folder_filter.as_deref(),
            options,
            |state, folder| state.graph.set_folder_filter(folder),
        ));
    }
    let tags = graph.available_tags();
    if show_lists && !tags.is_empty() {
        let options = tags
            .iter()
            .map(|tag| (tag.clone(), format!("#{tag}"), None))
            .collect();
        body = body.child(option_list(
            theme,
            pane,
            "graph-tag",
            t(Msg::GraphTag),
            graph.tag_filter.as_deref(),
            options,
            |state, tag| state.graph.set_tag_filter(tag),
        ));
    }
    body.child(switch_row(
        theme,
        pane_key(pane, "graph-orphans"),
        localized("Orphans", "Huérfanas"),
        graph.show_orphans,
        |state| {
            state.graph.reset_hover();
            state.graph.show_orphans = !state.graph.show_orphans;
        },
    ))
}

/// The colour mode the dots use. `color_by_folder` set directly still means folder colours.
fn color_mode(graph: &GraphState) -> GraphColorMode {
    if graph.color_by_folder {
        GraphColorMode::Folder
    } else {
        graph.display.color_mode
    }
}

fn groups_section(theme: &Theme, graph: &GraphState, pane: usize) -> El {
    let mode = color_mode(graph);
    let segment = |key: &str, label: &str, help: &str, value: GraphColorMode| {
        let active = mode == value;
        segment_button(theme, pane_key(pane, key), label, help, active).on_press(
            move |state: &mut State| {
                if value == GraphColorMode::Folder {
                    // Pressing the active Folder segment turns folder colours back off.
                    state.graph.toggle_color_by_folder();
                } else {
                    state.graph.set_color_mode(value);
                }
            },
        )
    };
    let modes = row()
        .key(pane_key(pane, "graph-color-mode"))
        .role("radiogroup")
        .label(localized("Color nodes by", "Colorear nodos por"))
        .w_full()
        .padding(2.0)
        .gap(2.0)
        .radius(8.0)
        .fill(theme.track)
        .child(segment(
            "graph-color-uniform",
            localized("Uniform", "Uniforme"),
            localized("One colour for every note", "Un color para todas las notas"),
            GraphColorMode::Uniform,
        ))
        .child(segment(
            "graph-color-by-folder",
            t(Msg::GraphFolder),
            t(Msg::GraphColorByFolder),
            GraphColorMode::Folder,
        ))
        .child(segment(
            "graph-color-tag",
            t(Msg::GraphTag),
            localized("Color by first tag", "Color por la primera etiqueta"),
            GraphColorMode::Tag,
        ));
    let mut body = col().child(modes);

    let entries: Vec<(String, Color)> = match mode {
        GraphColorMode::Uniform => Vec::new(),
        GraphColorMode::Folder => graph
            .folder_groups
            .iter()
            .map(|(folder, &group)| (folder.clone(), folder_color(group, theme.dark)))
            .collect(),
        GraphColorMode::Tag => graph
            .tags
            .iter()
            .enumerate()
            .map(|(group, tag)| (format!("#{tag}"), tag_color(group, theme.dark)))
            .collect(),
    };
    if !entries.is_empty() {
        let mut legend = col()
            .key(pane_key(pane, "graph-legend"))
            .role("list")
            .label(localized("Color legend", "Leyenda de colores"))
            .w_full()
            .gap(2.0);
        for (name, color) in entries.iter().take(LEGEND_LIMIT) {
            legend = legend.child(
                row()
                    .role("listitem")
                    .label(name.clone())
                    .w_full()
                    .h(18.0)
                    .gap(8.0)
                    .items_center()
                    .child(el().size(8.0, 8.0).radius(4.0).fill(*color).a11y_hidden())
                    .child(
                        text(name.clone())
                            .font(theme.ui_small(400.0))
                            .color(theme.text_muted)
                            .grow(1.0)
                            .min_w(0.0)
                            .nowrap()
                            .truncate(),
                    ),
            );
        }
        if entries.len() > LEGEND_LIMIT {
            let more = entries.len() - LEGEND_LIMIT;
            legend = legend.child(
                text(match crate::i18n::active() {
                    crate::i18n::Lang::Es => format!("y {more} más"),
                    crate::i18n::Lang::En => format!("and {more} more"),
                })
                .font(theme.ui_small(400.0))
                .color(theme.text_faint)
                .pl(16.0),
            );
        }
        body = body.child(legend);
    }
    body
}

fn display_section(theme: &Theme, graph: &GraphState, pane: usize, width: f32) -> El {
    let display = graph.display;
    col()
        .child(switch_row(
            theme,
            pane_key(pane, "graph-arrows"),
            localized("Arrows", "Flechas"),
            display.show_arrows,
            |state| {
                let show = !state.graph.display.show_arrows;
                state.graph.set_show_arrows(show);
            },
        ))
        .child(slider(
            theme,
            SliderSpec {
                key: pane_key(pane, "graph-text-fade"),
                label: localized("Text fade threshold", "Umbral de texto"),
                value: display.text_fade_threshold,
                range: [-3.0, 3.0],
                step: 0.1,
                signed: true,
                width,
            },
            |graph, value| graph.set_text_fade_threshold(value),
        ))
        .child(slider(
            theme,
            SliderSpec {
                key: pane_key(pane, "graph-node-size"),
                label: localized("Node size", "Tamaño de nodos"),
                value: display.node_size,
                range: [0.4, 2.5],
                step: 0.05,
                signed: false,
                width,
            },
            |graph, value| graph.set_node_size(value),
        ))
        .child(slider(
            theme,
            SliderSpec {
                key: pane_key(pane, "graph-link-thickness"),
                label: localized("Link thickness", "Grosor de enlaces"),
                value: display.link_thickness,
                range: [0.4, 3.0],
                step: 0.05,
                signed: false,
                width,
            },
            |graph, value| graph.set_link_thickness(value),
        ))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(text_button(
                    theme,
                    pane_key(pane, "graph-display-animate"),
                    localized("Animate", "Animar"),
                    true,
                    |state| state.graph.reanimate(),
                ))
                .child(text_button(
                    theme,
                    pane_key(pane, "graph-display-reset"),
                    localized("Reset", "Restablecer"),
                    false,
                    |state| state.graph.reset_display(),
                )),
        )
}

fn forces_section(theme: &Theme, graph: &GraphState, pane: usize, width: f32) -> El {
    let forces = graph.forces;
    let spec =
        |key: &str, label: &'static str, value: f32, range: [f32; 2], step: f32| SliderSpec {
            key: pane_key(pane, key),
            label,
            value,
            range,
            step,
            signed: false,
            width,
        };
    col()
        .child(slider(
            theme,
            spec(
                "graph-center-force",
                localized("Center force", "Fuerza central"),
                forces.center_force,
                [0.0, 1.0],
                0.05,
            ),
            |graph, value| graph.set_center_force(value),
        ))
        .child(slider(
            theme,
            spec(
                "graph-repel-force",
                localized("Repel force", "Fuerza de repulsión"),
                forces.repel_force,
                [0.0, 20.0],
                0.5,
            ),
            |graph, value| graph.set_repel_force(value),
        ))
        .child(slider(
            theme,
            spec(
                "graph-link-force",
                localized("Link force", "Fuerza de enlace"),
                forces.link_force,
                [0.0, 1.0],
                0.05,
            ),
            |graph, value| graph.set_link_force(value),
        ))
        .child(slider(
            theme,
            spec(
                "graph-link-distance",
                localized("Link distance", "Distancia de enlace"),
                forces.link_distance,
                [0.25, 3.0],
                0.05,
            ),
            |graph, value| graph.set_link_distance(value),
        ))
        .child(row().w_full().child(text_button(
            theme,
            pane_key(pane, "graph-forces-reset"),
            localized("Reset", "Restablecer"),
            false,
            |state| state.graph.reset_forces(),
        )))
}

struct SliderSpec {
    key: String,
    label: &'static str,
    value: f32,
    range: [f32; 2],
    step: f32,
    /// Show a sign on the readout, for a value centred on zero.
    signed: bool,
    /// Track width in points; the knob is placed against it.
    width: f32,
}

fn slider_readout(value: f32, step: f32, signed: bool) -> String {
    let decimals = if step >= 0.1 { 1 } else { 2 };
    // Snap a value within half a step of zero, so the readout never shows `-0.0`.
    let value = if value.abs() < step / 2.0 { 0.0 } else { value };
    if signed && value != 0.0 {
        format!("{value:+.decimals$}")
    } else {
        format!("{value:.decimals$}")
    }
}

/// A compact slider: drag or click the track, Left and Right step it, Home and End jump to the
/// ends. The value reads out beside the label.
fn slider(theme: &Theme, spec: SliderSpec, set: fn(&mut GraphState, f32)) -> El {
    let SliderSpec {
        key,
        label,
        value,
        range: [min, max],
        step,
        signed,
        width,
    } = spec;
    let span = (max - min).max(f32::EPSILON);
    let frac = ((value - min) / span).clamp(0.0, 1.0);
    let travel = (width - SLIDER_KNOB).max(0.0);
    let quantize = move |raw: f32| {
        let steps = ((raw.clamp(min, max) - min) / step).round();
        (min + steps * step).clamp(min, max)
    };
    let readout = slider_readout(value, step, signed);
    let bar_top = (SLIDER_TRACK_HEIGHT - 4.0) / 2.0;
    let knob_fill = if theme.dark {
        theme::hex("#fbf1c7")
    } else {
        Color::WHITE
    };
    let track = el()
        .key(key.clone())
        .role("slider")
        .label(label)
        .a11y_value(readout.clone())
        .range_value(f64::from(value), f64::from(min), f64::from(max))
        .range_step(f64::from(step))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .w(width)
        .h(SLIDER_TRACK_HEIGHT)
        .radius(6.0)
        .focus_border(theme.text_faint)
        .on_step(move |state: &mut State, delta: i32, _: &mut Tx| {
            set(&mut state.graph, quantize(value + delta as f32 * step));
        })
        .on_step_limit(move |state: &mut State, to_max: bool, _: &mut Tx| {
            set(&mut state.graph, if to_max { max } else { min });
        })
        .on_set_value(move |state: &mut State, target: f64, _: &mut Tx| {
            set(&mut state.graph, quantize(target as f32));
        })
        .on_drag(move |state: &mut State, drag: &mut Drag, _: &mut Tx| {
            let at = (drag.x - SLIDER_KNOB / 2.0) / (drag.w - SLIDER_KNOB).max(f32::EPSILON);
            let next = quantize(min + at.clamp(0.0, 1.0) * span);
            if matches!(drag.phase, Phase::Down | Phase::Move | Phase::Up) {
                set(&mut state.graph, next);
            }
        })
        .child(
            el().w(width)
                .h(4.0)
                .absolute(0.0, bar_top)
                .radius(2.0)
                .fill(theme.border)
                .a11y_hidden(),
        )
        .child(
            el().w((SLIDER_KNOB / 2.0 + frac * travel).min(width))
                .h(4.0)
                .absolute(0.0, bar_top)
                .radius(2.0)
                .fill(theme.accent)
                .a11y_hidden(),
        )
        .child(
            el().size(SLIDER_KNOB, SLIDER_KNOB)
                .absolute(frac * travel, (SLIDER_TRACK_HEIGHT - SLIDER_KNOB) / 2.0)
                .radius(SLIDER_KNOB / 2.0)
                .fill(knob_fill)
                .border(1.0, theme.border)
                .box_shadow(rune::Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 2.0,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.3),
                    inset: false,
                })
                .a11y_hidden(),
        );
    col()
        .key(format!("{key}:control"))
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .a11y_hidden()
                .child(
                    text(label.to_owned())
                        .font(theme.ui(400.0))
                        .color(theme.text_normal)
                        .shrink()
                        .min_w(0.0)
                        .nowrap()
                        .truncate(),
                )
                .child(
                    text(readout)
                        .font(theme.ui_small(500.0).features("'tnum' 1"))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        )
        .child(track)
}

/// A compact text button; `primary` takes the accent.
fn text_button(
    theme: &Theme,
    key: String,
    label: &str,
    primary: bool,
    press: fn(&mut State),
) -> El {
    let (fill, hover, ink, border) = if primary {
        (
            theme.accent,
            theme.accent_hover,
            theme.on_accent,
            theme.accent,
        )
    } else {
        (
            theme.control_bg,
            theme.control_hover,
            theme.text_normal,
            theme.border,
        )
    };
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .h(26.0)
        .px(12.0)
        .center()
        .radius(theme::CONTROL_RADIUS)
        .fill(fill)
        .border(1.0, border)
        .hover_fill(hover)
        .press_fill(if primary {
            theme.accent_press
        } else {
            theme.control_press
        })
        .press_scale(0.97)
        .focus_border(theme.text_faint)
        .on_press(press)
        .child(
            text(label.to_owned())
                .font(theme.ui(500.0))
                .color(ink)
                .nowrap(),
        )
}

fn hairline(theme: &Theme) -> El {
    el().w_full().h(1.0).fill(theme.border).a11y_hidden()
}

/// One half (or third) of a recessed segmented track, the active one raised.
fn segment_button(theme: &Theme, key: String, label: &str, help: &str, active: bool) -> El {
    row()
        .key(key)
        .role("radio")
        .label(label)
        .help(help)
        .help_above()
        .checked(active)
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .h(24.0)
        .center()
        .radius(6.0)
        .fill(if active {
            theme.raised
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                theme.border
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(if active {
            theme.raised
        } else {
            theme.item_hover
        })
        .press_scale(0.97)
        .focus_border(theme.text_faint)
        .child(
            text(label.to_owned())
                .font(theme.ui(if active { 500.0 } else { 400.0 }))
                .color(if active {
                    theme.text_normal
                } else {
                    theme.text_muted
                })
                .nowrap(),
        )
}

/// Global or Local as one recessed track, the active half raised.
fn scope_switch(theme: &Theme, scope: GraphScope, pane: usize) -> El {
    let local = matches!(scope, GraphScope::Local { .. });
    let segment = |key: &str, label: &str, help: &str, active: bool, next: GraphScope| {
        segment_button(theme, pane_key(pane, key), label, help, active).on_press(
            move |state: &mut State| {
                // Pressing the active half keeps the current depth.
                if !active {
                    state.graph.set_scope(next);
                }
            },
        )
    };
    row()
        .key(pane_key(pane, "graph-scope"))
        .role("radiogroup")
        .label(localized("Graph scope", "Alcance del grafo"))
        .w_full()
        .padding(2.0)
        .gap(2.0)
        .radius(8.0)
        .fill(theme.track)
        .child(segment(
            "graph-scope-global",
            t(Msg::GraphGlobal),
            localized("Every note in the vault", "Todas las notas de la bóveda"),
            !local,
            GraphScope::Global,
        ))
        .child(segment(
            "graph-scope-local",
            t(Msg::GraphLocal),
            localized(
                "Notes linked to the active note",
                "Notas enlazadas con la nota activa",
            ),
            local,
            GraphScope::Local { depth: 1 },
        ))
}

/// How many links out the local graph reaches: quiet figures, the chosen one on its pill in
/// full ink, as the segmented controls mark theirs.
fn depth_row(theme: &Theme, depth: u8, pane: usize) -> El {
    let mut choices = row()
        .role("radiogroup")
        .label(t(Msg::GraphDepth))
        .gap(2.0)
        .items_center();
    for value in LOCAL_DEPTHS {
        let active = value == depth;
        choices = choices.child(
            col()
                .key(pane_key(pane, &format!("graph-depth-{value}")))
                .role("radio")
                .label(value.to_string())
                .help(if value == 1 {
                    localized("Direct links only", "Solo enlaces directos")
                } else {
                    localized(
                        "Links of links, two steps out",
                        "Enlaces de enlaces, a dos pasos",
                    )
                })
                .help_above()
                .checked(active)
                .focusable(true)
                .press_on_return()
                .w(26.0)
                .h(24.0)
                .center()
                .radius(theme::CONTROL_RADIUS)
                .fill(if active {
                    theme.item_active
                } else {
                    rune::Color::TRANSPARENT
                })
                .hover_fill(if active {
                    theme.item_active
                } else {
                    theme.item_hover
                })
                .press_fill(theme.item_active)
                .focus_border(theme.text_faint)
                .on_press(move |state: &mut State| state.graph.set_local_depth(value))
                .child(
                    text(value.to_string())
                        .font(
                            theme
                                .ui(if active { 600.0 } else { 400.0 })
                                .features("'tnum' 1"),
                        )
                        .color(if active {
                            theme.text_normal
                        } else {
                            theme.text_muted
                        })
                        .nowrap(),
                ),
        );
    }
    row()
        .w_full()
        .h(24.0)
        .items_center()
        .justify_between()
        .child(
            text(t(Msg::GraphDepth))
                .font(theme.ui(400.0))
                .color(theme.text_normal),
        )
        .child(choices)
}

/// A labelled single-choice list: `All`, then every option. Long lists scroll inside a fixed
/// height so the card never outgrows the pane.
#[allow(clippy::too_many_arguments)]
fn option_list(
    theme: &Theme,
    pane: usize,
    prefix: &str,
    title: &str,
    selected: Option<&str>,
    options: Vec<(String, String, Option<String>)>,
    pick: fn(&mut State, Option<String>),
) -> El {
    let selected = selected.map(str::to_lowercase);
    let mut list = col()
        .key(pane_key(pane, &format!("{prefix}s")))
        .role("radiogroup")
        .label(title.to_owned())
        .w_full()
        .min_h(0.0)
        .max_h(OPTION_LIST_HEIGHT)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(12.0)
        .child(option_row(
            theme,
            pane_key(pane, &format!("{prefix}-all")),
            t(Msg::GraphAll),
            None,
            None,
            selected.is_none(),
            pick,
        ));
    for (index, (value, name, parent)) in options.into_iter().enumerate() {
        let active = selected.as_deref() == Some(value.to_lowercase().as_str());
        list = list.child(option_row(
            theme,
            pane_key(pane, &format!("{prefix}-{index}")),
            &name,
            Some(value),
            parent,
            active,
            pick,
        ));
    }
    col()
        .w_full()
        .gap(4.0)
        .child(
            text(title.to_owned())
                .font(theme.ui_small(600.0))
                .color(theme.text_muted)
                .w_full(),
        )
        .child(list)
}

fn option_row(
    theme: &Theme,
    key: String,
    name: &str,
    value: Option<String>,
    parent: Option<String>,
    active: bool,
    pick: fn(&mut State, Option<String>),
) -> El {
    let label = value.clone().unwrap_or_else(|| name.to_owned());
    let mut line = row()
        .key(key)
        .role("radio")
        .label(label.clone())
        .checked(active)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(OPTION_ROW_HEIGHT)
        .px(6.0)
        .gap(4.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .hover_group_pointer()
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .focus_border(theme.text_faint)
        .on_press(move |state: &mut State| pick(state, value.clone()));
    if let Some(parent) = parent {
        line = line.child(
            text(format!("{parent} /"))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
                .shrink()
                .min_w(0.0)
                .nowrap()
                .truncate(),
        );
    }
    line = line.child(
        text(name.to_owned())
            .font(theme.ui(if active { 600.0 } else { 400.0 }))
            .color(if active {
                theme.text_normal
            } else {
                theme.text_muted
            })
            .group_color(theme.text_normal)
            .grow(1.0)
            .min_w(0.0)
            .nowrap()
            .truncate()
            .help_when_truncated(label),
    );
    if active {
        line = line.child(icon(&icons::CHECK, 12.0).color(theme.accent));
    }
    line
}

fn switch_row(theme: &Theme, key: String, label: &str, on: bool, toggle: fn(&mut State)) -> El {
    row()
        .key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .focusable(true)
        .w_full()
        .h(26.0)
        .px(4.0)
        .mx(-4.0)
        .items_center()
        .justify_between()
        .radius(theme::CONTROL_RADIUS)
        .fill(rune::Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.99)
        .focus_border(theme.text_faint)
        .on_press(toggle)
        .child(
            text(label.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_normal),
        )
        .child(
            row()
                .w(theme::TOGGLE_WIDTH)
                .h(theme::TOGGLE_HEIGHT)
                .radius(theme::TOGGLE_HEIGHT / 2.0)
                .fill(if on { theme.accent } else { theme.border })
                .items_center()
                .child(
                    el().size(theme::TOGGLE_KNOB, theme::TOGGLE_KNOB)
                        .radius(theme::TOGGLE_KNOB / 2.0)
                        .fill(if on {
                            theme.on_accent
                        } else {
                            theme.text_muted
                        })
                        .ml(if on {
                            theme::TOGGLE_WIDTH - theme::TOGGLE_KNOB - 2.0
                        } else {
                            2.0
                        }),
                ),
        )
}

#[cfg(test)]
mod view_tests {
    use super::super::*;
    use rune::{Env, Runtime};

    fn click(rt: &mut Runtime<State>, key: &str) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing graph control {key}"))
            .rect;
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        rt.frame(0.0);
    }

    #[test]
    fn graph_filter_controls_switch_scope_depth_folder_tag_and_coloring() {
        let state = State::open(vec![crate::fixture::root()], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.update(|state, tx| {
            let pane = open(state);
            tx.focus(canvas_key(pane), true);
        });
        for _ in 0..3 {
            rt.frame(0.0);
        }

        click(&mut rt, "pane:0:graph-settings");
        click(&mut rt, "pane:0:graph-scope-local");
        assert_eq!(rt.state.graph.scope, GraphScope::Local { depth: 1 });
        assert!(rt.find("pane:0:graph-depth-2").is_some());

        click(&mut rt, "pane:0:graph-depth-2");
        assert_eq!(rt.state.graph.scope, GraphScope::Local { depth: 2 });

        click(&mut rt, "pane:0:graph-scope-global");
        assert_eq!(rt.state.graph.scope, GraphScope::Global);

        assert!(!rt.state.graph.color_by_folder);
        click(&mut rt, "pane:0:graph-color-by-folder");
        assert!(rt.state.graph.color_by_folder);
        click(&mut rt, "pane:0:graph-color-by-folder");
        assert!(!rt.state.graph.color_by_folder);

        let folders = rt.state.graph.available_folders();
        assert!(!folders.is_empty());
        click(&mut rt, "pane:0:graph-folder-0");
        assert_eq!(
            rt.state.graph.folder_filter.as_deref(),
            Some(folders[0].as_str())
        );
        click(&mut rt, "pane:0:graph-folder-all");
        assert!(rt.state.graph.folder_filter.is_none());

        let tags = rt.state.graph.available_tags().to_vec();
        assert!(!tags.is_empty());
        click(&mut rt, "pane:0:graph-tag-0");
        assert_eq!(rt.state.graph.tag_filter.as_deref(), Some(tags[0].as_str()));
        click(&mut rt, "pane:0:graph-tag-all");
        assert!(rt.state.graph.tag_filter.is_none());

        // A nested folder names its parent, so `Notes/UX` never reads as a child of the folder
        // listed above it.
        let nested = folders
            .iter()
            .position(|folder| folder == "Notes/UX")
            .expect("the fixture's nested folder");
        let texts: Vec<String> = rt
            .elements()
            .into_iter()
            .filter(|element| {
                element
                    .path
                    .contains(&format!("pane:0:graph-folder-{nested}"))
                    || element.key.as_deref() == Some(&format!("pane:0:graph-folder-{nested}"))
            })
            .filter_map(|element| element.text)
            .collect();
        assert!(texts.iter().any(|text| text == "Notes /"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "UX"), "{texts:?}");
    }

    fn graph_runtime() -> Runtime<State> {
        let state = State::open(vec![crate::fixture::root()], true);
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt.update(|state, tx| {
            let pane = open(state);
            tx.focus(canvas_key(pane), true);
        });
        for _ in 0..3 {
            rt.frame(0.0);
        }
        rt
    }

    fn click_at(rt: &mut Runtime<State>, key: &str, fraction: f32) {
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing graph control {key}"))
            .rect;
        rt.pointer_down(x + w * fraction, y + h / 2.0);
        rt.pointer_up(x + w * fraction, y + h / 2.0);
        rt.frame(0.0);
    }

    #[test]
    fn settings_sections_collapse_and_expand() {
        let mut rt = graph_runtime();
        click(&mut rt, "pane:0:graph-settings");
        assert!(
            rt.find("pane:0:graph-filter").is_some(),
            "filters start open"
        );
        assert!(
            rt.find("pane:0:graph-color-by-folder").is_some(),
            "groups start open"
        );
        assert!(
            rt.find("pane:0:graph-arrows").is_none(),
            "display starts closed"
        );
        assert!(
            rt.find("pane:0:graph-center-force").is_none(),
            "forces start closed"
        );
        click(&mut rt, "pane:0:graph-section-filters");
        assert!(rt.find("pane:0:graph-filter").is_none());
        click(&mut rt, "pane:0:graph-section-filters");
        assert!(rt.find("pane:0:graph-filter").is_some());
    }

    #[test]
    fn display_and_forces_controls_update_the_graph() {
        let mut rt = graph_runtime();
        click(&mut rt, "pane:0:graph-settings");
        click(&mut rt, "pane:0:graph-section-filters");
        click(&mut rt, "pane:0:graph-section-groups");
        click(&mut rt, "pane:0:graph-section-display");

        assert!(!rt.state.graph.display.show_arrows);
        click(&mut rt, "pane:0:graph-arrows");
        assert!(rt.state.graph.display.show_arrows);

        click_at(&mut rt, "pane:0:graph-node-size", 0.99);
        assert_eq!(rt.state.graph.display.node_size, 2.5);
        click_at(&mut rt, "pane:0:graph-link-thickness", 0.01);
        assert_eq!(rt.state.graph.display.link_thickness, 0.4);
        click_at(&mut rt, "pane:0:graph-text-fade", 0.99);
        assert_eq!(rt.state.graph.display.text_fade_threshold, 3.0);

        // Keyboard: Right steps the focused slider.
        let key = "pane:0:graph-link-thickness".to_owned();
        rt.update(|_, tx| tx.focus(&key, true));
        rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Right,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        assert!((rt.state.graph.display.link_thickness - 0.45).abs() < 1e-4);

        click(&mut rt, "pane:0:graph-display-reset");
        assert_eq!(rt.state.graph.display, GraphDisplay::default());

        click(&mut rt, "pane:0:graph-section-display");
        click(&mut rt, "pane:0:graph-section-forces");
        click_at(&mut rt, "pane:0:graph-repel-force", 0.01);
        assert_eq!(rt.state.graph.forces.repel_force, 0.0);
        click_at(&mut rt, "pane:0:graph-center-force", 0.99);
        assert_eq!(rt.state.graph.forces.center_force, 1.0);
        click_at(&mut rt, "pane:0:graph-link-distance", 0.99);
        assert_eq!(rt.state.graph.forces.link_distance, 3.0);
        click_at(&mut rt, "pane:0:graph-link-force", 0.01);
        assert_eq!(rt.state.graph.forces.link_force, 0.0);
        click(&mut rt, "pane:0:graph-forces-reset");
        assert_eq!(rt.state.graph.forces, GraphForces::default());
    }

    #[test]
    fn color_mode_segments_switch_modes_and_show_a_legend() {
        let mut rt = graph_runtime();
        click(&mut rt, "pane:0:graph-settings");
        click(&mut rt, "pane:0:graph-section-filters");
        assert!(
            rt.find("pane:0:graph-legend").is_none(),
            "uniform has no legend"
        );
        click(&mut rt, "pane:0:graph-color-tag");
        assert_eq!(rt.state.graph.display.color_mode, GraphColorMode::Tag);
        assert!(!rt.state.graph.color_by_folder);
        assert!(rt.find("pane:0:graph-legend").is_some());
        click(&mut rt, "pane:0:graph-color-by-folder");
        assert_eq!(rt.state.graph.display.color_mode, GraphColorMode::Folder);
        assert!(rt.state.graph.color_by_folder);
        click(&mut rt, "pane:0:graph-color-uniform");
        assert_eq!(rt.state.graph.display.color_mode, GraphColorMode::Uniform);
        assert!(!rt.state.graph.color_by_folder);
    }

    #[test]
    fn toolbar_toggles_local_scope() {
        let mut rt = graph_runtime();
        click(&mut rt, "pane:0:graph-local");
        assert_eq!(rt.state.graph.scope, GraphScope::Local { depth: 1 });
        click(&mut rt, "pane:0:graph-local");
        assert_eq!(rt.state.graph.scope, GraphScope::Global);
        assert!(rt.find("pane:0:graph-animate").is_some());
        assert!(rt.find("pane:0:graph-hud").is_some());
    }

    #[test]
    fn hud_counts_visible_notes_and_names_the_hovered_folder() {
        let rt = graph_runtime();
        let graph = &rt.state.graph;
        let data = graph.data.as_deref().expect("data");
        let (notes, links) = graph.visible_stats();
        let line = super::hud_text(graph, data, None);
        assert!(line.contains(&format!("{notes} notes")), "{line}");
        assert!(line.contains(&format!("{links} links")), "{line}");
        let index = data
            .nodes
            .iter()
            .position(|node| !node.folder.is_empty() && !node.neighbors.is_empty())
            .expect("a linked note in a folder");
        let node = &data.nodes[index];
        let line = super::hud_text(graph, data, Some(index));
        assert!(line.contains(&node.folder), "{line}");
        assert!(
            line.ends_with(&format!(
                "{} link{}",
                node.neighbors.len(),
                if node.neighbors.len() == 1 { "" } else { "s" }
            )),
            "{line}"
        );
    }

    #[test]
    fn arrows_add_triangles_and_label_grid_rejects_overlaps() {
        let mut rt = graph_runtime();
        let theme = Theme::obsidian_dark();
        let plain = super::shape(&theme, &rt.state.graph, 0).ops.len();
        rt.state.graph.set_show_arrows(true);
        let arrows = super::shape(&theme, &rt.state.graph, 0).ops.len();
        assert!(arrows > plain, "arrowheads paint: {plain} -> {arrows}");

        let mut grid = super::LabelGrid::new([200.0, 100.0]);
        assert!(grid.free([10.0, 10.0, 50.0, 16.0]));
        grid.mark([10.0, 10.0, 50.0, 16.0]);
        assert!(!grid.free([40.0, 20.0, 50.0, 16.0]));
        assert!(grid.free([100.0, 10.0, 50.0, 16.0]));
        assert!(grid.free([10.0, 40.0, 50.0, 16.0]));
        // Off-pane rects clamp instead of panicking.
        assert!(grid.free([-500.0, -500.0, 10.0, 10.0]));
    }

    #[test]
    fn edges_are_clipped_to_the_pane_and_split_into_small_bounds() {
        let mut rt = graph_runtime();
        let size = rt.state.graph.view_size_for(0);
        // Zoom far in so most links cross the pane edge.
        rt.state
            .graph
            .zoom_in(5.0, [size[0] / 2.0, size[1] / 2.0], size);
        let shape = super::shape(&Theme::obsidian_dark(), &rt.state.graph, 0);
        let mut strokes = 0;
        for op in &shape.ops {
            if let rune::shape::Op::Stroke { points, .. } = op {
                strokes += 1;
                for point in points {
                    assert!(
                        (0.0..=size[0]).contains(&point[0]) && (0.0..=size[1]).contains(&point[1]),
                        "{point:?} outside {size:?}"
                    );
                }
                // Long diagonals are split: no piece spans the whole pane diagonally.
                let [a, b] = [points[0], points[points.len() - 1]];
                let area = ((b[0] - a[0]) * (b[1] - a[1])).abs();
                assert!(area < size[0] * size[1] / 16.0, "segment bounds {area}");
            }
        }
        assert!(strokes > 0);
    }
}
