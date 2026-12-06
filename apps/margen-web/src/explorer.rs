use std::{borrow::Cow, cell::RefCell, collections::BTreeSet, rc::Rc};

use core_index::{SearchHit, SearchSession};
use core_vault::{Node, VaultPath};
use rune::{
    Color, El, GrowthSpec, Key, Span, TextStyle, Tx, col, el, icon, memo, rich, row, text,
    text_input, tok::motion,
};

use crate::{
    WebAppState, icons,
    theme::{RADIUS, RADIUS_SM, TNUM, Theme, column, scroll},
};

const INDENT: f32 = 20.0;
/// Rows a column lays out one by one; anything longer is windowed, so a commit builds the rows
/// near the viewport instead of every row in the vault.
const WINDOW_MIN_ROWS: usize = 24;
const FILES_SCROLL: &str = "files-body";

pub(crate) struct FileRows {
    revision: u64,
    collapsed: BTreeSet<VaultPath>,
    rows: Rc<[FileRow]>,
    version: u64,
}

struct FileRow {
    path: VaultPath,
    depth: usize,
    is_dir: bool,
}

impl FileRow {
    /// The row's element key, built when a row mounts or a list rekeys rather than for every
    /// row of the vault on every rebuild.
    fn key(&self) -> String {
        format!(
            "{}:{}",
            if self.is_dir { "folder" } else { "file" },
            self.path
        )
    }

    fn same_as(&self, other: &Self) -> bool {
        self.depth == other.depth && self.is_dir == other.is_dir && self.path == other.path
    }
}

impl FileRows {
    fn get(s: &WebAppState) -> (Rc<[FileRow]>, u64) {
        let mut slot = s.file_rows.borrow_mut();
        if let Some(cache) = slot.as_ref()
            && cache.revision == s.vault.revision
            && cache.collapsed == s.collapsed
        {
            return (Rc::clone(&cache.rows), cache.version);
        }

        let mut rows = Vec::new();
        collect_rows(s, s.vault.tree.children(), 0, &mut rows);
        // A save or a pull that leaves the tree alone keeps the rows as they are: the list keeps
        // its keys, its mounted rows and the reader's scroll anchor instead of rekeying every
        // row for a title that did not move.
        let unchanged = slot.as_ref().is_some_and(|cache| {
            cache.rows.len() == rows.len()
                && cache
                    .rows
                    .iter()
                    .zip(&rows)
                    .all(|(old, new)| old.same_as(new))
        });
        let (rows, version) = match slot.as_ref() {
            Some(cache) if unchanged => (Rc::clone(&cache.rows), cache.version),
            Some(cache) => (Rc::from(rows), cache.version.wrapping_add(1)),
            None => (Rc::from(rows), 0),
        };
        *slot = Some(Self {
            revision: s.vault.revision,
            collapsed: s.collapsed.clone(),
            rows: Rc::clone(&rows),
            version,
        });
        (rows, version)
    }
}

fn collect_rows(s: &WebAppState, nodes: &[Node], depth: usize, rows: &mut Vec<FileRow>) {
    for node in nodes {
        let path = &node.path;
        if path.as_str().starts_with('.') || (!node.is_dir && s.vault.note(path).is_none()) {
            continue;
        }
        rows.push(FileRow {
            path: path.clone(),
            depth,
            is_dir: node.is_dir,
        });
        if node.is_dir && !s.collapsed.contains(path) {
            collect_rows(s, &node.children, depth + 1, rows);
        }
    }
}

