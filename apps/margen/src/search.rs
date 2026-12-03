//! The search view in the left sidebar: a query field, its options and the matches of the vault
//! grouped by file.
//!
//! Matching comes from [`core_index::Index::search_with`], so a query understands bare words,
//! quoted phrases, `/regex/`, `tag:`, `path:` and `file:`, and Match case is applied there,
//! before scoring and before the file limit. Typing rests for [`DEBOUNCE`] and the query then
//! runs on a task thread against the index revision the window holds, so a large vault never
//! stalls input. Headless and test states search inline in [`poll`], the way they load their
//! vault, so scenes and tests stay deterministic.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use core_index::{Index, QueryError, SearchHit, SearchOptions, Snippet};
use rune::{
    Align, Color, El, Key, KeyEvent, Mods, ScrollSpec, Span, TextEdit, Tx, col, el, icon, rich,
    row, text, text_input,
};

use crate::icons;
use crate::notes_ops::localized;
use crate::theme::{self, Theme};
use crate::widgets;
use crate::{LineTarget, State, pane_viewport};

/// How long typing rests before the query runs.
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// Matching files listed at once. [`Results::more`] marks a query with further matches.
const RESULT_LIMIT: usize = 100;

/// Of a matching line, the bytes a snippet shows around its first match.
const SNIPPET_BYTES: usize = 96;

/// The sidebar search: the query field's buffer, the options and the last answer.
#[derive(Default)]
pub struct Search {
    /// What the field shows.
    edit: TextEdit,
    /// The text the debounce last saw, so only a real edit restarts it.
    watching: String,
    /// The query the current generation asks.
    query: String,
    /// Bumped on every text, option or index change. Results belong to one generation.
    generation: u64,
    /// The generation the listed results answer.
    shown: u64,
    /// When the resting query runs, on the window clock.
    due: Option<f64>,
    /// The destination tab when Enter was pressed before the answer arrived.
    /// Any edit or new generation drops it.
    submitted: Option<u64>,
    results: Vec<SearchHit>,
    more: bool,
    error: Option<String>,
    /// Files the reader closed. A file with matches starts open.
    collapsed: HashSet<String>,
    match_case: bool,
}

/// One query's answer: the files to list and whether the list stops short.
#[derive(Debug)]
pub struct Results {
    pub hits: Vec<SearchHit>,
    pub more: bool,
}

impl Search {
    pub(crate) fn input(&self) -> &str {
        &self.edit.text
    }

    pub(crate) fn set_query(&mut self, query: &str) {
        self.edit.replace_text(query);
        self.watching.clone_from(&self.edit.text);
        self.invalidate();
        self.rerun();
    }

    /// The matches on screen, in score order.
    pub fn hits(&self) -> &[SearchHit] {
        &self.results
    }

    /// What the query field shows.
    pub fn query(&self) -> &str {
        &self.edit.text
    }

    /// Why the last query was rejected.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether a query matched more files than [`RESULT_LIMIT`].
    pub fn truncated(&self) -> bool {
        self.more
    }

    /// Throw the listed answer away; the next dispatch answers the current generation.
    fn invalidate(&mut self) {
        self.generation += 1;
        self.due = None;
        self.results.clear();
        self.more = false;
        self.error = None;
        self.submitted = None;
    }

    /// Empty the field and the answer with it.
    fn clear(&mut self) {
        self.edit.clear();
        self.watching.clear();
        self.query.clear();
        self.invalidate();
        self.shown = self.generation;
    }

    /// Run the current query as soon as polling runs, without a debounce.
    fn rerun(&mut self) {
        self.due = Some(f64::NEG_INFINITY);
    }

    fn toggle(&mut self, path: &str) {
        let open = self.collapsed.contains(path);
        self.set_open(path, open);
    }

    fn set_open(&mut self, path: &str, open: bool) {
        if open {
            self.collapsed.remove(path);
        } else {
            self.collapsed.insert(path.to_owned());
        }
    }

    /// Whether the listed matches answer what the field says and the options ask.
    fn is_current(&self) -> bool {
        self.shown == self.generation && self.query == self.edit.text
    }
}

/// Run `query` against `index` for the panel.
///
/// # Errors
///
/// Returns [`QueryError`] when the query does not parse.
pub fn run(index: &Index, query: &str, options: SearchOptions) -> Result<Results, QueryError> {
    let mut hits = index.search_with(query, RESULT_LIMIT + 1, options)?;
    let more = hits.len() > RESULT_LIMIT;
    hits.truncate(RESULT_LIMIT);
    Ok(Results { hits, more })
}

