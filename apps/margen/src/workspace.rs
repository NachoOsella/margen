//! The workspace: panes of tabs over the reading view, plus the status box and notices.

use rune::{Color, El, ScrollPos, ScrollSpec, Tx, col, el, icon, row, text};

use crate::editor_view;
use crate::i18n::{Msg, fill, t};
use crate::icons;
use crate::reading;
use crate::rightpanel;
use crate::splitter;
use crate::statusbar;
use crate::theme::{self, Theme};
use crate::vault;
use crate::widgets::icon_button;
use crate::{Pane, State, pane_key, pane_viewport};

pub fn view(theme: &Theme, state: &State) -> El {
    let mut panes = row().key("panes").w_full().grow(1.0).min_h(0.0);
    for (index, pane) in state.panes.iter().enumerate() {
        if index > 0 {
            panes = panes.child(pane_divider(theme, state, index));
        }
        panes = panes.child(pane_view(theme, state, index, pane));
    }

    let mut workspace = col()
        .key("workspace")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_primary)
        .child(panes);
    if let (true, Some(note)) = (state.status_bar_open, state.active_note()) {
        let backlinks = state.backlink_count(&note.path);
        let counts = match state.active_editor() {
            Some(editor) if state.active_mode() == editor_view::Mode::Live => Some(editor.counts()),
            _ => None,
        };
        workspace = workspace.child(match counts {
            Some((words, characters)) => statusbar::view_counts(
                theme,
                backlinks,
                note.document.properties.len(),
                words,
                characters,
            ),
            None => statusbar::view(theme, note, backlinks),
        });
    }
    if let Some(notice) = &state.notice {
        workspace = workspace.child(
            el().key("note-notice")
                .role("status")
                .label(t(Msg::CouldNotOpenNote))
                .pin(None, Some(52.0), Some(12.0), None)
                .max_w(420.0)
                .px(14.0)
                .py(10.0)
                .fill(theme.bg_elevated)
                .border(1.0, theme.modal_border)
                .radius(8.0)
                .box_shadow(theme.menu_shadow())
                .child(
                    text(notice)
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
    }
    workspace
}

/// The divider between pane `index - 1` and pane `index`: it sets how the pair shares its room.
fn pane_divider(theme: &Theme, state: &State, index: usize) -> El {
    let total = state.panes[index - 1].width + state.panes[index].width;
    let min = theme::PANE_MIN_WIDTH.min(total / 2.0);
    splitter::vertical(
        theme,
        state,
        splitter::Splitter {
            key: format!("pane-divider:{index}"),
            label: "Resize panes".to_owned(),
            value: state.panes[index - 1].width,
            min,
            floor: min,
            max: (total - min).max(min),
            default: total / 2.0,
            step: theme::RESIZE_STEP,
        },
        move |state: &mut State, left| state.resize_panes(index, left),
    )
}

fn pane_view(theme: &Theme, state: &State, index: usize, pane: &Pane) -> El {
    let mut view = col()
        .key(format!("pane:{index}"))
        .grow(pane.weight)
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_primary)
        .on_layout(move |state: &mut State, [_, _, width, _]| {
            state.set_pane_width(index, width);
        })
        .on_focus_within_change(move |state: &mut State, focused, _| {
            if focused {
                state.set_active_pane(index);
            }
        })
        .on_background_press_tx(move |state: &mut State, _| {
            state.set_active_pane(index);
        })
        .child(tab_strip(theme, state, index, pane))
        .child(view_header(theme, state, index, pane))
        .child(note(theme, state, index, pane));
    if let Some(bar) = crate::find::view(theme, state, index) {
        view = view.child(bar);
    }
    if state.more_menu == Some(index) {
        view = view.child(crate::motion::popover(crate::tab_menu::more_menu(
            theme, index,
        )));
    }
    if state.tab_menu == Some(index) {
        view = view.child(crate::motion::popover(crate::tab_menu::tab_menu(
            theme, index, pane,
        )));
    }
    view
}

