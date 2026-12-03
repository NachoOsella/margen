//! The graph pane: a canvas of dots and edges, node labels, and the filter overlay.

use rune::{
    Align, El, LineCap, MagnifyEvent, PointerEvent, ScrollSpec, Shape, Tx, WheelEvent, canvas, col,
    el, icon, row, text, text_input,
};

use crate::i18n::{Msg, t};
use crate::icons;
use crate::notes_ops::localized;
use crate::theme::{self, Theme};
use crate::{State, pane_key, pane_viewport};

use super::{
    ANIMATE_LIMIT, GraphScope, LABEL_LIMIT, drawn_radius, edge_color, label_alpha, label_style,
    node_color, normalized_filter,
};

pub fn view(theme: &Theme, state: &State, pane: usize, tab_id: u64) -> El {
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
        .child(canvas_view(theme, state, pane, tab_id));
    let graph = &state.graph;
    let Some(data) = &graph.data else {
        return root.child(empty(
            theme,
            localized("Loading graph...", "Cargando el grafo..."),
        ));
    };
    if data.is_empty() {
        return root.child(empty(
            theme,
            localized("No notes to graph yet", "Aún no hay notas para el grafo"),
        ));
    }
    if graph.positions.len() != data.len() {
        return root.child(empty(
            theme,
            localized("Laying out the graph...", "Distribuyendo el grafo..."),
        ));
    }
    // Later children paint on top: labels go first so the filter card covers them.
    for label in labels(theme, state, pane) {
        root = root.child(label);
    }
    root = root.child(filters(theme, state, pane));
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
    text(format!(
        "{} {percent}%",
        localized("Laying out the graph...", "Distribuyendo el grafo...")
    ))
    .key("graph-progress")
    .inert()
    .absolute(12.0, 12.0)
    .font(label_style())
    .color(theme.text_muted)
}