pub(crate) fn files(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let (rows, version) = FileRows::get(s);
    let no_notes = s.vault.index.is_empty();
    // The list is rebuilt only when something it shows changes. Commits that leave it alone (a
    // sync status, focus, a draft being typed in the note pane) reuse the built subtree instead
    // of rebuilding its rows and reshaping their text.
    let key = (
        version,
        s.vault.revision,
        no_notes,
        narrow,
        t.light,
        s.spanish,
        s.draft.is_some(),
        s.note.as_ref().map_or("", VaultPath::as_str),
    );
    let body = memo("files-rows", key, || {
        let mut body = col()
            .w_full()
            .px(if narrow { 12.0 } else { 8.0 })
            .py(if narrow { 12.0 } else { 4.0 });
        if no_notes {
            body = body.child(empty(
                t,
                &icons::FOLDER,
                s.t("No notes yet", "Aún no hay notas"),
            ));
        }
        body.child(file_list(s, t, &rows, version, narrow))
    });
    let out = scroll(FILES_SCROLL).child(body);
    if narrow {
        column(true)
            .px(0.0)
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .child(out)
    } else {
        out
    }
}

fn file_list(s: &WebAppState, t: Theme, rows: &Rc<[FileRow]>, version: u64, narrow: bool) -> El {
    let height = if narrow { 44.0 } else { 32.0 };
    let list = if rows.len() > WINDOW_MIN_ROWS {
        let keys = Rc::clone(rows);
        let rows = Rc::clone(rows);
        col()
            .key("file-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                rows.len(),
                height + 1.0,
                move |_: &WebAppState, i| Cow::Owned(keys[i].key()),
                move |s: &WebAppState, i| file_row(s, t, &rows, i, height),
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.25, 0.2)
    } else {
        rows.iter().enumerate().fold(col().w_full(), |out, (i, _)| {
            out.child(file_row(s, t, rows, i, height))
        })
    };
    list.on_key(navigate_files)
}

fn file_row(s: &WebAppState, t: Theme, rows: &[FileRow], i: usize, height: f32) -> El {
    let file = &rows[i];
    let path = &file.path;
    let selected = !file.is_dir && s.note.as_ref() == Some(path);
    let mut item = row()
        .key(file.key())
        .role("button")
        .focusable(file.is_dir || s.draft.is_none() || selected)
        .press_on_return()
        .position_in_set(i + 1, rows.len())
        .focus_selected(selected)
        .h(height + 1.0)
        .w_full()
        .pl(8.0 + INDENT * file.depth as f32)
        .pr(8.0)
        .center_y()
        .radius(RADIUS_SM)
        .fill(if selected {
            t.item_active
        } else {
            Color::TRANSPARENT
        });
    for depth in 0..file.depth {
        item = item.child(
            el().w(1.0)
                .h(height + 1.0)
                .fill(t.line)
                .absolute(15.0 + INDENT * depth as f32, 0.0),
        );
    }
    if file.is_dir {
        let folded = s.collapsed.contains(path);
        let toggled = path.clone();
        t.tactile(
            item.label(path.file_name())
                .expanded(!folded)
                .gap(6.0)
                .child(
                    icon(
                        if folded {
                            &icons::CHEVRON_RIGHT
                        } else {
                            &icons::CHEVRON_DOWN
                        },
                        14.0,
                    )
                    .color(t.faint),
                )
                .child(
                    icon(
                        if folded {
                            &icons::FOLDER
                        } else {
                            &icons::FOLDER_OPEN
                        },
                        16.0,
                    )
                    .color(t.muted),
                )
                .child(
                    text(path.file_name().to_owned())
                        .font(TextStyle::new(14.0, 600.0))
                        .color(t.ink)
                        .w(0.0)
                        .grow(1.0)
                        .truncate()
                        .help_when_truncated(path.as_str().to_owned()),
                )
                .on_press(move |s: &mut WebAppState| {
                    if !s.collapsed.remove(&toggled) {
                        s.collapsed.insert(toggled.clone());
                    }
                })
                // Rows answer at the touch and stop: a released press must not keep the canvas
                // drawing for the length of the default spring on every tap.
                .press_motion(motion::INSTANT, motion::INSTANT),
        )
    } else {
        let title = note_title(s, path).to_owned();
        let path = path.clone();
        t.enabled(
            t.tactile(
                item.label(title.clone())
                    .gap(9.0)
                    .hover_group_pointer()
                    .child(icon(&icons::FILE, 15.0).color(if selected {
                        t.nav_active_ink
                    } else {
                        t.faint
                    }))
                    .child(
                        text(title)
                            .font(TextStyle::new(14.0, if selected { 600.0 } else { 400.0 }))
                            .w(0.0)
                            .grow(1.0)
                            .truncate()
                            .help_when_truncated(path.as_str().to_owned())
                            .color(if selected {
                                t.nav_active_ink
                            } else {
                                t.muted
                            })
                            .group_color(if selected {
                                t.nav_active_ink
                            } else {
                                t.nav_hover_ink
                            }),
                    ),
            )
            .on_press_tx(move |s: &mut WebAppState, tx| s.open(path.clone(), tx))
            .press_motion(motion::INSTANT, motion::INSTANT),
            s.draft.is_none() || selected,
        )
    }
}