/// Apply a query's answer. An answer for an older query or an older index revision is dropped,
/// since the panel already asks something else.
pub fn apply_results(
    state: &mut State,
    generation: u64,
    revision: u64,
    result: Result<Results, String>,
    tx: &mut Tx,
) -> bool {
    let panel = &mut state.search;
    if generation != panel.generation
        || revision != state.index_revision
        || panel.query != panel.edit.text
    {
        return false;
    }
    match result {
        Ok(results) => {
            panel.results = results.hits;
            panel.more = results.more;
            panel.error = None;
        }
        Err(error) => {
            panel.results.clear();
            panel.more = false;
            panel.error = Some(error);
        }
    }
    panel.shown = generation;
    let submitted = panel.submitted.take();
    if submitted.is_some()
        && submitted == state.active_tab().map(|tab| tab.id)
        && state.sidebar_open
        && state.sidebar_panel == crate::sidebar::Panel::Search
        && tx.focused() == Some("search-input")
    {
        open_first(state, tx);
    }
    true
}

/// Debounce typing and run the resting query. Called from the window's `poll`.
pub fn poll(state: &mut State, clock: f64, tx: &mut Tx) -> bool {
    if state.search.edit.text != state.search.watching {
        state.search.watching.clone_from(&state.search.edit.text);
        state.search.invalidate();
        state.search.due = Some(clock + DEBOUNCE.as_secs_f64());
        tx.wake_after(DEBOUNCE);
        return false;
    }
    let Some(due) = state.search.due else {
        return false;
    };
    if clock < due {
        // A frame arrived before the deadline: sleep what is left of the debounce.
        tx.wake_after(Duration::from_secs_f64(due - clock));
        return false;
    }
    state.search.due = None;
    let query = state.search.edit.text.clone();
    let options = SearchOptions {
        match_case: state.search.match_case,
    };
    state.search.query = query.clone();
    let generation = state.search.generation;
    let revision = state.index_revision;
    if state.sync {
        let result = run(&state.index, &query, options).map_err(|error| error.to_string());
        apply_results(state, generation, revision, result, tx)
    } else {
        state.loader.start_search(
            Arc::clone(&state.index),
            revision,
            generation,
            query,
            options,
        );
        false
    }
}

/// A new index revision was installed: drop the old answer and ask again.
pub fn index_changed(state: &mut State) {
    state.search.invalidate();
    if !state.search.edit.text.is_empty() {
        state.search.rerun();
    }
}

/// Show a query's matches without waiting, for a headless scene.
pub fn show(state: &mut State, query: &str) {
    state.search.edit.replace_text(query);
    state.search.watching.clone_from(&state.search.edit.text);
    state.search.query.clone_from(&state.search.edit.text);
    state.search.invalidate();
    let generation = state.search.generation;
    let revision = state.index_revision;
    let options = SearchOptions {
        match_case: state.search.match_case,
    };
    let result = run(&state.index, &state.search.query, options).map_err(|error| error.to_string());
    let _ = apply_results(state, generation, revision, result, &mut Tx::default());
}

/// Escape in the query field: the first press clears the query, the next returns to the note.
pub fn escape(state: &mut State, tx: &mut Tx) -> bool {
    if !state.search.edit.text.is_empty() {
        state.search.clear();
        tx.focus("search-input", true);
        return true;
    }
    let pane = state.active_pane;
    tx.focus(pane_viewport(pane), true);
    true
}

#[cfg(test)]
pub(crate) fn type_text(state: &mut State, text: &str) {
    state.search.edit.replace_text(text);
}

#[cfg(test)]
pub(crate) fn type_and_submit(state: &mut State, text: &str, tx: &mut Tx) {
    type_text(state, text);
    submit(state, tx);
}

/// Where a listed line is, anchored by the text the query matched on it.
fn line_target(snippet: &Snippet) -> LineTarget {
    let needle = snippet
        .ranges
        .first()
        .and_then(|range| snippet.text.get(range.clone()))
        .unwrap_or_default();
    LineTarget {
        line: snippet.line,
        needle: needle.to_owned(),
    }
}

