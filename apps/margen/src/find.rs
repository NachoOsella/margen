//! Find and replace in the open note: a bar pinned to the top right of the pane.
//!
//! Matches come from `core_editor`'s search over the editor's own text, so they are byte ranges
//! of the field. The bar never keeps a copy of them: the counter, the highlights and the steps
//! recompute from the text, and the current match is whichever match the editor's selection
//! covers, so an edit made between two steps cannot leave a stale range behind. Replacing goes
//! through [`EditorTab::apply_editor`](crate::editor_view::EditorTab::apply_editor), one undo
//! step in the field, then the same change path as typing, so dirty tracking and autosave apply.

use std::ops::Range;

use core_editor::{Command as EditCommand, Editor, SearchOptions};
use rune::{Color, El, Key, KeyEvent, Mods, TextEdit, Tx, col, el, icon, row, text, text_input};

use crate::commands::Command;
use crate::editor_view::Mode;
use crate::i18n::{Msg, t};
use crate::icons;
use crate::theme::{self, Theme};
use crate::{State, pane_key, pane_viewport};

/// Longest editor selection that seeds the query; a longer one is not a search term.
const SEED_MAX_CHARS: usize = 200;
/// Most matches drawn as highlights, so a one-letter query in a long note stays cheap.
const MAX_HIGHLIGHTS: usize = 1000;
const FIELD_WIDTH: f32 = 200.0;
/// The narrowest a field gets in a narrow pane before the bar stops shrinking.
const FIELD_MIN_WIDTH: f32 = 72.0;
/// The counter's width, and its narrower width in a narrow pane.
const COUNTER_WIDTH: f32 = 64.0;
const COUNTER_NARROW_WIDTH: f32 = 44.0;
/// Everything on the find row but its field and counter: the toggle, the case switch, the
/// previous, next and close buttons, the row's six gaps, the bar's padding and border.
const ROW_CHROME: f32 = 5.0 * (theme::SEARCH_OPTION_SIZE + 2.0) + 6.0 * 4.0 + 2.0 * 6.0 + 2.0;
/// The room the bar keeps from the pane's right edge, and from both edges in a narrow pane.
const BAR_RIGHT: f32 = 16.0;
const BAR_NARROW_MARGIN: f32 = 8.0;

/// How the bar fits a pane `pane_width` wide (`0.0` before its first layout): its right
/// margin, its widest extent, the field's width and the counter's.
struct Fit {
    right: f32,
    max_width: Option<f32>,
    field: f32,
    counter: f32,
}

fn fit(pane_width: f32) -> Fit {
    let roomy = ROW_CHROME + COUNTER_WIDTH + FIELD_WIDTH + BAR_RIGHT + 12.0;
    if pane_width <= 0.0 || pane_width >= roomy {
        return Fit {
            right: BAR_RIGHT,
            max_width: None,
            field: FIELD_WIDTH,
            counter: COUNTER_WIDTH,
        };
    }
    // A narrow pane: thinner margins, and the field takes the first line beside the toggle so
    // the other controls wrap below it, inside the pane rather than into its neighbour.
    let room = pane_width - 2.0 * BAR_NARROW_MARGIN;
    let beside_toggle = room - 2.0 * 6.0 - 2.0 - (theme::SEARCH_OPTION_SIZE + 2.0) - 4.0;
    Fit {
        right: BAR_NARROW_MARGIN,
        max_width: Some(room),
        field: beside_toggle.clamp(FIELD_MIN_WIDTH, FIELD_WIDTH + 80.0),
        counter: COUNTER_NARROW_WIDTH,
    }
}
const BAR_TOP: f32 = theme::TAB_STRIP_HEIGHT + theme::VIEW_HEADER_HEIGHT + 8.0;
/// Room the bar covers at the top of the viewport; a match under it is scrolled down into view.
const BAR_COVER: f32 = 84.0;