fn canvas_view(theme: &Theme, state: &State, pane: usize, tab: u64) -> El {
    let data = state.graph.data.as_ref();
    let count = data.map_or(0, |data| data.len());
    let description = match crate::i18n::active() {
        crate::i18n::Lang::Es => format!(
            "Grafo de {count} notas. Las flechas desplazan, más y menos acercan, Intro abre la nota resaltada."
        ),
        crate::i18n::Lang::En => format!(
            "Graph of {count} notes. Arrow keys pan, plus and minus zoom, Enter opens the highlighted note."
        ),
    };
    canvas(shape(theme, &state.graph, pane))
        .key(super::canvas_key(pane))
        .role("img")
        .label(description)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .focusable(true)
        .no_focus_ring()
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

    let panel_bottom = filters_bottom(graph, show_filter_lists(graph, width));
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
            let under_panel =
                rect[0] + rect[2] > width - FILTERS_WIDTH - 20.0 && rect[1] < panel_bottom;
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

/// The filter card's width, and the band at the top right that node labels keep clear of.
const FILTERS_WIDTH: f32 = 240.0;
/// Minimum pane width before inline folder/tag scroll lists expand inside the filter card.
const SHOW_LISTS_MIN_WIDTH: f32 = 480.0;
/// The tallest a folder or tag list grows before it scrolls.
const OPTION_LIST_HEIGHT: f32 = 120.0;
const OPTION_ROW_HEIGHT: f32 = 24.0;
/// Depths the local graph offers. `GraphState::set_scope` clamps deeper requests to two.
const LOCAL_DEPTHS: [u8; 2] = [1, 2];

/// A narrow pane hides the folder and tag lists, unless one of them holds the active filter:
/// a filter that applies stays visible where it can be cleared.
fn show_filter_lists(graph: &super::GraphState, width: f32) -> bool {
    width <= 0.0
        || width >= SHOW_LISTS_MIN_WIDTH
        || graph.folder_filter.is_some()
        || graph.tag_filter.is_some()
}

/// Where the filter card ends, from the controls it shows, so labels can stay clear of it
/// without waiting for a layout pass.
fn filters_bottom(graph: &super::GraphState, show_lists: bool) -> f32 {
    let list = |count: usize| {
        if !show_lists || count == 0 {
            0.0
        } else {
            // Hairline, title and the list, capped where it starts to scroll.
            let rows = (count + 1) as f32 * OPTION_ROW_HEIGHT;
            1.0 + 10.0 + 15.0 + 4.0 + rows.min(OPTION_LIST_HEIGHT) + 10.0
        }
    };
    let depth = if matches!(graph.scope, GraphScope::Local { .. }) {
        24.0 + 10.0
    } else {
        0.0
    };
    // Margin, padding, heading, field, scope switch, depth, lists, then two switches.
    12.0 + 12.0
        + 26.0
        + 10.0
        + theme::CONTROL_HEIGHT
        + 10.0
        + 28.0
        + 10.0
        + depth
        + list(graph.available_folders().len())
        + list(graph.available_tags().len())
        + 1.0
        + 10.0
        + 26.0
        + 10.0
        + 26.0
        + 12.0
        + 8.0
}

fn filters(theme: &Theme, state: &State, pane: usize) -> El {
    let graph = &state.graph;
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

    let mut card = col()
        .key(pane_key(pane, "graph-filters"))
        .role("group")
        .label(localized("Graph filters", "Filtros del grafo"))
        .pin(None, Some(12.0), Some(12.0), None)
        .w(FILTERS_WIDTH)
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
        .child(scope_switch(theme, graph.scope, pane));
    if let GraphScope::Local { depth } = graph.scope {
        card = card.child(depth_row(theme, depth, pane));
    }

    let view_size = graph.view_size_for(pane);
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
        card = card.child(hairline(theme)).child(option_list(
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
        card = card.child(hairline(theme)).child(option_list(
            theme,
            pane,
            "graph-tag",
            t(Msg::GraphTag),
            graph.tag_filter.as_deref(),
            options,
            |state, tag| state.graph.set_tag_filter(tag),
        ));
    }

    card = card
        .child(hairline(theme))
        .child(switch_row(
            theme,
            pane_key(pane, "graph-orphans"),
            localized("Orphans", "Huérfanas"),
            graph.show_orphans,
            |state| {
                state.graph.reset_hover();
                state.graph.show_orphans = !state.graph.show_orphans;
            },
        ))
        .child(switch_row(
            theme,
            pane_key(pane, "graph-color-by-folder"),
            t(Msg::GraphColorByFolder),
            graph.color_by_folder,
            |state| state.graph.toggle_color_by_folder(),
        ));
    // A short pane scrolls the card instead of cutting off its last switches.
    if view_size[1] > 0.0 {
        card = card
            .max_h((view_size[1] - 24.0).max(120.0))
            .scroll(ScrollSpec::default());
    }
    card
}

fn hairline(theme: &Theme) -> El {
    el().w_full().h(1.0).fill(theme.border).a11y_hidden()
}

/// Global or Local as one recessed track, the active half raised.
fn scope_switch(theme: &Theme, scope: GraphScope, pane: usize) -> El {
    let local = matches!(scope, GraphScope::Local { .. });
    let segment = |key: &str, label: &str, help: &str, active: bool, next: GraphScope| {
        row()
            .key(pane_key(pane, key))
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
                rune::Color::TRANSPARENT
            })
            .border(
                1.0,
                if active {
                    theme.border
                } else {
                    rune::Color::TRANSPARENT
                },
            )
            .hover_fill(if active {
                theme.raised
            } else {
                theme.item_hover
            })
            .press_scale(0.97)
            .focus_border(theme.text_faint)
            .on_press(move |state: &mut State| {
                // Pressing the active half keeps the current depth.
                if !active {
                    state.graph.set_scope(next);
                }
            })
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

/// How many links out the local graph reaches: quiet figures, the chosen one in full ink and
/// underlined in the accent.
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
                        .pb(1.0)
                        .border_sides(
                            [0.0, 0.0, if active { 1.0 } else { 0.0 }, 0.0],
                            theme.accent,
                        )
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

        let tags = rt.state.graph.available_tags();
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
}