/// Open the first listed match, landing on its first matching line.
fn open_first(state: &mut State, tx: &mut Tx) {
    let Some(hit) = state.search.hits().first() else {
        return;
    };
    let path = hit.path.as_str().to_owned();
    let target = hit.snippets.first().map(line_target);
    state.open_search_match(&path, target, tx);
}

/// Return on the field: open the match once this generation's answer is in.
fn submit(state: &mut State, tx: &mut Tx) {
    let panel = &mut state.search;
    if panel.edit.text.is_empty() {
        return;
    }
    if panel.edit.text != panel.watching {
        // Typed since the last poll: this is the query the answer must belong to.
        panel.watching.clone_from(&panel.edit.text);
        panel.invalidate();
    }
    if panel.is_current() {
        open_first(state, tx);
        return;
    }
    panel.rerun();
    state.search.submitted = state.active_tab().map(|tab| tab.id);
}

pub fn view(theme: &Theme, state: &State) -> El {
    let mut panel = col()
        .key("search")
        .role("search")
        .label("Search")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(field(theme, state));
    if let Some(error) = state.search.error() {
        panel = panel.child(
            row().w_full().px(12.0).pt(6.0).child(
                text(error)
                    .key("search-error")
                    .role("alert")
                    .font(theme.ui(400.0))
                    .color(theme.text_error)
                    .w_full()
                    .wrap(),
            ),
        );
    }
    if let Some(summary) = summary(state) {
        panel = panel.child(
            row().w_full().px(12.0).pt(4.0).pb(6.0).child(
                text(summary)
                    .key("search-summary")
                    .font(theme.section_header())
                    .color(theme.text_faint),
            ),
        );
    }
    panel.child(results(theme, state))
}

/// The magnifier, the query field and, on the right, Match case and the clear button.
fn field(theme: &Theme, state: &State) -> El {
    let mut box_row = row()
        .key("search-field")
        .w_full()
        .h(theme::SEARCH_FIELD_HEIGHT + 2.0)
        .pl(9.0)
        .pr(4.0)
        .gap(6.0)
        .items_center()
        .fill(theme.input_bg)
        .radius(theme::CONTROL_RADIUS)
        .border(1.0, theme.border)
        .hover_border(theme.text_faint)
        .no_focus_ring()
        .child(icon(&icons::SEARCH, 14.0).color(theme.text_faint))
        .child(
            text_input(&state.search.edit, theme.ui(400.0))
                .key("search-input")
                .role("searchbox")
                .label(localized("Search vault", "Buscar en la bóveda"))
                .on_focus_change(|state: &mut State, focused, _| {
                    if !focused {
                        state.search.submitted = None;
                    }
                })
                .placeholder(localized("Search...", "Buscar..."), theme.text_faint)
                .single_line()
                .h_full()
                .align_y(Align::Center)
                .color(theme.text_normal)
                .caret(theme.accent, theme.accent.alpha(0.2))
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|state: &mut State| &mut state.search.edit)
                .on_submit(|state: &mut State, tx: &mut Tx| submit(state, tx))
                .on_key_preview(|state: &mut State, event: &KeyEvent, tx: &mut Tx| {
                    if event.key == Key::Escape && event.mods == Mods::default() {
                        return escape(state, tx);
                    }
                    false
                }),
        )
        .child(match_case(theme, state));
    if !state.search.edit.text.is_empty() {
        box_row = box_row.child(
            el().key("search-clear")
                .role("button")
                .label(localized("Clear search", "Borrar búsqueda"))
                .focusable(true)
                .press_on_return()
                .hover_group_pointer()
                .size(theme::SEARCH_OPTION_SIZE, theme::SEARCH_OPTION_SIZE)
                .radius(theme::CONTROL_RADIUS)
                .center()
                .hover_fill(theme.item_hover)
                .press_fill(theme.item_active)
                .press_scale(0.92)
                .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
                .on_press_tx(|state: &mut State, tx: &mut Tx| {
                    state.search.clear();
                    tx.focus("search-input", true);
                })
                .child(
                    icon(&icons::CLOSE, 13.0)
                        .color(theme.text_faint)
                        .group_color(theme.text_normal),
                ),
        );
    }
    row().w_full().px(8.0).pt(6.0).pb(6.0).child(box_row)
}