/// The bar's state, kept on [`State`].
pub struct Find {
    /// The pane and tab the bar searches, while it is open.
    pub target: Option<(usize, u64)>,
    pub query: TextEdit,
    pub replacement: TextEdit,
    /// Whether the replace row shows.
    pub replace: bool,
    pub match_case: bool,
    /// Where the selection started when the bar opened: typing a query selects the first match
    /// from here.
    origin: usize,
}

impl Default for Find {
    fn default() -> Self {
        Self {
            target: None,
            query: TextEdit::new(""),
            replacement: TextEdit::new(""),
            replace: false,
            match_case: false,
            origin: 0,
        }
    }
}

impl Find {
    fn options(&self) -> SearchOptions {
        SearchOptions {
            case_insensitive: !self.match_case,
            ..SearchOptions::default()
        }
    }
}

/// Every match of `query` in `text`, as byte ranges.
pub fn matches_in(text: &str, query: &str, options: SearchOptions) -> Vec<Range<usize>> {
    Editor::new(text)
        .find_all(query, options)
        .unwrap_or_default()
        .into_iter()
        .map(|found| found.range)
        .collect()
}

/// The highlights for tab `tab_id` while the bar searches it, and which one is current.
pub fn highlights(state: &State, tab_id: u64) -> Option<(Vec<Range<usize>>, Option<usize>)> {
    let (_, id) = state.find_target()?;
    if id != tab_id {
        return None;
    }
    let mut found = state.find_matches();
    let current = state.find_current(&found);
    found.truncate(MAX_HIGHLIGHTS);
    Some((found, current))
}

impl State {
    /// The pane and tab the open bar searches, when that tab still shows its note in the
    /// editable view of its pane.
    pub(crate) fn find_target(&self) -> Option<(usize, u64)> {
        let (pane, id) = self.find.target?;
        let tab = self.panes.get(pane)?.active_tab();
        let searchable = tab.id == id
            && tab.note.is_some()
            && !tab.editor.path.is_empty()
            && tab.editor.mode.is_editable();
        searchable.then_some((pane, id))
    }

    fn find_text(&self) -> Option<&TextEdit> {
        let (_, id) = self.find_target()?;
        self.tab_with_id(id).map(|tab| &tab.editor.text)
    }

    fn find_matches(&self) -> Vec<Range<usize>> {
        match self.find_text() {
            Some(field) => matches_in(&field.text, &self.find.query.text, self.find.options()),
            None => Vec::new(),
        }
    }

    /// The match the editor's selection covers.
    fn find_current(&self, found: &[Range<usize>]) -> Option<usize> {
        let field = self.find_text()?;
        let (start, end) = field.range();
        found
            .iter()
            .position(|range| range.start == start && range.end == end)
    }

    /// Opens the bar on the active note, or focuses it when it is open. `replace` shows the
    /// replace row. A note in the reading view switches to the editable view, where matches can
    /// be selected and replaced; a tab without a note does nothing.
    pub fn open_find(&mut self, replace: bool, tx: &mut Tx) {
        let pane = self.active_pane;
        let Some(tab) = self.panes.get(pane).map(|pane| pane.active_tab()) else {
            return;
        };
        if tab.graph || tab.note.is_none() || tab.editor.path.is_empty() {
            return;
        }
        let id = tab.id;
        if !tab.editor.mode.is_editable() {
            self.set_editor_mode(pane, Mode::Live);
        }
        let reopened = self.find.target == Some((pane, id));
        if !reopened && let Some(field) = self.tab_with_id(id).map(|tab| &tab.editor.text) {
            let (start, end) = field.range();
            let selected = &field.text[start..end];
            if !selected.is_empty()
                && !selected.contains('\n')
                && selected.chars().count() <= SEED_MAX_CHARS
            {
                let selected = selected.to_owned();
                self.find.query.replace_text(selected);
            }
            self.find.origin = start;
        }
        self.find.target = Some((pane, id));
        self.find.replace |= replace;
        let length = self.find.query.text.len();
        self.find.query.set_selection(0, length);
        // Replace focuses its own field only once there is something to replace.
        if replace && !self.find.query.text.is_empty() {
            let length = self.find.replacement.text.len();
            self.find.replacement.set_selection(0, length);
            tx.focus(pane_key(pane, "find-replace-input"), true);
        } else {
            tx.focus(pane_key(pane, "find-input"), true);
        }
        if !reopened {
            self.find_from_origin(tx);
        }
    }