fn navigate_files(s: &mut WebAppState, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if event.mods.alt
        || event.mods.ctrl
        || event.mods.cmd
        || event.mods.logo
        || !matches!(event.key, Key::Up | Key::Down | Key::Home | Key::End)
    {
        return false;
    }
    let (rows, _) = FileRows::get(s);
    let Some(i) = tx
        .focused()
        .and_then(|key| rows.iter().position(|row| row.key() == key))
    else {
        return false;
    };
    let available =
        |row: &&FileRow| row.is_dir || s.draft.is_none() || s.note.as_ref() == Some(&row.path);
    let target = match event.key {
        Key::Up => rows[..i].iter().rev().find(available),
        Key::Down => rows[i + 1..].iter().find(available),
        Key::Home => rows.iter().find(available),
        Key::End => rows.iter().rev().find(available),
        _ => unreachable!(),
    };
    if let Some(target) = target {
        let key = target.key();
        tx.instant();
        tx.scroll_into_view_in(FILES_SCROLL, key.clone());
        tx.focus_when_shown(key, true);
    }
    true
}

pub(crate) fn note_title<'a>(s: &'a WebAppState, path: &'a VaultPath) -> &'a str {
    s.vault.index.note(path).map_or_else(
        || {
            path.file_name()
                .strip_suffix(".md")
                .unwrap_or(path.file_name())
        },
        |note| note.title.as_str(),
    )
}

fn empty(t: Theme, glyph: &'static rune::Icon, label: &str) -> El {
    col()
        .w_full()
        .items_center()
        .gap(12.0)
        .py(48.0)
        .child(
            el().size(44.0, 44.0)
                .center()
                .radius(RADIUS)
                .fill(t.surface)
                .border(1.0, t.line)
                .child(icon(glyph, 20.0).color(t.faint)),
        )
        .child(
            text(label.to_owned())
                .font(TextStyle::new(14.0, 500.0))
                .color(t.muted)
                .role("status"),
        )
}

/// Hits a search pane shows at once.
const SEARCH_LIMIT: usize = 60;
/// The pause before a settled query is searched on web: at least the short value, and long
/// enough to cover the typist's rhythm while it stays under the cap.
#[cfg(any(target_arch = "wasm32", test))]
const SEARCH_PAUSE: (f64, f64) = (0.12, 0.32);
/// A gap longer than this is a new thought, not a rhythm to match.
const SEARCH_RHYTHM: f64 = 0.5;

/// The wait after an edit before the query is worth searching, in seconds.
///
/// A typist's next key is due about as far away as the previous one was, so the wait covers the
/// last interval plus a margin: a whole word lands in one search while typing, and a single key
/// still answers after the shortest pause. Gaps past [`SEARCH_RHYTHM`] start over.
#[cfg(any(target_arch = "wasm32", test))]
fn search_pause(interval: Option<f64>) -> f64 {
    match interval {
        Some(seconds) if seconds < SEARCH_RHYTHM => {
            (seconds + 0.04).clamp(SEARCH_PAUSE.0, SEARCH_PAUSE.1)
        }
        _ => SEARCH_PAUSE.0,
    }
}