/// Match case, drawn as Obsidian's `Aa` toggle inside the search box.
fn match_case(theme: &Theme, state: &State) -> El {
    let active = state.search.match_case;
    el().key("search-match-case")
        .role("switch")
        .label(localized("Match case", "Distinguir mayúsculas"))
        .checked(active)
        .focusable(true)
        .focus_selected(active)
        .size(theme::SEARCH_OPTION_SIZE, theme::SEARCH_OPTION_SIZE)
        .radius(theme::CONTROL_RADIUS)
        .center()
        .fill(if active {
            theme.accent_soft
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if active {
                theme.accent.alpha(0.35)
            } else {
                Color::TRANSPARENT
            },
        )
        .hover_fill(if active {
            theme.accent.alpha(if theme.dark { 0.22 } else { 0.15 })
        } else {
            theme.item_hover
        })
        .press_scale(0.94)
        .press_motion(crate::motion::PRESS_DOWN, crate::motion::PRESS_UP)
        .on_press(|state: &mut State| {
            state.search.match_case = !state.search.match_case;
            state.search.invalidate();
            state.search.rerun();
        })
        .child(text("Aa").font(theme.ui_at(11.5, 500.0)).color(if active {
            theme.accent
        } else {
            theme.text_faint
        }))
}

/// The result count line. Absent until a query runs, since an untouched pane shows only its box.
fn summary(state: &State) -> Option<String> {
    if state.search.error().is_some() || state.search.query.is_empty() {
        return None;
    }
    let count = state.search.results.len();
    if count == 0 {
        return Some(localized("No results", "Sin resultados").to_owned());
    }
    let mark = if state.search.truncated() { "+" } else { "" };
    let noun = if count == 1 {
        localized("result", "resultado")
    } else {
        localized("results", "resultados")
    };
    Some(format!("{count}{mark} {noun}"))
}

/// The matches, one collapsible group per file with its matching lines under it.
fn results(theme: &Theme, state: &State) -> El {
    let mut list = col()
        .key("search-results")
        .role("tree")
        .label("Search results")
        .focus_group()
        .w_full();
    for hit in state.search.hits() {
        list = list.child(file_row(theme, state, hit));
        if state.search.collapsed.contains(hit.path.as_str()) {
            continue;
        }
        for snippet in &hit.snippets {
            list = list.child(line_row(theme, hit.path.as_str(), snippet));
        }
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .px(4.0)
        .pb(8.0)
        .scroll(ScrollSpec::default())
        .child(list)
}

fn file_row(theme: &Theme, state: &State, hit: &SearchHit) -> El {
    let path = hit.path.as_str();
    let expandable = !hit.snippets.is_empty();
    let expanded = expandable && !state.search.collapsed.contains(path);
    let first_line = hit.snippets.first().map(|snippet| snippet.line);
    let mut header = row()
        .key(format!("search-file:{path}"))
        .role("treeitem")
        .label(hit.title.clone())
        .level(1)
        .focusable(true)
        .w_full()
        .h(theme.tree_row_height() + 2.0)
        .px(4.0)
        .gap(4.0)
        .radius(theme::TREE_ROW_RADIUS)
        .items_center()
        .hover_fill(theme.item_hover);
    if expandable {
        let toggle = path.to_owned();
        let keyed = path.to_owned();
        header = header
            .expanded(expanded)
            .on_press(move |state: &mut State| state.search.toggle(&toggle))
            .on_key(move |state: &mut State, event: &KeyEvent, tx: &mut Tx| {
                if event.mods != Mods::default() {
                    return false;
                }
                match event.key {
                    Key::Left if expanded => {
                        state.search.set_open(&keyed, false);
                        true
                    }
                    Key::Right if !expanded => {
                        state.search.set_open(&keyed, true);
                        true
                    }
                    Key::Right => match first_line {
                        Some(line) => {
                            tx.focus(format!("search-line:{keyed}#{line}"), true);
                            true
                        }
                        None => false,
                    },
                    _ => false,
                }
            })
            .child(
                icon(
                    if expanded {
                        &icons::CHEVRON_DOWN
                    } else {
                        &icons::CHEVRON_RIGHT
                    },
                    theme::TREE_ICON,
                )
                .color(theme.text_faint),
            );
    } else {
        let target = path.to_owned();
        header = header
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.open_search_match(&target, None, tx);
            })
            .child(el().w(theme::TREE_ICON).h(theme::TREE_ICON));
    }
    header = header.child(
        text(hit.title.clone())
            .font(theme.ui(500.0))
            .color(theme.text_normal)
            .grow(1.0)
            .truncate()
            .help_when_truncated(path.to_owned()),
    );
    if expandable {
        header = header.child(widgets::count_pill(theme, hit.snippets.len()).mr(2.0));
    }
    header
}