    /// Closes the bar and gives the editor back its focus, with the current match selected.
    pub fn close_find(&mut self, tx: &mut Tx) {
        let target = self.find_target();
        self.find.target = None;
        if let Some((pane, _)) = target {
            tx.focus(pane_key(pane, "editor"), true);
        }
    }

    /// The query or its options changed: select the first match from where the bar opened.
    fn find_from_origin(&mut self, tx: &mut Tx) {
        let found = self.find_matches();
        let origin = self.find.origin;
        if let Some(index) = found
            .iter()
            .position(|range| range.start >= origin)
            .or((!found.is_empty()).then_some(0))
        {
            self.select_match(found[index].clone(), tx);
        }
    }

    /// Selects the next match after the current one, or before it when `forward` is false,
    /// wrapping at either end.
    pub fn find_step(&mut self, forward: bool, tx: &mut Tx) {
        let found = self.find_matches();
        if found.is_empty() {
            return;
        }
        let Some(field) = self.find_text() else {
            return;
        };
        let (start, end) = field.range();
        let index = match (self.find_current(&found), forward) {
            (Some(index), true) => (index + 1) % found.len(),
            (Some(index), false) => (index + found.len() - 1) % found.len(),
            (None, true) => found
                .iter()
                .position(|range| range.start >= end)
                .unwrap_or(0),
            (None, false) => found
                .iter()
                .rposition(|range| range.end <= start)
                .unwrap_or(found.len() - 1),
        };
        self.select_match(found[index].clone(), tx);
    }

    /// Vim's `n` and `N` (and `*` and `#` with `word`): moves the caret of the active editable
    /// note to the start of the next match of the query after it, or the last one before it,
    /// wrapping at either end. Unlike [`Self::find_step`] it works with the bar closed, keeps the
    /// keyboard in the editor and leaves a caret rather than a selection, as a Normal-mode cursor
    /// is. Returns whether the caret moved to a match.
    pub(crate) fn vim_find_step(
        &mut self,
        forward: bool,
        word: Option<String>,
        tx: &mut Tx,
    ) -> bool {
        let pane = self.active_pane;
        let Some(tab) = self.panes.get(pane).map(|pane| pane.active_tab()) else {
            return false;
        };
        if tab.graph || tab.note.is_none() || tab.editor.path.is_empty() {
            return false;
        }
        let id = tab.id;
        if !tab.editor.mode.is_editable() {
            self.set_editor_mode(pane, Mode::Live);
        }
        if let Some(word) = word {
            self.find.query.replace_text(word);
        }
        if self.find.query.text.is_empty() {
            return false;
        }
        self.find.target = Some((pane, id));
        let found = self.find_matches();
        let Some(caret) = self.tab_with_id(id).map(|tab| tab.editor.text.focus) else {
            return false;
        };
        let next = if forward {
            found
                .iter()
                .find(|range| range.start > caret)
                .or(found.first())
        } else {
            found
                .iter()
                .rev()
                .find(|range| range.start < caret)
                .or(found.last())
        };
        let Some(start) = next.map(|range| range.start) else {
            return false;
        };
        if let Some(tab) = self.tab_with_id_mut(id) {
            tab.editor.select_body_range(start..start);
        }
        reveal(pane, start, tx);
        true
    }

    fn select_match(&mut self, range: Range<usize>, tx: &mut Tx) {
        let Some((pane, id)) = self.find_target() else {
            return;
        };
        if let Some(tab) = self.tab_with_id_mut(id) {
            // A match inside a collapsed block opens the fold, so the selection is on screen.
            tab.editor.select_body_range(range.clone());
        }
        reveal(pane, range.start, tx);
    }