/// The list the pane is showing, for the query that produced it.
struct SearchResults {
    query: String,
    /// Index revision and note count, so a rebuild of the vault never shows old hits.
    revision: u64,
    notes: usize,
    hits: Rc<[SearchHit]>,
    failed: bool,
    /// Changes only when the rows would render differently, so a query that keeps the same top
    /// hits does not rebuild them.
    rows: u64,
    /// The empty prompt, which depends on the query being empty and not on its hits.
    prompt: bool,
}

#[derive(Default)]
struct SearchView {
    results: Option<Rc<SearchResults>>,
    /// Last rows version handed out; a new result with the same rows keeps it.
    rows: u64,
    /// The text typed but not searched yet, so the pane keeps the previous rows.
    pending: Option<String>,
    /// Bumped per edit, so a timer from an earlier key cannot settle a newer query.
    generation: u64,
    /// When the last edit was typed, on the runtime clock, to match a typist's rhythm.
    last_edit: Option<f64>,
    session: SearchSession,
}

thread_local! {
    /// One vault is open per page, so the search cache lives with the window state on this thread.
    static SEARCH_VIEW: RefCell<SearchView> = RefCell::new(SearchView::default());
}

/// The rows the pane should show for `s`, running the search when the query has settled.
///
/// On web a pending query keeps the previous rows while the debounce runs; the timer clears
/// `pending` and asks for the frame that searches. On native there is no pause: the view runs the
/// search on the first frame after an edit.
fn shown_results(s: &WebAppState) -> Rc<SearchResults> {
    let revision = s.vault.index.revision();
    let notes = s.vault.index.len();
    let text = s.query.text.as_str();
    SEARCH_VIEW.with_borrow_mut(|view| {
        if let Some(current) = &view.results
            && current.revision == revision
            && current.notes == notes
            && current.query == text
        {
            return Rc::clone(current);
        }
        if view.pending.as_deref() == Some(text)
            && let Some(last) = &view.results
        {
            return Rc::clone(last);
        }
        let (hits, failed) = match view.session.search(&s.vault.index, text, SEARCH_LIMIT) {
            Ok(hits) => (Rc::from(hits), false),
            Err(_) => (Rc::from(Vec::new()), true),
        };
        let prompt = text.trim().is_empty();
        let same_rows = view.results.as_ref().is_some_and(|previous| {
            previous.failed == failed && previous.prompt == prompt && previous.hits == hits
        });
        if !same_rows {
            view.rows = view.rows.wrapping_add(1);
        }
        let results = Rc::new(SearchResults {
            query: text.to_owned(),
            revision,
            notes,
            hits,
            failed,
            rows: view.rows,
            prompt,
        });
        view.results = Some(Rc::clone(&results));
        results
    })
}

/// Start (or restart) the pause before the query is searched.
fn arm_search(s: &mut WebAppState, tx: &mut Tx) {
    let revision = s.vault.index.revision();
    let notes = s.vault.index.len();
    let text = s.query.text.clone();
    let searched = SEARCH_VIEW.with_borrow(|view| {
        view.results.as_ref().is_some_and(|results| {
            results.revision == revision && results.notes == notes && results.query == text
        })
    });
    if searched {
        return;
    }
    let now = tx.clock();
    let rhythm = SEARCH_VIEW.with_borrow_mut(|view| {
        let interval = view
            .last_edit
            .map(|last| (now - last).clamp(0.0, SEARCH_RHYTHM * 2.0));
        view.last_edit = Some(now);
        view.pending = Some(text);
        view.generation = view.generation.wrapping_add(1);
        (view.generation, interval)
    });
    #[cfg(target_arch = "wasm32")]
    {
        let (generation, interval) = rhythm;
        let pause = search_pause(interval);
        let Some(handle) = s.handle.clone() else {
            return;
        };
        let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
            handle.update(move |_: &mut WebAppState, tx| settle_search(generation, tx));
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                wasm_bindgen::JsCast::unchecked_ref(&callback),
                (pause * 1000.0).round() as i32,
            );
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A native scan answers in a couple of milliseconds, so the view searches right away.
        settle_search(rhythm.0, tx);
    }
}

