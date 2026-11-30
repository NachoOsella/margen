//! The workspace: tab strip, view header, reading view and the status box.

use rune::{Color, El, ScrollSpec, col, el, icon, row, spacer, text};

use crate::State;
use crate::icons;
use crate::reading;
use crate::statusbar;
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::widgets::placeholder_button;

pub fn view(theme: &Theme, state: &State) -> El {
    let mut workspace = col()
        .key("workspace")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(theme.bg_primary)
        .child(tab_strip(theme, state))
        .child(view_header(theme, state))
        .child(note(theme, state));
    if let Some(note) = &state.open {
        workspace = workspace.child(statusbar::view(theme, note));
    }
    if let Some(notice) = &state.notice {
        workspace = workspace.child(
            el().key("note-notice")
                .role("status")
                .label("Could not open note")
                .pin(None, Some(88.0), Some(12.0), None)
                .max_w(420.0)
                .px(12.0)
                .py(8.0)
                .fill(theme.bg_secondary)
                .border(1.0, theme.border)
                .radius(6.0)
                .child(
                    text(notice)
                        .font(theme::ui(400.0))
                        .color(theme.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
    }
    workspace
}

fn tab_strip(theme: &Theme, state: &State) -> El {
    let mut tabs = row()
        .key("tab-list")
        .role("tablist")
        .label("Open notes")
        .h_full()
        .items_center()
        .focus_group();
    if let Some(note) = &state.open {
        tabs = tabs.child(active_tab(theme, note));
    }
    row()
        .key("tab-strip")
        .w_full()
        .h(theme::TAB_STRIP_HEIGHT)
        .pr(10.0)
        .fill(theme.bg_secondary)
        .items_center()
        .child(tabs)
        .child(
            placeholder_button(theme, "new-tab", "New tab", &icons::PLUS)
                .size(28.0, 28.0)
                .ml(4.0),
        )
        .child(spacer())
        .child(
            el().key("tab-list-menu")
                .size(24.0, 24.0)
                .center()
                .child(icon(&icons::CHEVRON_DOWN, 16.0).color(theme.text_faint)),
        )
}

fn active_tab(theme: &Theme, note: &LoadedNote) -> El {
    let title = vault::note_title(&note.path);
    row()
        .key("tab-open-note-frame")
        .w(theme::TAB_WIDTH)
        .min_w(0.0)
        .h_full()
        .corners([theme::TAB_RADIUS, theme::TAB_RADIUS, 0.0, 0.0])
        .fill(theme.tab_active)
        .items_center()
        .child(
            row()
                .key("tab-open-note")
                .role("tab")
                .label(title.clone())
                .focusable(true)
                .focus_selected(true)
                .controls("note-viewport")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(14.0)
                .items_center()
                .child(
                    text(title)
                        .font(theme::ui(400.0))
                        .color(theme.text_normal)
                        .grow(1.0)
                        .truncate(),
                ),
        )
        .child(
            el().key("tab-close")
                .role("button")
                .label("Close note")
                .disabled(true)
                .size(20.0, 20.0)
                .radius(3.0)
                .center()
                .fill(Color::TRANSPARENT)
                .mr(8.0)
                .child(icon(&icons::CLOSE, 14.0).color(theme.text_faint)),
        )
}

fn view_header(theme: &Theme, state: &State) -> El {
    let mut crumbs = row()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .justify_center();
    if let Some(note) = &state.open {
        let parts = breadcrumbs(&note.path);
        let last = parts.len().saturating_sub(1);
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                crumbs = crumbs.child(
                    text("/")
                        .font(theme::ui(400.0))
                        .color(theme.text_faint)
                        .nowrap(),
                );
            }
            let crumb = text(part.clone())
                .font(theme::ui(400.0))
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
        .key("view-header")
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
                .child(
                    placeholder_button(theme, "nav-back", "Back", &icons::ARROW_LEFT)
                        .size(24.0, 24.0),
                )
                .child(
                    placeholder_button(theme, "nav-forward", "Forward", &icons::ARROW_RIGHT)
                        .size(24.0, 24.0),
                ),
        )
        .child(crumbs)
        .child(
            row()
                .w(110.0)
                .gap(2.0)
                .items_center()
                .justify_end()
                .child(
                    placeholder_button(theme, "reading-mode", "Reading view", &icons::BOOK_OPEN)
                        .size(24.0, 24.0),
                )
                .child(
                    placeholder_button(theme, "view-more", "More options", &icons::MORE)
                        .size(24.0, 24.0),
                ),
        )
}

fn breadcrumbs(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = path
        .rsplit_once('/')
        .map(|(parent, _)| parent.split('/').map(str::to_owned).collect())
        .unwrap_or_default();
    parts.push(vault::note_title(path));
    parts
}

fn note(theme: &Theme, state: &State) -> El {
    let label = state
        .open
        .as_ref()
        .map(|note| vault::note_title(&note.path))
        .unwrap_or_else(|| "Note".to_owned());
    let mut panel = col()
        .key("note-viewport")
        .role("tabpanel")
        .label(label)
        .focusable(true)
        .focus_ring(1.0, -1.0, theme.accent)
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(32.0)
        .pt(12.0)
        .pb(16.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(reading::content(theme, state));
    if state.open.is_some() {
        panel = panel.labelled_by("tab-open-note");
    }
    panel
}
