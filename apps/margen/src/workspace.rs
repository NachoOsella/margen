//! The workspace: panes of tabs over the reading view, plus the status box and notices.

use rune::{Color, El, ScrollPos, ScrollSpec, Tx, col, el, icon, row, text};

use core_config::commands as ids;

use crate::commands::hotkey;
use crate::editor_view;
use crate::i18n::{Lang, Msg, fill, t};
use crate::icons;
use crate::notes_ops::localized;
use crate::reading;
use crate::rightpanel;
use crate::splitter;
use crate::statusbar;
use crate::theme::{self, Theme};
use crate::vault;
use crate::widgets::{icon_button, icon_toggle};
use crate::{Pane, State, pane_key, pane_viewport};

pub fn view(theme: &Theme, state: &State) -> El {
    let grips = state.panes.len().saturating_sub(1) as f32 * theme::DIVIDER_GRAB;
    let floor = theme::pane_floor(
        state.workspace_width.unwrap_or(0.0) - grips,
        state.panes.len(),
    );
    let mut panes = row().key("panes").w_full().grow(1.0).min_h(0.0);
    for (index, pane) in state.panes.iter().enumerate() {
        if index > 0 {
            panes = panes.child(pane_divider(theme, state, index));
        }
        panes = panes.child(pane_view(theme, state, index, pane, floor));
    }

    let mut workspace = col()
        .key("workspace")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_primary)
        .on_layout(|state: &mut State, [_, _, width, _]| {
            if state
                .workspace_width
                .is_none_or(|last| (last - width).abs() > 0.5)
            {
                state.workspace_width = Some(width);
            }
        })
        .child(panes);
    if let (true, Some(note)) = (state.status_bar_open, state.active_note())
        && !state.zen.active
    {
        let backlinks = state.backlink_count(&note.path);
        let sync = state.sync_ui.status_summary();
        let counts = match state.active_editor() {
            Some(editor) if state.active_mode().is_editable() => Some(editor.counts()),
            _ => None,
        };
        // The box sits over the last pane's corner, so that pane's width is all it may take.
        let room = state.panes.last().map_or(0.0, |pane| pane.width);
        let counts = match counts {
            Some((words, characters)) => statusbar::Counts {
                backlinks,
                properties: note.document.properties.len(),
                words,
                characters,
            },
            None => statusbar::Counts::of(note, backlinks),
        };
        workspace = workspace.child(statusbar::view_with_badge(
            theme,
            counts,
            sync,
            room,
            crate::vim::badge(theme, state),
        ));
    }
    if let Some(notice) = &state.notice {
        workspace = workspace.child(notice_view(theme, state, notice));
    }
    workspace
}

/// The widest a notice grows, and the room it keeps from the workspace's edges.
const NOTICE_MAX_WIDTH: f32 = 420.0;
const NOTICE_MARGIN: f32 = 12.0;