/// The pause ended: the next frame searches the query typed since.
fn settle_search(generation: u64, tx: &mut Tx) {
    let current = SEARCH_VIEW.with_borrow(|view| view.generation == generation);
    if !current {
        return;
    }
    SEARCH_VIEW.with_borrow_mut(|view| view.pending = None);
    tx.instant();
}

pub(crate) fn search(s: &WebAppState, t: Theme, narrow: bool) -> El {
    // The input row is rebuilt every frame so typing shows immediately; the result rows are
    // memoized by the query they were computed for, which only changes once a pause settles.
    // A search scans every note and shapes up to 60 rows, so paying for it on each key is what
    // made the box feel heavy on a phone.
    search_pane(s, t, narrow)
}

fn search_pane(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let title = s.t("Search", "Buscar");
    let results = shown_results(s);
    let count = (!results.query.trim().is_empty() && !results.failed).then_some(results.hits.len());
    let mut input_row = t.field_frame(
        Some(&icons::SEARCH),
        text_input(&s.query, TextStyle::new(15.0, 400.0))
            .key("search")
            .label(title)
            .single_line()
            .h(44.0)
            .padding(10.0)
            .placeholder(s.t("Search notes", "Buscar notas"), t.faint)
            .color(t.ink)
            .caret(t.accent, t.accent_soft)
            .no_focus_ring()
            .on_edit(|s: &mut WebAppState| &mut s.query)
            .on_input_change(|s: &mut WebAppState, tx| {
                arm_search(s, tx);
                tx.scroll_to_instant("search-results", 0.0, 0.0);
            }),
        44.0,
    );
    if !s.query.text.is_empty() {
        input_row = input_row.child(
            t.tactile(
                el().key("search-clear")
                    .role("button")
                    .label(s.t("Clear search", "Borrar búsqueda"))
                    .size(34.0, 34.0)
                    .center()
                    .radius(RADIUS_SM)
                    .child(icon(&icons::CLOSE, 15.0).color(t.muted))
                    .on_press_tx(|s: &mut WebAppState, tx| {
                        s.query = rune::TextEdit::default();
                        tx.focus("search", false);
                    }),
            ),
        );
    }
    let mut head = col().w_full().gap(10.0).pb(6.0).child(input_row);
    if let Some(count) = count {
        let label = match (count, s.spanish) {
            (1, false) => "1 match".to_owned(),
            (1, true) => "1 resultado".to_owned(),
            (n, false) => format!("{n} matches"),
            (n, true) => format!("{n} resultados"),
        };
        head = head.child(
            text(label)
                .font(TextStyle::new(12.0, 500.0).features(TNUM))
                .color(t.faint)
                .px(4.0)
                .role("status"),
        );
    }
    // The rows only change when the settled query produces different hits, or when the theme or
    // the note state changes, so a keystroke that keeps the same top hits reuses the built
    // subtree instead of reshaping it.
    let rows_key = (
        results.rows,
        t.light,
        s.spanish,
        s.draft.is_some(),
        s.note.as_ref().map_or("", VaultPath::as_str),
    );
    let rows = memo("search-result-rows", rows_key, || {
        result_rows(s, t, &results)
    });
    let pane = col()
        .key("search-pane")
        .role("search")
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(head)
        .child(scroll("search-results").child(rows));
    if narrow {
        column(true)
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .pt(16.0)
            .child(pane.w_full())
    } else {
        pane.w_full().px(12.0)
    }
}

fn result_rows(s: &WebAppState, t: Theme, results: &SearchResults) -> El {
    let mut out = col().w_full().pb(16.0);
    if results.failed {
        return out.child(
            t.caption(s.t("Invalid search query", "Búsqueda no válida"))
                .py(16.0)
                .role("alert"),
        );
    }
    if results.hits.is_empty() {
        return out.child(empty(
            t,
            &icons::SEARCH,
            if results.prompt {
                s.t("Search titles and text", "Busca títulos y texto")
            } else {
                s.t("No results", "No hay resultados")
            },
        ));
    }
    for hit in results.hits.iter() {
        let (snippet, ranges) = hit.snippets.first().map_or_else(Default::default, |line| {
            (line.text.clone(), line.ranges.clone())
        });
        out = out.child(note_result(
            s,
            t,
            format!("result:{}", hit.path),
            hit.path.clone(),
            Some(hit.title.clone()),
            snippet,
            ranges,
        ));
    }
    out
}