fn line_row(theme: &Theme, path: &str, snippet: &Snippet) -> El {
    let target = path.to_owned();
    let keyed = path.to_owned();
    let line = snippet.line;
    let line_target = line_target(snippet);
    let (shown, ranges) = window(snippet);
    let marks = marks(theme, &shown, &ranges);
    row()
        .key(format!("search-line:{path}#{line}"))
        .role("treeitem")
        .label(shown.clone())
        .level(2)
        .focusable(true)
        .w_full()
        .pl(24.0)
        .pr(6.0)
        .py(4.0)
        .radius(theme::TREE_ROW_RADIUS)
        .hover_fill(theme.item_hover)
        .hover_group_pointer()
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            state.open_search_match(&target, Some(line_target.clone()), tx);
        })
        .on_key(move |_: &mut State, event: &KeyEvent, tx: &mut Tx| {
            if event.mods != Mods::default() || event.key != Key::Left {
                return false;
            }
            tx.focus(format!("search-file:{keyed}"), true);
            true
        })
        .child(
            rich(shown, marks)
                .font(theme.ui(400.0))
                .color(theme.text_muted)
                .group_color(theme.text_normal)
                .w_full(),
        )
        .child(
            el().absolute(10.0, 0.0)
                .w(1.0)
                .h_full()
                .fill(theme.border)
                .a11y_hidden(),
        )
}

/// A short window of a matching line around its first match, `…` where the line is cut. A long
/// paragraph would otherwise fill the pane; the ranges move with the text.
fn window(snippet: &Snippet) -> (String, Vec<Range<usize>>) {
    let text = snippet.text.as_str();
    if text.len() <= SNIPPET_BYTES {
        return (text.to_owned(), snippet.ranges.clone());
    }
    let first = snippet.ranges.first().cloned().unwrap_or(0..0);
    // Put the match a third of the way in, so what leads to it stays readable.
    let mut start = floor_boundary(text, first.start.saturating_sub(SNIPPET_BYTES / 3));
    let mut end = ceil_boundary(text, (start + SNIPPET_BYTES).min(text.len()));
    if end == text.len() {
        start = floor_boundary(text, end.saturating_sub(SNIPPET_BYTES));
    }
    start = word_start(text, start);
    end = word_end(text, end).max(start);

    let mut shown = String::with_capacity(end - start + 4);
    if start > 0 {
        shown.push('\u{2026}');
    }
    let lead = shown.len();
    shown.push_str(text.get(start..end).unwrap_or_default());
    if end < text.len() {
        shown.push('\u{2026}');
    }
    let ranges = snippet
        .ranges
        .iter()
        .filter_map(|range| {
            let from = range.start.max(start);
            let to = range.end.min(end);
            (from < to).then(|| lead + from - start..lead + to - start)
        })
        .collect();
    (shown, ranges)
}

/// The largest character boundary at or below `offset`, clamped to `text`.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The smallest character boundary at or above `offset`, clamped to `text`.
fn ceil_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

/// The next word start at or after `offset`, kept inside a short reach.
fn word_start(text: &str, offset: usize) -> usize {
    let start = floor_boundary(text, offset);
    if start == 0 || text[..start].ends_with(char::is_whitespace) {
        return start;
    }
    let reach = ceil_boundary(text, start + 24);
    match text[start..reach].find(char::is_whitespace) {
        Some(index) => {
            let rest = &text[start + index..reach];
            start + index + (rest.len() - rest.trim_start_matches(char::is_whitespace).len())
        }
        None => start,
    }
}

/// The previous word end at or before `offset`, kept inside a short reach.
fn word_end(text: &str, offset: usize) -> usize {
    let end = floor_boundary(text, offset);
    if end == text.len() || text[end..].starts_with(char::is_whitespace) {
        return end;
    }
    let reach = floor_boundary(text, end.saturating_sub(24));
    match text[reach..end].rfind(char::is_whitespace) {
        Some(index) => reach + index,
        None => end,
    }
}