    /// Replaces the current match and selects the next one. Without a current match, selects
    /// the next match first, so the user sees what the next press replaces.
    pub fn replace_current(&mut self, tx: &mut Tx) {
        let found = self.find_matches();
        let Some(index) = self.find_current(&found) else {
            self.find_step(true, tx);
            return;
        };
        let Some((_, id)) = self.find_target() else {
            return;
        };
        let replacement = self.find.replacement.text.clone();
        let now_ms = (tx.clock() * 1000.0) as u64;
        let changed = self.tab_with_id_mut(id).is_some_and(|tab| {
            tab.editor.apply_editor(|editor| {
                let command = if replacement.is_empty() {
                    EditCommand::DeleteBackward
                } else {
                    EditCommand::InsertText(replacement)
                };
                editor.apply(command, now_ms)
            })
        });
        if !changed {
            return;
        }
        self.editor_changed(id, tx);
        let caret = found[index].start + self.find.replacement.text.len();
        let found = self.find_matches();
        if let Some(next) = found
            .iter()
            .position(|range| range.start >= caret)
            .or((!found.is_empty()).then_some(0))
        {
            self.select_match(found[next].clone(), tx);
        }
    }

    /// Replaces every match as one undo step.
    pub fn replace_all_matches(&mut self, tx: &mut Tx) {
        let Some((_, id)) = self.find_target() else {
            return;
        };
        let query = self.find.query.text.clone();
        let replacement = self.find.replacement.text.clone();
        let options = self.find.options();
        let now_ms = (tx.clock() * 1000.0) as u64;
        let changed = self.tab_with_id_mut(id).is_some_and(|tab| {
            tab.editor.apply_editor(|editor| {
                editor
                    .replace_all(&query, &replacement, options, now_ms)
                    .is_ok_and(|count| count > 0)
            })
        });
        if changed {
            self.editor_changed(id, tx);
        }
    }

    fn toggle_match_case(&mut self, tx: &mut Tx) {
        self.find.match_case = !self.find.match_case;
        self.find_from_origin(tx);
    }
}

/// Scrolls the pane so byte `at` of its editor shows below the bar. The line's place comes from
/// the last layout; the viewport's box is read after it, so this lands a frame later.
fn reveal(pane: usize, at: usize, tx: &mut Tx) {
    tx.text_line(
        pane_key(pane, "editor"),
        at,
        move |_: &mut State, line, tx: &mut Tx| {
            let Some(line) = line else {
                return;
            };
            let viewport = pane_viewport(pane);
            tx.read_layout(
                viewport.clone(),
                move |state: &mut State, rect, tx: &mut Tx| {
                    let Some([_, top, _, height]) = rect else {
                        return;
                    };
                    let [_, y, _, line_height] = line.rect;
                    if y >= top + BAR_COVER && y + line_height <= top + height {
                        return;
                    }
                    let Some(scroll) = state
                        .panes
                        .get(pane)
                        .and_then(|pane| pane.scroll_live.lock().ok().map(|scroll| *scroll))
                    else {
                        return;
                    };
                    let target = (scroll + y - top - height / 3.0).max(0.0);
                    tx.scroll_to_instant(viewport, 0.0, target);
                },
            );
        },
    );
}

fn plain(mods: Mods) -> bool {
    !mods.cmd && !mods.ctrl && !mods.alt && !mods.logo
}

fn find_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Enter if plain(event.mods) => {
            state.find_step(!event.mods.shift, tx);
            true
        }
        Key::Escape if event.mods == Mods::default() => {
            state.close_find(tx);
            true
        }
        _ => false,
    }
}

fn replace_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Enter if event.mods == Mods::default() => {
            state.replace_current(tx);
            true
        }
        Key::Escape if event.mods == Mods::default() => {
            state.close_find(tx);
            true
        }
        _ => false,
    }
}