/// A note row with its folder and a line of context; `ranges` in `detail` are emphasised.
pub(crate) fn note_result(
    s: &WebAppState,
    t: Theme,
    key: String,
    path: VaultPath,
    title: Option<String>,
    detail: String,
    ranges: Vec<std::ops::Range<usize>>,
) -> El {
    let title = title.unwrap_or_else(|| note_title(s, &path).to_owned());
    let folder = path
        .as_str()
        .rsplit_once('/')
        .map(|(folder, _)| folder.replace('/', " / "));
    let (detail, ranges) = clean_snippet(&detail, ranges);
    let spans = ranges
        .into_iter()
        .map(|range| Span::new(range.start, range.end).color(t.ink).weight(600.0))
        .collect();
    let mut heading = row().w_full().gap(8.0).center_y().child(
        text(title.clone())
            .font(TextStyle::new(14.0, 600.0))
            .color(t.ink)
            .truncate()
            .help_when_truncated(title.clone())
            .shrink(),
    );
    if let Some(folder) = folder {
        heading = heading.child(
            text(folder)
                .font(TextStyle::new(12.0, 400.0))
                .color(t.faint)
                .truncate()
                .shrink(),
        );
    }
    let mut body = col().w(0.0).grow(1.0).gap(4.0).child(heading);
    if !detail.is_empty() {
        body = body.child(
            rich(detail, spans)
                .font(TextStyle::new(13.0, 400.0).lh(19.0))
                .color(t.muted)
                .w_full()
                .wrap()
                .max_lines(2),
        );
    }
    let open = path.clone();
    t.enabled(
        t.tactile(
            row()
                .key(key)
                .role("button")
                .label(title)
                .w_full()
                .min_h(52.0)
                .px(10.0)
                .py(10.0)
                .gap(12.0)
                .items_start()
                .radius(RADIUS)
                .press_scale(0.99)
                .child(icon(&icons::FILE, 16.0).color(t.faint).mt(2.0))
                .child(body),
        )
        .on_press_tx(move |s: &mut WebAppState, tx| s.open(open.clone(), tx)),
        s.draft.is_none() || s.note.as_ref() == Some(&path),
    )
}