fn tab_strip(theme: &Theme, state: &State, pane_index: usize, pane: &Pane) -> El {
    let mut tabs = row()
        .key(pane_key(pane_index, "tab-list-content"))
        .role("tablist")
        .label(t(Msg::OpenNotes))
        .w_full()
        .min_w(theme::TAB_MIN_WIDTH * pane.tabs.len() as f32)
        .h_full()
        .items_center()
        .focus_group();
    for (index, tab) in pane.tabs.iter().enumerate() {
        tabs = tabs.child(tab_view(theme, state, pane_index, pane, index, tab));
    }
    row()
        .key(pane_key(pane_index, "tab-strip"))
        .w_full()
        .h(theme::TAB_STRIP_HEIGHT)
        .pr(10.0)
        .pt(6.0)
        .fill(theme.bg_secondary)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .items_center()
        .child(
            row()
                .key(pane_key(pane_index, "tab-list"))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .scroll_x()
                .on_layout_tx(move |state: &mut State, rect: [f32; 4], tx: &mut Tx| {
                    if rect[2] > 0.0 {
                        state.set_tab_list_width(pane_index, rect[2], tx);
                    }
                })
                .child(tabs),
        )
        .child(
            icon_button(
                theme,
                &pane_key(pane_index, "new-tab"),
                t(Msg::NewTab),
                &icons::PLUS,
            )
            .size(28.0, 28.0)
            .ml(4.0)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.new_empty_tab(pane_index, tx);
            }),
        )
        .child(
            el().key(pane_key(pane_index, "tab-list-menu"))
                .role("button")
                .label(t(Msg::AllTabs))
                .focusable(true)
                .size(24.0, 24.0)
                .radius(theme::CONTROL_RADIUS)
                .center()
                .fill(Color::TRANSPARENT)
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .press_scale(0.94)
                .mr(2.0)
                .on_press_tx(move |state: &mut State, _: &mut Tx| {
                    state.toggle_tab_menu(pane_index);
                })
                .child(icon(&icons::CHEVRON_DOWN, 16.0).color(theme.text_faint)),
        )
        .child(toggle_for_last_pane(theme, state, pane_index))
}

/// One right-sidebar toggle, in the last pane's tab strip as Obsidian's layout puts it.
fn toggle_for_last_pane(theme: &Theme, state: &State, pane_index: usize) -> El {
    if pane_index + 1 == state.panes.len() {
        rightpanel::strip_toggle(theme, state)
    } else {
        el()
    }
}

fn tab_view(
    theme: &Theme,
    _state: &State,
    pane_index: usize,
    pane: &Pane,
    index: usize,
    tab: &crate::Tab,
) -> El {
    let active = pane.active == index;
    let title = tab.title();
    let natural = (title.chars().count() as f32 * 5.8 + 48.0)
        .clamp(theme::TAB_NATURAL_MIN_WIDTH, theme::TAB_WIDTH);
    let available = if pane.tab_list_width > 0.0 {
        pane.tab_list_width
    } else {
        theme::TAB_WIDTH * pane.tabs.len().max(1) as f32
    };
    let fitted =
        (available / pane.tabs.len().max(1) as f32).clamp(theme::TAB_MIN_WIDTH, theme::TAB_WIDTH);
    let width = natural.min(fitted);
    row()
        .key(format!("pane:{pane_index}:tab-frame:{}", tab.id))
        .w(width)
        .min_w(theme::TAB_MIN_WIDTH)
        .max_w(theme::TAB_WIDTH)
        .h_full()
        .corners(if active {
            [theme::TAB_RADIUS, theme::TAB_RADIUS, 0.0, 0.0]
        } else {
            [0.0; 4]
        })
        .fill(if active {
            theme.tab_active
        } else {
            Color::TRANSPARENT
        })
        .border_sides(
            if active {
                [1.0, 1.0, 0.0, 1.0]
            } else {
                [0.0; 4]
            },
            theme.border,
        )
        .hover_fill(if active {
            theme.tab_active
        } else {
            theme.item_hover
        })
        .items_center()
        .child(
            row()
                .key(format!("pane:{pane_index}:tab:{}", tab.id))
                .role("tab")
                .label(title.clone())
                .focusable(true)
                .focus_selected(active)
                .controls(pane_viewport(pane_index))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(14.0)
                .items_center()
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.activate_tab(pane_index, index, tx);
                })
                .child(
                    text(title.clone())
                        .font(theme.ui(400.0))
                        .color(if active {
                            theme.text_normal
                        } else {
                            theme.text_muted
                        })
                        .grow(1.0)
                        .truncate(),
                ),
        )
        .child(
            el().key(format!("pane:{pane_index}:tab-close:{}", tab.id))
                .role("button")
                .label(fill(Msg::CloseTabNamed, &title))
                .size(20.0, 20.0)
                .radius(4.0)
                .center()
                .fill(Color::TRANSPARENT)
                .hover_fill(theme.item_active)
                .mr(8.0)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.close_tab(pane_index, index, tx);
                })
                .child(icon(&icons::CLOSE, 14.0).color(theme.text_faint)),
        )
}