/// A notice floats at the workspace's top right until it is dismissed or the next note opens:
/// an error never times out before it is read. Its accessible name is its own text.
fn notice_view(theme: &Theme, state: &State, notice: &str) -> El {
    let width = state.workspace_width.map_or(NOTICE_MAX_WIDTH, |room| {
        (room - 2.0 * NOTICE_MARGIN).clamp(0.0, NOTICE_MAX_WIDTH)
    });
    row()
        .key("note-notice")
        .role("status")
        .label(notice.to_owned())
        .pin(None, Some(52.0), Some(NOTICE_MARGIN), None)
        .w(width)
        .pl(12.0)
        .pr(6.0)
        .py(6.0)
        .gap(10.0)
        .items_start()
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(8.0)
        .box_shadow(theme.menu_shadow())
        .child(
            el().size(6.0, 6.0)
                .mt(4.0 + (theme.ui(400.0).line_height - 6.0) / 2.0)
                .radius(3.0)
                .fill(theme.accent)
                .a11y_hidden(),
        )
        .child(
            text(notice.to_owned())
                .font(theme.ui(400.0))
                .color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .py(4.0)
                .wrap(),
        )
        .child(
            icon_button(
                theme,
                "note-notice-close",
                t(Msg::DismissNotice),
                &icons::CLOSE,
            )
            .size(24.0, 24.0)
            .on_press(|state: &mut State| state.notice = None),
        )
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

fn pane_view(theme: &Theme, state: &State, index: usize, pane: &Pane, floor: f32) -> El {
    let mut view = col()
        .key(format!("pane:{index}"))
        .grow(pane.weight)
        .h_full()
        .min_w(floor)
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
        // A background press only activates the pane: it isn't a control, so the gaps between
        // blocks keep the arrow rather than the shell's pointing hand for pressables.
        .cursor(rune::Cursor::Default)
        .child(tab_strip(theme, state, index, pane))
        .child(view_header(theme, state, index, pane))
        .child(note(theme, state, index, pane));
    if let Some(bar) = crate::find::view(theme, state, index) {
        view = view.child(bar);
    }
    if state.more_menu == Some(index) {
        view = view.child(crate::motion::popover(
            crate::tab_menu::more_menu(theme, state, index),
            state,
        ));
    }
    if state.tab_menu == Some(index) {
        view = view.child(crate::motion::popover(
            crate::tab_menu::tab_menu(theme, state, index, pane),
            state,
        ));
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
            .help_keys(hotkey(state, ids::NEW_TAB))
            .ml(4.0)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.new_empty_tab(pane_index, tx);
            }),
        )
        .child(
            icon_toggle(
                theme,
                &pane_key(pane_index, "tab-list-menu"),
                t(Msg::AllTabs),
                &icons::CHEVRON_DOWN,
                state.tab_menu == Some(pane_index),
            )
            .size(28.0, 28.0)
            .mr(2.0)
            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                state.toggle_tab_menu(pane_index);
            }),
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

/// Points the hairline between two resting tabs keeps clear of the strip's top and bottom.
const TAB_DIVIDER_INSET: f32 = 9.0;