/// The matched bytes of a snippet's line, behind the soft yellow search highlight.
fn marks(theme: &Theme, text: &str, ranges: &[Range<usize>]) -> Vec<Span> {
    let mut spans = Vec::with_capacity(ranges.len());
    let mut cursor = 0;
    for range in ranges {
        let Some(range) = inside(text, range) else {
            continue;
        };
        if range.start < cursor {
            continue;
        }
        cursor = range.end;
        spans.push(
            Span::new(range.start, range.end)
                .bg(theme.search_match, 1.0)
                .color(theme.text_normal),
        );
    }
    spans
}

/// `range` clamped to `text`'s bytes, or `None` when it is empty or splits a character.
fn inside(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let start = ceil_boundary(text, range.start);
    let end = floor_boundary(text, range.end.min(text.len()));
    (start < end).then_some(start..end)
}

/// The search pane's command: `Mod+Shift+F` opens the sidebar on the search view.
pub fn commands() -> Vec<crate::commands::Command> {
    vec![crate::commands::Command::new(
        core_config::commands::SEARCH,
        "Search in all files",
        |state, tx| {
            state.open_sidebar();
            state.sidebar_panel = crate::sidebar::Panel::Search;
            tx.focus("search-input", true);
        },
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_vault::VaultPath;

    fn snippet(text: &str, ranges: &[(usize, usize)]) -> Snippet {
        Snippet {
            line: 1,
            text: text.to_owned(),
            ranges: ranges.iter().map(|(start, end)| *start..*end).collect(),
        }
    }

    #[test]
    fn a_long_line_is_windowed_around_its_match_on_word_edges() {
        let line = "That peace is about to break. A recent model in the 7 to 12 billion \
            parameter range now runs on a two year old laptop with acceptable latency for the \
            exact tasks note apps have been outsourcing.";
        let at = line.find("laptop").expect("the fixture names the hardware");
        let long = snippet(line, &[(at, at + 6)]);
        let (shown, ranges) = window(&long);
        assert!(shown.len() < 120, "the window stays short: {shown:?}");
        assert!(shown.starts_with('\u{2026}') && shown.ends_with('\u{2026}'));
        assert_eq!(ranges.len(), 1);
        assert_eq!(&shown[ranges[0].clone()], "laptop");
        assert!(shown.contains("now runs on a two year old"), "{shown}");

        let short = snippet("Keep it short.", &[(9, 14)]);
        assert_eq!(window(&short).0, "Keep it short.");
        assert_eq!(window(&short).1.len(), 1);
        assert_eq!(window(&short).1[0], 9..14);
    }

    #[test]
    fn a_multibyte_line_clips_on_character_boundaries() {
        let line = format!("ab{}xlocal{}", "é".repeat(15), "é".repeat(35));
        let at = line.find("xlocal").expect("the query text is in the line") + 1;
        let hit = snippet(&line, &[(at, at + 5)]);
        let (shown, ranges) = window(&hit);
        assert!(shown.is_char_boundary(0) && shown.is_char_boundary(shown.len()));
        assert!(
            shown.is_char_boundary(ranges[0].start) && shown.is_char_boundary(ranges[0].end),
            "the mapped range splits a character: {ranges:?}"
        );
        assert_eq!(&shown[ranges[0].clone()], "local");
        assert!(shown.contains("xlocal"), "{shown}");

        // A boundary that lands inside a two-byte character must not panic either.
        let tight = snippet(&line, &[(3, 8)]);
        let (shown, _) = window(&tight);
        assert!(shown.is_char_boundary(shown.len()));
    }

    #[test]
    fn marks_cover_the_highlighted_bytes_and_skip_broken_ranges() {
        let theme = Theme::obsidian_dark();
        let text = "keep local here";
        let spans = marks(&theme, text, &[5..10, 0..0, 100..120, 9..12]);
        let covered: Vec<&str> = spans
            .iter()
            .map(|span| &text[span.start as usize..span.end as usize])
            .collect();
        assert_eq!(covered, ["local"]);
        assert_eq!(spans[0].bg, Some(theme.search_match));
        assert_eq!(spans[0].color, Some(theme.text_normal));
    }

    #[test]
    fn a_query_error_names_what_does_not_parse() {
        let mut index = Index::new();
        index.upsert(VaultPath::new("Note.md").unwrap(), "Body.\n");
        let error =
            run(&index, "\"open", SearchOptions::default()).expect_err("the quote never closes");
        assert!(error.to_string().contains("not closed"), "{error}");
    }
}