fn view_header(theme: &Theme, state: &State, pane_index: usize, pane: &Pane) -> El {
    let tab = pane.active_tab();
    let mut crumbs = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .justify_center();
    if tab.graph {
        crumbs = crumbs.child(
            text("Graph view")
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .nowrap(),
        );
    } else if let Some(path) = tab.file_path() {
        let parts = breadcrumbs(path);
        let last = parts.len().saturating_sub(1);
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                crumbs = crumbs.child(
                    text("/")
                        .font(theme.ui(400.0))
                        .color(theme.text_faint)
                        .nowrap(),
                );
            }
            let crumb = text(part.clone())
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .nowrap();
            crumbs = crumbs.child(if index == last {
                crumb.truncate()
            } else {
                crumb
            });
        }
    }
    row()
        .key(pane_key(pane_index, "view-header"))
        .w_full()
        .h(theme::VIEW_HEADER_HEIGHT)
        .px(4.0)
        .fill(theme.bg_primary)
        .items_center()
        .child(
            row()
                .w(110.0)
                .gap(2.0)
                .items_center()
                .child(nav_button(
                    theme,
                    pane_key(pane_index, "back"),
                    t(Msg::Back),
                    &icons::ARROW_LEFT,
                    state.can_back(pane_index),
                    move |state: &mut State, tx: &mut Tx| state.go_back(pane_index, tx),
                ))
                .child(nav_button(
                    theme,
                    pane_key(pane_index, "forward"),
                    t(Msg::Forward),
                    &icons::ARROW_RIGHT,
                    state.can_forward(pane_index),
                    move |state: &mut State, tx: &mut Tx| state.go_forward(pane_index, tx),
                )),
        )
        .child(crumbs)
        .child({
            let mut actions = row().w(110.0).gap(2.0).items_center().justify_end();
            if tab.pdf.is_none() {
                actions = actions.child(
                    icon_button(
                        theme,
                        &pane_key(pane_index, "reading-mode"),
                        t(Msg::ToggleReadingView),
                        &icons::BOOK_OPEN,
                    )
                    .size(24.0, 24.0)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        state.toggle_editor_mode(pane_index, tx);
                    }),
                );
            }
            actions.child(
                icon_button(
                    theme,
                    &pane_key(pane_index, "view-more"),
                    t(Msg::MoreOptions),
                    &icons::MORE,
                )
                .size(24.0, 24.0)
                .on_press_tx(move |state: &mut State, _: &mut Tx| {
                    state.toggle_more(pane_index);
                }),
            )
        })
}