fn tab_view(
    theme: &Theme,
    state: &State,
    pane_index: usize,
    pane: &Pane,
    index: usize,
    tab: &crate::Tab,
) -> El {
    let active = pane.active == index;
    let title = tab.title();
    // Tabs share the strip evenly up to their full width, as Obsidian's do, so one open note
    // keeps its whole title. Before the strip has reported its width, a tab sizes to its title.
    let width = if pane.tab_list_width > 0.0 {
        pane.tab_list_width / pane.tabs.len().max(1) as f32
    } else {
        title.chars().count() as f32 * 7.5 + 56.0
    }
    .clamp(theme::TAB_MIN_WIDTH, theme::TAB_WIDTH);
    let dirty = tab.editor.dirty;
    let tab_help = tab.file_path().map_or_else(|| title.clone(), str::to_owned);
    let close_keys = if active {
        hotkey(state, ids::CLOSE_TAB)
    } else {
        Vec::new()
    };
    let mut frame = row()
        .key(format!("pane:{pane_index}:tab-frame:{}", tab.id))
        .w(width)
        .min_w(theme::TAB_MIN_WIDTH)
        .max_w(theme::TAB_WIDTH)
        .h_full()
        .corners(if active {
            [theme::TAB_RADIUS, theme::TAB_RADIUS, 0.0, 0.0]
        } else {
            [theme::TAB_RADIUS; 4]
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
        .hover_group_pointer()
        .items_center();
    // A hairline between two resting tabs keeps their titles apart; it gives way beside the
    // active tab, whose own border already frames it.
    if index > 0 && !active && pane.active + 1 != index {
        frame = frame.child(
            el().absolute(0.0, TAB_DIVIDER_INSET)
                .w(1.0)
                .h(theme::TAB_STRIP_HEIGHT - 6.0 - 2.0 * TAB_DIVIDER_INSET)
                .fill(theme.border)
                .a11y_hidden(),
        );
    }
    // The active tab joins the note surface under it and needs no bar on top. In a split, the
    // active pane's tab keeps full ink and the other pane's active tab steps back to muted.
    let pane_focused = state.active_pane == pane_index;
    frame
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
                .pr(4.0)
                .items_center()
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.activate_tab(pane_index, index, tx);
                })
                .child(
                    text(title.clone())
                        .font(theme.ui(if active { 600.0 } else { 400.0 }))
                        .color(if active && pane_focused {
                            theme.tab_active_ink
                        } else if active {
                            theme.tab_unfocused_ink
                        } else {
                            theme.text_muted
                        })
                        .group_color(if active && pane_focused {
                            theme.tab_active_ink
                        } else {
                            theme.text_normal
                        })
                        .grow(1.0)
                        .truncate()
                        .help_when_truncated(tab_help),
                ),
        )
        .child({
            let close = el()
                .key(format!("pane:{pane_index}:tab-close:{}", tab.id))
                .role("button")
                .label(fill(Msg::CloseTabNamed, &title))
                .help(t(Msg::CloseTab))
                .help_keys(close_keys)
                .size(20.0, 20.0)
                .radius(4.0)
                .center()
                .fill(Color::TRANSPARENT)
                .hover_fill(theme.item_active)
                .press_scale(0.9)
                .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                .mr(8.0)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.close_tab(pane_index, index, tx);
                });
            // An unsaved tab shows a dot where the close glyph sits until the pointer arrives.
            if dirty {
                close
                    .child(
                        el().absolute(7.0, 7.0)
                            .size(6.0, 6.0)
                            .radius(3.0)
                            .fill(theme.text_muted)
                            .group_opacity(1.0, 0.0)
                            .a11y_hidden(),
                    )
                    .child(
                        icon(&icons::CLOSE, 14.0)
                            .color(theme.text_muted)
                            .group_opacity(0.0, 1.0),
                    )
            } else {
                close.child(
                    icon(&icons::CLOSE, 14.0)
                        .color(if active {
                            theme.tab_close_ink
                        } else {
                            theme.text_faint
                        })
                        .group_opacity(if active { 1.0 } else { 0.0 }, 1.0)
                        .group_color(if active {
                            theme.tab_active_ink
                        } else {
                            theme.text_normal
                        }),
                )
            }
        })
}

/// Below this pane width the header gives the note's title the room: folders collapse into
/// the title's tooltip and the side groups shrink to their buttons.
const HEADER_COMPACT_WIDTH: f32 = 520.0;
/// The width of each side group in a roomy header, equal so the breadcrumb stays centered.
const HEADER_SIDE_WIDTH: f32 = 110.0;

