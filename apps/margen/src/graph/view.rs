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
    GraphData, GraphScope, GraphState, LABEL_LIMIT, alpha_at_spacing, circle_intersects_view,
    edge_color, node_color, normalized_filter, radius_at_spacing,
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
    match frame {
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

fn toolbar(theme: &Theme, graph: &GraphState, pane: usize, tab: u64) -> El {
    let open = graph.settings_open(tab);
    row()
        .pin(None, Some(GRAPH_INSET), Some(GRAPH_INSET), None)
        .gap(4.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.bg_primary)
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
                state.graph.fit_in(size);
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

/// Project once per frame. Edges and labels share the same filtered screen positions as dots.
struct GraphFrame<'a> {
    graph: &'a GraphState,
    data: &'a GraphData,
    dots: Vec<Option<[f32; 2]>>,
    size: [f32; 2],
    spacing: f32,
    hovered: Option<usize>,
    has_matches: bool,
}

impl<'a> GraphFrame<'a> {
    fn new(graph: &'a GraphState, data: &'a GraphData, pane: usize, tab: u64) -> Self {
        let size = graph.view_size_for(pane);
        let filter = normalized_filter(&graph.filter.text);
        let mut dots = vec![None; data.len()];
        let mut has_matches = false;
        for index in graph.slots(data.len()) {
            if let Some(&point) = graph.positions.get(index)
                && graph.matches(&data.nodes[index], &filter)
            {
                dots[index] = Some(graph.screen_in(point, size));
                has_matches = true;
            }
        }
        Self {
            graph,
            data,
            dots,
            size,
            spacing: graph.spacing(data),
            hovered: graph.hovered.filter(|_| graph.hovered_tab == Some(tab)),
            has_matches,
        }
    }

    fn shape(&self, theme: &Theme) -> Shape {
        let graph = self.graph;
        let mut shape = Shape::new();
        let detail = alpha_at_spacing(self.spacing);
        for &edge @ [from, to] in graph.edges(self.data) {
            let highlighted = self
                .hovered
                .is_some_and(|index| edge.contains(&(index as u32)));
            if self.spacing < 5.0 && !highlighted {
                continue;
            }
            let (Some(a), Some(b)) = (self.dots[from as usize], self.dots[to as usize]) else {
                continue;
            };
            // Both ends may be outside the pane even when the link crosses it.
            if (0..2)
                .any(|axis| a[axis].max(b[axis]) < 0.0 || a[axis].min(b[axis]) > self.size[axis])
            {
                continue;
            }
            let mut color = edge_color(theme, self.hovered, edge);
            if !highlighted && detail < 1.0 {
                // Long diagonals obscure clusters and fill large GPU bounds at overview zoom.
                // Fade them out with distance; a hovered note still shows every connection.
                let length = (b[0] - a[0]).hypot(b[1] - a[1]);
                let near = (1.5 - length / (self.spacing * 4.0)).clamp(0.0, 1.0);
                let opacity = detail.powi(2).max(near);
                if opacity < 0.08 {
                    continue;
                }
                color = color.alpha(color.a * opacity);
            }
            shape = shape.line(a, b, 1.0, LineCap::Butt, color);
        }
        for index in graph.slots(self.data.len()) {
            let Some(([x, y], radius)) = self.dot(index) else {
                continue;
            };
            let color = node_color(
                theme,
                graph,
                self.data,
                index,
                graph.current.as_deref(),
                self.hovered,
            );
            let diameter = 2.0 * radius;
            // Rune paints a rounded quad directly. Polygon dots require tessellation per frame.
            shape = shape.rounded_rect([x - radius, y - radius, diameter, diameter], radius, color);
        }
        shape
    }

    fn dot(&self, index: usize) -> Option<([f32; 2], f32)> {
        let at = self.dots[index]?;
        let radius = radius_at_spacing(self.data, index, self.spacing);
        circle_intersects_view(at, radius, self.size).then_some((at, radius))
    }

    fn labels(&self, theme: &Theme, pane: usize) -> Vec<El> {
        let alpha = alpha_at_spacing(self.spacing);
        let normal = alpha > 0.12;
        if self.hovered.is_none() && !normal {
            return Vec::new();
        }
        let order = self.hovered.into_iter().chain(
            normal
                .then_some(self.graph.label_order.iter().copied())
                .into_iter()
                .flatten()
                .filter(|&index| self.hovered != Some(index)),
        );
        let mut placed = Vec::new();
        let mut labels = Vec::new();
        for index in order {
            let Some((at, radius)) = self.dot(index) else {
                continue;
            };
            let node = &self.data.nodes[index];
            let hovered = self.hovered == Some(index);
            let width = (node.title.chars().count() as f32 * 7.0 + 8.0)
                .clamp(36.0, 280.0)
                .min(self.size[0]);
            let left = (at[0] - width / 2.0).clamp(0.0, self.size[0] - width);
            let below = at[1] + radius + 4.0;
            let top = if below + 16.0 <= self.size[1] {
                below
            } else {
                at[1] - radius - 19.0
            };
            let rect = [left - 3.0, top, width + 6.0, 16.0];
            if !hovered && placed.iter().any(|other| overlaps(other, &rect)) {
                continue;
            }
            let (color, opacity) = match self.hovered {
                Some(_) if hovered => (theme.text_normal, 1.0),
                Some(hover)
                    if self.data.nodes[hover]
                        .neighbors
                        .binary_search(&(index as u32))
                        .is_err() =>
                {
                    (theme.text_faint, alpha * 0.35)
                }
                _ => (theme.text_muted, alpha),
            };
            placed.push(rect);
            labels.push(
                text(node.title.clone())
                    .key(pane_key(pane, &format!("graph-label-{index}")))
                    .inert()
                    .absolute(left, top)
                    .w(width)
                    .align(Align::Center)
                    .font(
                        rune::TextStyle {
                            size: 12.0,
                            ..theme.ui(400.0)
                        }
                        .lh(16.0),
                    )
                    .color(color)
                    .opacity(opacity)
                    .nowrap()
                    .truncate(),
            );
            if labels.len() >= LABEL_LIMIT {
                break;
            }
        }
        labels
    }
}

#[cfg(test)]
pub(super) fn shape(theme: &Theme, graph: &GraphState, pane: usize) -> Shape {
    graph.data.as_deref().map_or_else(Shape::new, |data| {
        GraphFrame::new(graph, data, pane, graph.hovered_tab.unwrap_or(0)).shape(theme)
    })
}

fn overlaps(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

const GRAPH_INSET: f32 = 12.0;
const FILTERS_TOP: f32 = GRAPH_INSET + theme::BUTTON_SIZE + 8.0;
const FILTERS_WIDTH: f32 = 240.0;
const SHOW_LISTS_MIN_WIDTH: f32 = 480.0;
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
        .pin(None, Some(GRAPH_INSET), Some(FILTERS_TOP), None)
        .w(FILTERS_WIDTH.min((graph.view_size_for(pane)[0] - 2.0 * GRAPH_INSET).max(0.0)))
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
            .max_h((view_size[1] - FILTERS_TOP - GRAPH_INSET).max(0.0))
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
}