/// The bar for `pane`, when it is open on that pane's active tab.
pub fn view(theme: &Theme, state: &State, pane: usize) -> Option<El> {
    let (target, _) = state.find_target()?;
    if target != pane {
        return None;
    }
    let found = state.find_matches();
    let current = state.find_current(&found);
    let counter = if state.find.query.text.is_empty() {
        String::new()
    } else if found.is_empty() {
        t(Msg::NoMatches).to_owned()
    } else {
        format!("{} / {}", current.map_or(0, |index| index + 1), found.len())
    };

    let fit = fit(state.pane_width(pane));
    let width = fit.field;
    let find_field = field(
        theme,
        width,
        &state.find.query,
        pane_key(pane, "find-input"),
        t(Msg::FindInNote),
        t(Msg::Find),
    )
    .on_edit(|state: &mut State| &mut state.find.query)
    .on_input_change(|state: &mut State, tx: &mut Tx| state.find_from_origin(tx))
    .on_input_key(find_key);

    let toggle_glyph = if state.find.replace {
        &icons::CHEVRON_DOWN
    } else {
        &icons::CHEVRON_RIGHT
    };
    let toggle = small_button(
        theme,
        pane_key(pane, "find-toggle-replace"),
        t(Msg::ToggleReplace),
    )
    .expanded(state.find.replace)
    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
        state.find.replace = !state.find.replace;
        if state.find.replace {
            tx.focus(pane_key(pane, "find-replace-input"), true);
        }
    })
    .child(icon(toggle_glyph, 14.0).color(theme.text_muted));

    let match_case = state.find.match_case;
    let case_toggle = small_button(theme, pane_key(pane, "find-match-case"), t(Msg::MatchCase))
        .role("switch")
        .checked(match_case)
        .fill(if match_case {
            theme.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if match_case {
                theme.accent.alpha(0.35)
            } else {
                Color::TRANSPARENT
            },
        )
        .on_press_tx(|state: &mut State, tx: &mut Tx| state.toggle_match_case(tx))
        .child(
            text("Aa")
                .font(theme.ui_at(11.5, 500.0))
                .color(if match_case {
                    theme.accent
                } else {
                    theme.text_faint
                }),
        );

    let missing = found.is_empty() && !state.find.query.text.is_empty();
    // The controls after the field move as one group: in a narrow pane they wrap together onto
    // a second line, starting under the field.
    let mut controls = row().gap(4.0).items_center();
    if fit.max_width.is_some() {
        controls = controls.ml(theme::SEARCH_OPTION_SIZE + 2.0 + 4.0);
    }
    let controls = controls
        .child(case_toggle)
        .child(
            row().min_w(fit.counter).justify_center().child(
                text(counter)
                    .key(pane_key(pane, "find-counter"))
                    .role("status")
                    .font(theme.ui_small(500.0).tracking(0.2))
                    .color(if missing {
                        theme.text_error
                    } else {
                        theme.text_muted
                    })
                    .fill(if state.find.query.text.is_empty() {
                        Color::TRANSPARENT
                    } else if missing {
                        theme.text_error.alpha(0.12)
                    } else {
                        theme.tint
                    })
                    .px(7.0)
                    .py(2.0)
                    .radius(9.0)
                    .nowrap(),
            ),
        )
        .child(
            small_button(
                theme,
                pane_key(pane, "find-previous"),
                t(Msg::PreviousMatch),
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| state.find_step(false, tx))
            .child(icon(&icons::ARROW_UP, 14.0).color(theme.text_muted)),
        )
        .child(
            small_button(theme, pane_key(pane, "find-next"), t(Msg::NextMatch))
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.find_step(true, tx))
                .child(icon(&icons::ARROW_DOWN, 14.0).color(theme.text_muted)),
        )
        .child(
            small_button(theme, pane_key(pane, "find-close"), t(Msg::CloseFind))
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.close_find(tx))
                .child(icon(&icons::CLOSE, 14.0).color(theme.text_muted)),
        );
    let find_row = row()
        .gap(4.0)
        .flex_wrap()
        .items_center()
        .child(toggle)
        .child(find_field)
        .child(controls);

    let mut bar = col()
        .key(pane_key(pane, "find-bar"))
        .role("search")
        .label(t(Msg::FindInNote))
        .pin(None, Some(BAR_TOP), Some(fit.right), None)
        .padding(6.0)
        .gap(6.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .radius(10.0)
        .box_shadow(theme.menu_shadow())
        // Escape from any control in the bar, not only its fields.
        .on_key(|state: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if event.key == Key::Escape && event.mods == Mods::default() {
                state.close_find(tx);
                return true;
            }
            false
        })
        .child(find_row);
    if state.find.replace {
        let replace_field = field(
            theme,
            width,
            &state.find.replacement,
            pane_key(pane, "find-replace-input"),
            t(Msg::ReplaceWith),
            t(Msg::ReplaceWith),
        )
        .on_edit(|state: &mut State| &mut state.find.replacement)
        .on_input_key(replace_key);
        let mut actions = row().gap(4.0).items_center();
        if fit.max_width.is_some() {
            actions = actions.ml(theme::SEARCH_OPTION_SIZE + 2.0 + 4.0);
        }
        let actions = actions
            .child(
                text_button(theme, pane_key(pane, "find-replace"), t(Msg::ReplaceOne))
                    .on_press_tx(|state: &mut State, tx: &mut Tx| state.replace_current(tx)),
            )
            .child(
                text_button(
                    theme,
                    pane_key(pane, "find-replace-all"),
                    t(Msg::ReplaceAll),
                )
                .on_press_tx(|state: &mut State, tx: &mut Tx| state.replace_all_matches(tx)),
            );
        bar = bar.child(
            // The spacer matches the toggle above, so both fields start on one edge; in a
            // narrow pane the two buttons wrap together under the field.
            row()
                .gap(4.0)
                .flex_wrap()
                .items_center()
                .child(el().size(
                    theme::SEARCH_OPTION_SIZE + 2.0,
                    theme::SEARCH_OPTION_SIZE + 2.0,
                ))
                .child(replace_field)
                .child(actions),
        );
    }
    if let Some(max_width) = fit.max_width {
        bar = bar.max_w(max_width);
    }
    Some(crate::motion::popover(bar, state))
}