fn view_header(theme: &Theme, state: &State, pane_index: usize, pane: &Pane) -> El {
    let tab = pane.active_tab();
    let compact = pane.width > 0.0 && pane.width < HEADER_COMPACT_WIDTH;
    let mut crumbs = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .items_center()
        .justify_center();
    if tab.graph {
        crumbs = crumbs.child(
            text(t(Msg::GraphView))
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .nowrap(),
        );
    } else if let Some(path) = tab.file_path() {
        let mut parts = breadcrumbs(path);
        if compact {
            parts.drain(..parts.len().saturating_sub(1));
        }
        let last = parts.len().saturating_sub(1);
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                crumbs = crumbs.child(
                    text("/")
                        .font(theme.ui(400.0))
                        .color(theme.text_faint.alpha(0.7))
                        .nowrap(),
                );
            }
            let crumb = text(part.clone())
                .font(theme.ui(if index == last { 500.0 } else { 400.0 }))
                .color(if index == last {
                    theme.text_normal
                } else {
                    theme.text_faint
                })
                .nowrap();
            crumbs = crumbs.child(if index == last && compact {
                // The folders are hidden, so the tooltip always names the full path.
                crumb.truncate().help(path.to_owned())
            } else if index == last {
                crumb.truncate().help_when_truncated(path.to_owned())
            } else {
                crumb
            });
        }
    }
    let mut header = row()
        .key(pane_key(pane_index, "view-header"))
        .w_full()
        .h(theme::VIEW_HEADER_HEIGHT)
        .px(4.0)
        .fill(theme.bg_primary)
        .items_center()
        .child(
            side_group(compact)
                .child(nav_button(
                    theme,
                    pane_key(pane_index, "back"),
                    t(Msg::Back),
                    &icons::ARROW_LEFT,
                    state.can_back(pane_index),
                    hotkey(state, ids::BACK),
                    move |state: &mut State, tx: &mut Tx| state.go_back(pane_index, tx),
                ))
                .child(nav_button(
                    theme,
                    pane_key(pane_index, "forward"),
                    t(Msg::Forward),
                    &icons::ARROW_RIGHT,
                    state.can_forward(pane_index),
                    hotkey(state, ids::FORWARD),
                    move |state: &mut State, tx: &mut Tx| state.go_forward(pane_index, tx),
                )),
        )
        .child(crumbs);
    if let Some(badge) = flashcards_badge(theme, pane_index, tab, compact) {
        header = header.child(badge);
    }
    header.child({
        let mut actions = side_group(compact).justify_end();
        if tab.pdf.is_none() {
            actions = actions.child(
                icon_toggle(
                    theme,
                    &pane_key(pane_index, "reading-mode"),
                    t(Msg::ToggleReadingView),
                    &icons::BOOK_OPEN,
                    tab.note.is_some() && tab.editor.mode == editor_view::Mode::Reading,
                )
                .size(26.0, 26.0)
                .help_keys(hotkey(state, ids::TOGGLE_READING_VIEW))
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.toggle_editor_mode(pane_index, tx);
                }),
            );
        }
        if tab.note.is_some() && tab.editor.mode.is_editable() {
            let source = tab.editor.mode == editor_view::Mode::Source;
            actions = actions.child(
                icon_toggle(
                    theme,
                    &pane_key(pane_index, "source-mode"),
                    t(if source {
                        Msg::LivePreviewMode
                    } else {
                        Msg::SourceMode
                    }),
                    &icons::TERMINAL,
                    source,
                )
                .size(26.0, 26.0)
                .help_keys(hotkey(state, "markdown:source-mode"))
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.toggle_source_mode(pane_index, tx);
                }),
            );
        }
        actions.child(
            icon_toggle(
                theme,
                &pane_key(pane_index, "view-more"),
                t(Msg::MoreOptions),
                &icons::MORE,
                state.more_menu == Some(pane_index),
            )
            .size(26.0, 26.0)
            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                state.toggle_more(pane_index);
            }),
        )
    })
}

/// One side of the view header: a fixed width in a roomy pane, so the breadcrumb centers, and
/// only its buttons' width in a narrow one.
fn side_group(compact: bool) -> El {
    let group = row().gap(2.0).items_center();
    if compact {
        group
    } else {
        group.w(HEADER_SIDE_WIDTH)
    }
}

/// The cards the active note holds, read from the text the tab already has: no disk access.
///
/// The tag check runs first because most notes hold no cards at all.
fn flashcard_count(tab: &crate::Tab) -> usize {
    let Some(note) = &tab.note else {
        return 0;
    };
    let source = if tab.editor.mode.is_editable() && !tab.editor.text.text.is_empty() {
        tab.editor.text.text.as_str()
    } else {
        note.source.as_str()
    };
    if !source.contains("flashcards") {
        return 0;
    }
    let Ok(path) = core_vault::VaultPath::new(&note.path) else {
        return 0;
    };
    core_study::extract(source, &path).len()
}