/// Shows `[[Target|Alias]]` wikilinks in a context line as their visible names, keeping the
/// highlighted ranges on the same words.
pub(crate) fn clean_snippet(
    source: &str,
    ranges: Vec<std::ops::Range<usize>>,
) -> (String, Vec<std::ops::Range<usize>>) {
    let mut out = String::with_capacity(source.len());
    // Maps each source byte offset to its offset in `out`.
    let mut map = vec![0usize; source.len() + 1];
    let mut i = 0;
    while i < source.len() {
        let rest = &source[i..];
        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(close) = inner.find("]]")
        {
            let link = &inner[..close];
            let bar_base = link.find('|').map_or(0, |bar| bar + 1);
            let after_bar = &link[bar_base..];
            let (base, shown) = match after_bar.rsplit_once('#') {
                Some(("", heading)) => (bar_base + 1, heading),
                Some((target, _)) => (bar_base, target),
                None => (bar_base, after_bar),
            };
            let (seg_offset, shown) = match shown.rsplit_once('/') {
                Some((prefix, tail)) => (base + prefix.len() + 1, tail),
                None => (base, shown),
            };
            let vis_start = i + 2 + seg_offset;
            let vis_end = vis_start + shown.len();
            let end = i + 2 + close + 2;
            for offset in &mut map[i..vis_start] {
                *offset = out.len();
            }
            for (k, offset) in map[vis_start..vis_end].iter_mut().enumerate() {
                *offset = out.len() + k;
            }
            out.push_str(shown);
            for offset in &mut map[vis_end..end] {
                *offset = out.len();
            }
            i = end;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty rest");
        for offset in &mut map[i..i + ch.len_utf8()] {
            *offset = out.len();
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    map[source.len()] = out.len();
    let ranges = ranges
        .into_iter()
        .filter(|range| range.end <= source.len())
        .map(|range| map[range.start]..map[range.end].max(map[range.start]))
        .filter(|range| !range.is_empty())
        .collect();
    (out, ranges)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::collections::BTreeMap;

    use core_index::Index;
    use core_vault::{Entry, VaultTree};
    use rune::{Env, Runtime};

    use super::*;
    use crate::engine::Vault;
    use crate::state::Pane;

    /// A connected vault of `folders` folders with `per_folder` notes each.
    fn state(folders: usize, per_folder: usize) -> WebAppState {
        let mut entries = Vec::new();
        let mut files = BTreeMap::new();
        let mut sources = Vec::new();
        for folder in 0..folders {
            let dir = format!("Folder {folder:02}");
            entries.push(Entry::directory(VaultPath::new(&dir).unwrap(), None));
            for note in 0..per_folder {
                let path = VaultPath::new(&format!("{dir}/Note {note:04}.md")).unwrap();
                let source = format!("# Note {folder}{note:02}\n\nBody.\n");
                entries.push(Entry::file(path.clone(), source.len() as u64, None));
                files.insert(path.as_str().to_owned(), source.clone().into_bytes());
                sources.push((path, source));
            }
        }
        let mut state = WebAppState {
            connected: true,
            pane: Pane::Files,
            ..WebAppState::default()
        };
        state.vault = Vault {
            files: files.into(),
            tree: VaultTree::build(&entries).into(),
            index: Index::from_sources(sources).into(),
            revision: 1,
            ..Vault::default()
        };
        state
    }

    fn keys(state: WebAppState) -> Vec<String> {
        let mut rt = Runtime::new(state, crate::app_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt.elements()
            .iter()
            .filter_map(|element| element.key.clone())
            .collect()
    }

    #[test]
    fn a_save_that_leaves_the_tree_alone_keeps_the_rows_and_their_version() {
        let mut state = state(3, 12);
        let (rows, version) = FileRows::get(&state);
        state.vault.revision += 1;
        let (again, again_version) = FileRows::get(&state);
        assert_eq!(version, again_version);
        assert_eq!(rows.len(), again.len());
        assert!(
            Rc::ptr_eq(&rows, &again),
            "rows rebuilt for a revision change"
        );
    }

    #[test]
    fn collapsing_a_folder_renumbers_the_rows() {
        let mut state = state(3, 12);
        let (rows, version) = FileRows::get(&state);
        state.collapsed.insert(VaultPath::new("Folder 01").unwrap());
        let (folded, folded_version) = FileRows::get(&state);
        assert_ne!(version, folded_version);
        assert_eq!(rows.len() - folded.len(), 12, "the folder's notes");
        assert!(
            !folded
                .iter()
                .any(|row| row.path.as_str().starts_with("Folder 01/"))
        );
    }

    #[test]
    fn a_pending_query_keeps_the_rows_of_the_settled_one() {
        let mut state = state(2, 4);
        state.pane = Pane::Search;
        state.query = rune::TextEdit::new("Note 00");
        let settled = state.vault.index.search("Note 00", 60).unwrap().len();
        let mut rt = Runtime::new(state, crate::app_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.on_key = Some(crate::key);
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(
            has_text(&rt, &format!("{settled} matches")),
            "the settled query searched"
        );

        // What a web keystroke does: the text moves on while the pause keeps the old rows.
        rt.update(|s, _| {
            s.query = rune::TextEdit::new("zzzz");
            SEARCH_VIEW.with_borrow_mut(|view| {
                view.pending = Some("zzzz".to_owned());
                view.generation = view.generation.wrapping_add(1);
            });
        });
        rt.frame(1.0 / 60.0);
        assert!(
            has_text(&rt, &format!("{settled} matches")),
            "rows follow the settled query"
        );
        assert!(
            !has_text(&rt, "No results"),
            "the pending text was searched"
        );

        // The pause ends: the next frame searches what was typed.
        let generation = SEARCH_VIEW.with_borrow(|view| view.generation);
        rt.update(|_, tx| settle_search(generation, tx));
        rt.frame(1.0 / 60.0);
        assert!(has_text(&rt, "0 matches"), "the pending query settled");
        assert!(has_text(&rt, "No results"));
    }

    #[test]
    fn the_pause_follows_the_typing_rhythm() {
        assert_eq!(search_pause(None), 0.12, "a first key answers fast");
        assert_eq!(search_pause(Some(0.05)), 0.12);
        assert!(
            (search_pause(Some(0.22)) - 0.26).abs() < 1e-9,
            "a slow rhythm waits past the next key"
        );
        assert_eq!(search_pause(Some(0.45)), 0.32, "the wait is capped");
        assert_eq!(search_pause(Some(0.8)), 0.12, "a new thought starts over");
    }

    #[test]
    fn a_settled_query_with_the_same_hits_keeps_the_rows_version() {
        let mut state = state(1, 3);
        state.pane = Pane::Search;
        state.query = rune::TextEdit::new("Note");
        let mut rt = Runtime::new(state, crate::app_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let rows =
            SEARCH_VIEW.with_borrow(|view| view.results.as_ref().map(|results| results.rows));
        assert!(rows.is_some());

        // A trailing space parses to the same terms, so the hits are identical and the rows
        // must not be rebuilt for them.
        rt.update(|s, _| {
            s.query = rune::TextEdit::new("Note ");
            SEARCH_VIEW.with_borrow_mut(|view| {
                view.pending = Some("Note ".to_owned());
                view.generation = view.generation.wrapping_add(1);
            });
        });
        rt.frame(1.0 / 60.0);
        let generation = SEARCH_VIEW.with_borrow(|view| view.generation);
        rt.update(|_, tx| settle_search(generation, tx));
        rt.frame(1.0 / 60.0);
        assert_eq!(
            SEARCH_VIEW.with_borrow(|view| view.results.as_ref().map(|results| results.rows)),
            rows,
            "the same hits rebuilt the rows"
        );
        assert!(has_text(&rt, "3 matches"));
    }

    #[test]
    fn an_invalid_query_shows_the_error_without_a_count() {
        let mut state = state(1, 3);
        state.pane = Pane::Search;
        state.query = rune::TextEdit::new("\"open");
        let mut rt = Runtime::new(state, crate::app_view, (390.0, 844.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(has_text(&rt, "Invalid search query"));
        assert!(!has_text(&rt, "matches"));
    }

    fn has_text(rt: &Runtime<WebAppState>, expected: &str) -> bool {
        rt.elements().iter().any(|element| {
            element
                .text
                .as_deref()
                .is_some_and(|text| text.contains(expected))
        })
    }

    #[test]
    fn a_list_longer_than_the_viewport_builds_only_rows_near_it() {
        let keys = keys(state(4, 24));
        assert!(keys.iter().any(|key| key == "folder:Folder 00"));
        assert!(keys.iter().any(|key| key == "file:Folder 00/Note 0000.md"));
        assert!(
            !keys.iter().any(|key| key == "file:Folder 03/Note 0023.md"),
            "a row far outside the viewport was built"
        );
    }

    #[test]
    fn a_short_list_builds_every_row() {
        let keys = keys(state(2, 4));
        for folder in 0..2 {
            assert!(
                keys.iter()
                    .any(|key| key == &format!("folder:Folder {folder:02}"))
            );
            for note in 0..4 {
                assert!(
                    keys.iter()
                        .any(|key| key == &format!("file:Folder {folder:02}/Note {note:04}.md")),
                    "missing Folder {folder:02}/Note {note:04}.md"
                );
            }
        }
    }
}