fn field(
    theme: &Theme,
    width: f32,
    edit: &TextEdit,
    key: String,
    label: &str,
    placeholder: &str,
) -> El {
    text_input(edit, theme.ui(400.0))
        .key(key)
        .role("textbox")
        .label(label)
        .single_line()
        .w(width)
        .h(theme::SEARCH_FIELD_HEIGHT - 2.0)
        .px(9.0)
        .radius(theme::CONTROL_RADIUS)
        .fill(theme.input_bg)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .focus_border(theme.text_faint)
        .color(theme.text_normal)
        .caret(theme.accent, theme.accent.alpha(0.24))
        .placeholder(placeholder, theme.text_faint)
}

fn small_button(theme: &Theme, key: String, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .press_on_return()
        .size(
            theme::SEARCH_OPTION_SIZE + 2.0,
            theme::SEARCH_OPTION_SIZE + 2.0,
        )
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.item_hover)
        .press_fill(theme.item_active)
        .press_scale(0.94)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
}

/// A text action as tall as the fields beside it.
fn text_button(theme: &Theme, key: String, label: &str) -> El {
    crate::widgets::button_at(
        theme,
        &key,
        label,
        crate::widgets::Tier::Secondary,
        theme::SEARCH_FIELD_HEIGHT - 2.0,
    )
}

/// `Mod+F` and `Mod+H`.
pub fn commands() -> Vec<Command> {
    vec![
        Command::new(
            core_config::commands::FIND,
            "Find in current note",
            |state, tx| state.open_find(false, tx),
        ),
        Command::new(
            core_config::commands::REPLACE,
            "Find and replace in current note",
            |state, tx| state.open_find(true, tx),
        ),
    ]
}