/// The note's flashcard count as a quiet header control; pressing it starts a review.
fn flashcards_badge(
    theme: &Theme,
    pane_index: usize,
    tab: &crate::Tab,
    compact: bool,
) -> Option<El> {
    let note = tab.note.as_ref()?;
    let count = flashcard_count(tab);
    if count == 0 {
        return None;
    }
    let label = fill(
        if count == 1 {
            Msg::StudyCardOne
        } else {
            Msg::StudyCardMany
        },
        &count.to_string(),
    );
    let path = note.path.clone();
    Some(
        el().key(pane_key(pane_index, "flashcards-badge"))
            .role("button")
            .label(label.clone())
            .help(localized(
                "Review this note's cards",
                "Repasar las tarjetas de esta nota",
            ))
            .focusable(true)
            .press_on_return()
            .hover_group_pointer()
            .h(24.0)
            .px(6.0)
            .gap(5.0)
            .mr(6.0)
            .items_center()
            .radius(theme::CONTROL_RADIUS)
            .fill(Color::TRANSPARENT)
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .press_scale(0.97)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                state.start_study(crate::study::Scope::Note(path.clone()));
            })
            .child(
                icon(&icons::CARDS, 13.0)
                    .color(theme.text_faint)
                    .group_color(theme.accent),
            )
            .child(
                // A narrow header keeps the count and drops the word; the label still has it.
                text(if compact { count.to_string() } else { label })
                    .font(theme.ui_small(500.0))
                    .color(theme.text_muted)
                    .group_color(theme.text_normal)
                    .nowrap(),
            ),
    )
}

