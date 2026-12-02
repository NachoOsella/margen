//! The graph pane: a canvas of dots and edges, node labels, and the filter overlay.

use rune::{
    Align, El, LineCap, MagnifyEvent, PointerEvent, Shape, Tx, WheelEvent, canvas, col, el, row,
    text, text_input,
};

use crate::notes_ops::localized;
use crate::theme::{self, Theme};
use crate::{State, pane_key, pane_viewport};

use super::{
    ANIMATE_LIMIT, LABEL_LIMIT, drawn_radius, edge_color, label_alpha, label_style, node_color,
    normalized_filter,
};

pub fn view(theme: &Theme, state: &State, pane: usize, tab_id: u64) -> El {
    let mut root = col()
        .key(pane_viewport(pane))
        .role("tabpanel")
        .label("Graph view")
        .labelled_by(format!("pane:{pane}:tab:{tab_id}"))
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .fill(theme.bg_primary)
        .child(canvas_view(theme, state, pane, tab_id));
    let graph = &state.graph;
    let Some(data) = &graph.data else {
        return root.child(empty(theme, "Loading graphs..."));
    };
    if data.is_empty() {
        return root.child(empty(theme, "No notes to graph yet"));
    }
    if graph.positions.len() != data.len() {
        return root.child(empty(theme, "Laying out the graph..."));
    }
    root = root.child(filters(theme, state, pane));
    for label in labels(theme, state, pane) {
        root = root.child(label);
    }
    if !graph.layout_done {
        root = root.child(progress(theme, graph.layout_percent()));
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

/// Shown over the canvas while the task thread settles the layout, so the spiral that draws
/// first reads as work in progress.
fn progress(theme: &Theme, percent: usize) -> El {
    text(format!("Laying out the graph... {percent}%"))
        .key("graph-progress")
        .inert()
        .absolute(12.0, 12.0)
        .font(label_style())
        .color(theme.text_muted)
}

fn canvas_view(theme: &Theme, state: &State, pane: usize, tab: u64) -> El {
    let data = state.graph.data.as_ref();
    let count = data.map_or(0, |data| data.len());
    let description = format!(
        "Graph of {count} notes. Arrow keys pan, plus and minus zoom, Enter opens the highlighted note."
    );
    canvas(shape(theme, &state.graph, pane))
        .key(super::canvas_key(pane))
        .role("img")
        .label(description)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .focusable(true)
        .focus_ring(2.0, -2.0, theme.accent)
        .cursor(state.graph.canvas_cursor(tab))
        .on_layout_tx(move |state: &mut State, [_, _, width, height], _tx| {
            let is_active = state.active_pane == pane;
            state
                .graph
                .set_pane_view_size(pane, [width, height], is_active);
        })
        .on_pointer_move_local(move |state: &mut State, event: PointerEvent, _tx| {
            if super::canvas_tab(state, pane) == Some(tab) {
                let size = state.graph.view_size_for(pane);
                // A press holds the note it grabbed, so the highlight stays on it while it
                // follows the pointer.
                let hit = match state.graph.pressed_node(tab) {
                    Some(index) => Some(index),
                    None => state.graph.hit_in([event.x, event.y], size),
                };
                state.graph.set_hover(tab, hit);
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
        .on_wheel(move |state: &mut State, event: WheelEvent, _tx: &mut Tx| {
            if event.mods.cmd || event.mods.ctrl {
                // Ctrl + wheel arrives as a magnify gesture too.
                return true;
            }
            let factor = 1.0015_f32.powf(-event.dy);
            let size = state.graph.view_size_for(pane);
            state.graph.zoom_in(factor, [event.x, event.y], size);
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

/// The dots and edges as one shape. Coordinates are pane points, so the camera is applied here
/// and the element paints at its laid-out size.
pub(super) fn shape(theme: &Theme, graph: &super::GraphState, pane: usize) -> Shape {
    let Some(data) = &graph.data else {
        return Shape::new();
    };
    let filter = normalized_filter(&graph.filter.text);
    let visible: Vec<bool> = data
        .nodes
        .iter()
        .map(|node| graph.is_visible(node, &filter))
        .collect();
    let current = graph.current.as_deref();
    let size = graph.view_size_for(pane);
    let [width, height] = size;
    let scale = graph.camera.scale;
    // Zoomed far out, a dense vault's edges are invisible under the dots and cost a paint
    // instance each; hover still draws them so a note's neighbourhood stands out.
    let draw_edges = graph.hovered.is_some() || super::layout::spacing(data.len()) * scale >= 5.0;
    let mut shape = Shape::new();

    for edge in data.edges.iter().filter(|_| draw_edges) {
        let (from, to) = (edge[0] as usize, edge[1] as usize);
        if !visible[from] || !visible[to] {
            continue;
        }
        let (Some(a), Some(b)) = (graph.positions.get(from), graph.positions.get(to)) else {
            continue;
        };
        let a = graph.screen_in(*a, size);
        let b = graph.screen_in(*b, size);
        if outside(a, 2.0, width, height) && outside(b, 2.0, width, height) {
            continue;
        }
        shape = shape.line(a, b, 1.0, LineCap::Butt, edge_color(theme, graph, *edge));
    }

    for (index, shown) in visible.iter().enumerate() {
        if !shown {
            continue;
        }
        let Some((_, at, radius)) = graph.visible_dot_in(data, index, &filter, size) else {
            continue;
        };
        shape = shape.fill(
            circle(at, radius),
            node_color(theme, graph, data, index, current),
        );
    }
    shape
}

fn circle(at: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
    let segments = if radius < 2.5 {
        6
    } else if radius < 4.0 {
        8
    } else if radius < 8.0 {
        12
    } else {
        16
    };
    (0..segments)
        .map(|step| {
            let angle = step as f32 / segments as f32 * std::f32::consts::TAU;
            [at[0] + radius * angle.cos(), at[1] + radius * angle.sin()]
        })
        .collect()
}

fn outside(at: [f32; 2], radius: f32, width: f32, height: f32) -> bool {
    !super::circle_intersects_view(at, radius, [width, height])
}

fn labels(theme: &Theme, state: &State, pane: usize) -> Vec<El> {
    let graph = &state.graph;
    let Some(data) = &graph.data else {
        return Vec::new();
    };
    let alpha = label_alpha(data, graph.camera.scale);
    if alpha <= 0.01 {
        return Vec::new();
    }
    let filter = normalized_filter(&graph.filter.text);
    let size = graph.view_size_for(pane);
    let [width, height] = size;
    let hovered = graph.hovered;
    // Huge graphs label only the hovered node and its neighbours: a label per dot would cost
    // more than the shapes do.
    let limit = if data.len() > ANIMATE_LIMIT {
        0
    } else {
        LABEL_LIMIT
    };

    // Hubs first, then the rest in path order, so a dense cluster spends its labels on the
    // notes that carry the structure. Greedy boxes skip labels that would overlap one already
    // placed, which keeps the centre legible without hiding every label in a cluster.
    let mut order: Vec<usize> = (0..data.nodes.len())
        .filter(|index| graph.is_visible(&data.nodes[*index], &filter))
        .collect();
    order.sort_by(|a, b| {
        data.nodes[*b]
            .neighbors
            .len()
            .cmp(&data.nodes[*a].neighbors.len())
            .then_with(|| a.cmp(b))
    });

    let mut placed: Vec<[f32; 4]> = Vec::new();
    let mut labels = Vec::new();
    for index in order {
        let node = &data.nodes[index];
        let forced = hovered.is_some_and(|hover| {
            hover == index || data.nodes[hover].neighbors.contains(&(index as u32))
        });
        if !forced && labels.len() >= limit {
            continue;
        }
        let Some(world) = graph.positions.get(index) else {
            continue;
        };
        let at = graph.screen_in(*world, size);
        let radius = drawn_radius(data, index, graph.camera.scale);
        if outside(at, radius, width, height) {
            continue;
        }
        let label_width = (node.title.chars().count() as f32 * 5.9 + 10.0).clamp(36.0, 240.0);
        // Below the dot first, then above, right and left. A small vault labels every node, so
        // when no spot is free the label goes below anyway and may overlap a neighbour.
        let candidates = [
            [at[0] - label_width / 2.0, at[1] + radius + 3.0],
            [at[0] - label_width / 2.0, at[1] - radius - 19.0],
            [at[0] + radius + 4.0, at[1] - 8.0],
            [at[0] - radius - 4.0 - label_width, at[1] - 8.0],
        ];
        let fits = |[left, top]: [f32; 2]| {
            let rect = [left - 3.0, top - 1.0, label_width + 6.0, 16.0];
            // The filter card floats over the canvas; keep labels out from under it.
            let under_panel = rect[0] + rect[2] > width - 252.0 && rect[1] < 160.0;
            let inside = rect[0] + rect[2] <= width + 8.0 && rect[1] <= height + 4.0;
            (inside && !under_panel).then_some(rect)
        };
        let free = candidates
            .iter()
            .filter_map(|spot| fits(*spot).map(|rect| (*spot, rect)))
            .find(|(_, rect)| !placed.iter().any(|other| overlaps(other, rect)));
        let ([left, top], rect) = match free {
            Some(found) => found,
            None if data.len() <= LABEL_LIMIT => {
                let spot = candidates[0];
                (
                    spot,
                    [spot[0] - 3.0, spot[1] - 1.0, label_width + 6.0, 16.0],
                )
            }
            None => continue,
        };
        placed.push(rect);
        let (color, opacity) = match hovered {
            Some(_) if !forced => (theme.text_faint, 0.35),
            Some(_) => (theme.text_normal, 1.0),
            None => (theme.text_muted, alpha),
        };
        labels.push(
            text(node.title.clone())
                .key(pane_key(pane, &format!("graph-label-{index}")))
                .inert()
                .absolute(left, top)
                .w(label_width)
                .align(Align::Center)
                .font(label_style())
                .color(color)
                .opacity(opacity)
                .nowrap()
                .truncate(),
        );
    }
    labels
}

fn overlaps(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn filters(theme: &Theme, state: &State, pane: usize) -> El {
    let field = text_input(&state.graph.filter, theme.ui(400.0))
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
        .focus_border(theme.accent)
        .radius(theme::CONTROL_RADIUS)
        .on_edit(|state: &mut State| {
            state.graph.reset_hover();
            &mut state.graph.filter
        });

    let on = state.graph.show_orphans;
    let orphans = row()
        .key(pane_key(pane, "graph-orphans"))
        .role("switch")
        .label(localized("Orphans", "Huérfanas"))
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
        .focus_border(theme.accent)
        .on_press(|state: &mut State| {
            state.graph.reset_hover();
            state.graph.show_orphans = !state.graph.show_orphans;
        })
        .child(
            text(localized("Orphans", "Huérfanas"))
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
        );

    col()
        .key(pane_key(pane, "graph-filters"))
        .role("group")
        .label(localized("Graph filters", "Filtros del grafo"))
        .pin(None, Some(12.0), Some(12.0), None)
        .w(232.0)
        .padding(12.0)
        .gap(10.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(10.0)
        .box_shadow(theme.menu_shadow())
        .child(
            text(localized("Filters", "Filtros"))
                .font(theme.section_header())
                .color(theme.text_muted)
                .pb(6.0)
                .w_full()
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.border),
        )
        .child(field)
        .child(orphans)
}