fn nav_button(
    theme: &Theme,
    key: String,
    label: &str,
    glyph: &'static rune::Icon,
    enabled: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = el()
        .key(key)
        .role("button")
        .label(label)
        .size(24.0, 24.0)
        .radius(4.0)
        .center()
        .fill(Color::TRANSPARENT)
        .child(icon(glyph, 16.0).color(if enabled {
            theme.text_muted
        } else {
            theme.text_faint
        }));
    if enabled {
        button = button
            .focusable(true)
            .hover_fill(theme.item_hover)
            .on_press_tx(on_press);
    } else {
        button = button.disabled(true);
    }
    button
}

fn breadcrumbs(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = path
        .rsplit_once('/')
        .map(|(parent, _)| parent.split('/').map(str::to_owned).collect())
        .unwrap_or_default();
    parts.push(vault::note_title(path));
    parts
}

fn note(theme: &Theme, state: &State, pane_index: usize, pane: &Pane) -> El {
    let tab = pane.active_tab();
    if tab.graph {
        return crate::graph::view(theme, state, pane_index, tab.id);
    }
    let label = tab.title();
    let live = pane.scroll_live.clone();
    let mut viewport = col()
        .key(pane_viewport(pane_index))
        .role("tabpanel")
        .label(label)
        .labelled_by(format!("pane:{pane_index}:tab:{}", tab.id))
        .focusable(true)
        .focus_ring(1.0, -1.0, theme.accent)
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(24.0)
        .pt(12.0)
        .pb(16.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |pos: ScrollPos| {
            if let Ok(mut scroll) = live.lock() {
                *scroll = pos.offset[1];
            }
        });
    if tab.pdf.is_some() {
        // A zoomed page can be wider than the pane, so the viewer scrolls both ways.
        viewport = viewport
            .scroll_xy()
            .child(crate::pdf::view(theme, state, pane_index, tab));
    } else if let Some(note) = &tab.note {
        viewport = viewport.child(if tab.editor.mode == editor_view::Mode::Live {
            editor_view::view(theme, state, pane_index, note, tab)
        } else {
            reading::content(theme, state, pane_index, note)
        });
    } else {
        viewport = viewport.child(empty_view(theme, state, pane_index));
    }
    viewport
}

fn empty_view(theme: &Theme, state: &State, pane_index: usize) -> El {
    if let Some(error) = &state.error {
        return col().w_full().h_full().center().px(32.0).child(
            text(error)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .wrap(),
        );
    }
    if state.loading {
        return col().w_full().h_full().center().child(
            text(t(Msg::LoadingVault))
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        );
    }
    col()
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .child(
            text(t(Msg::NewTab))
                .font(theme.ui_at(18.0, 600.0).lh(24.0))
                .color(theme.text_muted)
                .mb(8.0),
        )
        .child(empty_action(
            theme,
            pane_key(pane_index, "empty-new-note"),
            t(Msg::CreateNewNoteShortcut),
            false,
            |_, _| {},
        ))
        .child(empty_action(
            theme,
            pane_key(pane_index, "empty-go-to-file"),
            t(Msg::GoToFileShortcut),
            false,
            |_, _| {},
        ))
        .child(empty_action(
            theme,
            pane_key(pane_index, "empty-close"),
            t(Msg::Close),
            true,
            |state, tx| state.close_active_tab(tx),
        ))
}

fn empty_action(
    theme: &Theme,
    key: String,
    label: &str,
    enabled: bool,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut action = el()
        .key(key)
        .role("button")
        .label(label)
        .px(10.0)
        .py(4.0)
        .radius(4.0)
        .child(text(label).font(theme.ui(400.0)).color(if enabled {
            theme.text_muted
        } else {
            theme.text_faint
        }));
    if enabled {
        action = action
            .focusable(true)
            .hover_fill(theme.item_hover)
            .on_press_tx(on_press);
    } else {
        action = action.disabled(true);
    }
    action
}