fn nav_button(
    theme: &Theme,
    key: String,
    label: &str,
    glyph: &'static rune::Icon,
    enabled: bool,
    keys: Vec<String>,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = el()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .help_keys(keys)
        .size(26.0, 26.0)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(Color::TRANSPARENT)
        .child(icon(glyph, 16.0).color(if enabled {
            theme.text_muted
        } else {
            theme.text_faint.alpha(0.5)
        }));
    if enabled {
        button = button
            .focusable(true)
            .hover_fill(theme.item_hover)
            .press_fill(theme.item_active)
            .press_scale(0.94)
            .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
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
        .no_focus_ring()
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
        .on_layout(move |state: &mut State, [_, _, _, height]| {
            state.set_pane_height(pane_index, height);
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
        viewport = viewport.child(if tab.editor.mode.is_editable() {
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
        // The vault did not open: say so plainly, keep the reason, and offer the way out.
        return col()
            .key(pane_key(pane_index, "vault-error"))
            .role("alert")
            .w_full()
            .h_full()
            .center()
            .px(32.0)
            .gap(10.0)
            .child(
                text(t(Msg::VaultCouldNotOpen))
                    .font(theme.ui(600.0))
                    .color(theme.text_normal)
                    .align(rune::Align::Center)
                    .wrap(),
            )
            .child(
                text(error)
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .max_w(420.0)
                    .align(rune::Align::Center)
                    .wrap(),
            )
            .child(
                crate::widgets::button(
                    theme,
                    &pane_key(pane_index, "open-vault"),
                    t(Msg::OpenAnotherVault),
                    crate::widgets::Tier::Primary,
                )
                .mt(6.0)
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_vault_switcher(tx)),
            );
    }
    if state.loading {
        return col().w_full().h_full().center().child(
            text(t(Msg::LoadingVault))
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        );
    }
    if state.vault_root().as_os_str().is_empty() {
        return col()
            .key(pane_key(pane_index, "no-vault"))
            .w_full()
            .h_full()
            .center()
            .px(32.0)
            .gap(10.0)
            .child(
                text(t(Msg::NoVaultOpen))
                    .font(theme.ui(600.0))
                    .color(theme.text_normal),
            )
            .child(
                text(t(Msg::OpenVaultHelp))
                    .font(theme.ui(400.0))
                    .color(theme.text_muted)
                    .max_w(420.0)
                    .align(rune::Align::Center)
                    .wrap(),
            )
            .child(
                crate::widgets::button(
                    theme,
                    &pane_key(pane_index, "open-vault"),
                    t(Msg::OpenVault),
                    crate::widgets::Tier::Primary,
                )
                .autofocus()
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.open_vault_switcher(tx)),
            );
    }
    use core_config::commands as ids;
    let actions = col()
        .w_full()
        .max_w(300.0)
        .gap(2.0)
        .child(empty_action(
            theme,
            state,
            pane_key(pane_index, "empty-new-note"),
            t(Msg::CreateNewNoteShortcut),
            &icons::FILE_PLUS,
            ids::NEW_NOTE,
            |state, tx| state.new_note(tx),
        ))
        .child(empty_action(
            theme,
            state,
            pane_key(pane_index, "empty-go-to-file"),
            t(Msg::GoToFileShortcut),
            &icons::SEARCH,
            ids::QUICK_SWITCHER,
            |state, _| state.open_palette(crate::palette::Mode::Switcher),
        ))
        .child(empty_action(
            theme,
            state,
            pane_key(pane_index, "empty-daily-note"),
            t(Msg::OpenDailyNote),
            &icons::CALENDAR,
            ids::OPEN_DAILY_NOTE,
            |state, tx| state.open_daily_note(tx),
        ))
        .child(empty_action(
            theme,
            state,
            pane_key(pane_index, "empty-study"),
            quick_study_label(),
            &icons::CARDS,
            "",
            |state, _| state.open_planner(),
        ))
        .child(empty_action(
            theme,
            state,
            pane_key(pane_index, "empty-close"),
            t(Msg::Close),
            &icons::CLOSE,
            ids::CLOSE_TAB,
            |state, tx| state.close_active_tab(tx),
        ));
    col()
        .w_full()
        .h_full()
        .center()
        .gap(6.0)
        .child(
            el().size(44.0, 44.0)
                .radius(12.0)
                .center()
                .fill(theme.tint)
                .border(1.0, theme.border)
                .mb(10.0)
                .a11y_hidden()
                .child(icon(&icons::FILE_PLUS, 20.0).color(theme.text_faint)),
        )
        .child(
            text(t(Msg::NewTab))
                .font(theme.ui_at(theme.ui_size + 5.0, 600.0))
                .color(theme.text_normal)
                .mb(14.0),
        )
        .child(actions)
}

/// The empty tab's study action, which opens the planner rather than a review.
fn quick_study_label() -> &'static str {
    match crate::i18n::active() {
        Lang::En => "Study and exams",
        Lang::Es => "Estudio y exámenes",
    }
}

/// One quick action in the empty tab: an icon, the action and its bound keys as keycaps.
/// `command` names the hotkey to show; an empty id shows none.
fn empty_action(
    theme: &Theme,
    state: &State,
    key: String,
    label: &str,
    glyph: &'static rune::Icon,
    command: &str,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    // The localized label may already spell the shortcut in parentheses; the keycaps show it.
    let shown = label.split_once(" (").map_or(label, |(name, _)| name);
    let mut action = row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .hover_group_pointer()
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .radius(theme::CONTROL_RADIUS)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.98)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press_tx(on_press)
        .child(
            icon(glyph, 15.0)
                .color(theme.text_faint)
                .group_color(theme.accent),
        )
        .child(
            text(shown)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .group_color(theme.text_normal)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if !command.is_empty() {
        for cap in crate::commands::hotkey(state, command) {
            action = action.child(theme.keycap(cap));
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::LoadedNote;
    use rune::{Env, Runtime};

    fn runtime_with(state: State) -> Runtime<State> {
        let mut rt = Runtime::new(state, crate::view, (1500.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::on_key);
        rt.poll = Some(crate::poll);
        rt.frame(0.0);
        rt
    }

    fn shell() -> Runtime<State> {
        runtime_with(State::open(vec![crate::fixture::root()], true))
    }

    fn synthetic(source: &str) -> Runtime<State> {
        let mut state = State::open(vec![crate::fixture::root()], true);
        state.panes[0].tabs[0].note = Some(LoadedNote {
            path: "Cards.md".to_owned(),
            source: source.to_owned(),
            document: core_markdown::parse(source),
        });
        state.panes[0].tabs[0].editor.mode = editor_view::Mode::Reading;
        runtime_with(state)
    }

    fn click(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }

    #[test]
    fn a_cut_tab_title_offers_its_path_and_resting_tabs_are_divided() {
        let mut state = State::open(vec![crate::fixture::root()], true);
        crate::tab_menu::scene_many_tabs(&mut state);
        let mut rt = runtime_with(state);
        for _ in 0..3 {
            rt.frame(0.0);
        }
        let elements = rt.elements();
        // Eight tabs share the strip, so long titles are cut and their text offers the path.
        let cut = elements
            .iter()
            .find(|element| {
                element.path.contains("tab-frame") && element.text_cut && element.help.is_some()
            })
            .expect("a cut tab title with a tooltip");
        let help = cut.help.as_deref().unwrap();
        assert!(help.contains('/') && help.ends_with(".md"), "{help}");
        // A one-point hairline sits between resting tabs.
        let dividers = elements
            .iter()
            .filter(|element| {
                element.path.contains("tab-frame")
                    && element.rect[2] == 1.0
                    && element.rect[3] > 10.0
            })
            .count();
        assert!(dividers >= 5, "{dividers} dividers");
    }

    #[test]
    fn tab_close_and_new_tab_buttons_name_their_hotkeys() {
        let rt = shell();
        let elements = rt.elements();
        let help = |prefix: &str| {
            elements
                .iter()
                .find(|element| {
                    element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with(prefix))
                })
                .and_then(|element| element.help.clone())
                .unwrap_or_else(|| panic!("{prefix} has a tooltip"))
        };
        let new_tab = help("pane:0:new-tab");
        assert!(new_tab.starts_with("New tab"), "{new_tab}");
        let keys = crate::commands::hotkey(&rt.state, ids::NEW_TAB).join(" ");
        assert!(new_tab.ends_with(&keys), "{new_tab} ends with {keys}");
        let close = help("pane:0:tab-close:");
        assert!(close.starts_with("Close tab"), "{close}");
    }

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    #[test]
    fn the_empty_tab_actions_are_live() {
        let mut rt = shell();
        rt.update(|state, tx| state.new_empty_tab(0, tx));
        rt.frame(0.0);
        let elements = rt.elements();
        for suffix in [
            "empty-new-note",
            "empty-go-to-file",
            "empty-daily-note",
            "empty-study",
        ] {
            let element = elements
                .iter()
                .find(|element| element.key.as_deref() == Some(&pane_key(0, suffix)[..]))
                .unwrap_or_else(|| panic!("{suffix} is in the empty tab"));
            assert!(element.focusable, "{suffix} is enabled");
        }

        click(&mut rt, &pane_key(0, "empty-go-to-file"));
        assert!(rt.state.palette.is_open(), "the switcher opens");
        assert_eq!(rt.state.palette.mode, Some(crate::palette::Mode::Switcher));

        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        click(&mut rt, &pane_key(0, "empty-study"));
        assert!(rt.state.study.is_open(), "the planner opens");
    }

    #[test]
    fn the_flashcards_badge_counts_the_open_note_and_starts_a_review() {
        let mut rt = synthetic(
            "#flashcards\n\nWhat is a mutex? :: A mutual exclusion lock\n\nWhich call? ::: Which caller?\n",
        );
        let badge = pane_key(0, "flashcards-badge");
        let elements = rt.elements();
        let element = elements
            .iter()
            .find(|element| element.key.as_deref() == Some(&badge[..]))
            .expect("the badge is in the header");
        assert_eq!(element.role, "button");
        assert_eq!(element.label.as_deref(), Some("3 cards"));
        assert!(texts(&rt).iter().any(|text| text == "3 cards"));

        click(&mut rt, &badge);
        assert!(rt.state.study.is_open(), "the badge starts a review");
    }

    #[test]
    fn a_note_without_cards_has_no_badge() {
        let rt = synthetic("# Notes\n\nNo cards here.\n");
        assert!(
            rt.find(&pane_key(0, "flashcards-badge")).is_none(),
            "the pill only shows for notes with cards"
        );
    }

    #[test]
    fn a_graph_tab_names_itself_in_the_header() {
        let mut rt = shell();
        rt.update(|state, _| state.panes[0].tabs[0].graph = true);
        rt.frame(0.0);
        assert!(
            texts(&rt).iter().any(|text| text == "Graph view"),
            "the breadcrumb reads the localized name"
        );
    }
}
