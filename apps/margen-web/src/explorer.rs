use std::{borrow::Cow, collections::BTreeSet, rc::Rc};

use core_vault::{Node, VaultPath};
use rune::{
    Color, El, GrowthSpec, Key, Span, TextStyle, col, el, icon, rich, row, text, text_input,
};

use crate::{
    WebAppState, icons,
    theme::{RADIUS, RADIUS_SM, TNUM, Theme, column, scroll},
};

const INDENT: f32 = 20.0;
const WINDOW_MIN_ROWS: usize = 128;
const FILES_SCROLL: &str = "files-body";

pub(crate) struct FileRows {
    revision: u64,
    collapsed: BTreeSet<VaultPath>,
    rows: Rc<[FileRow]>,
    version: u64,
}

struct FileRow {
    path: VaultPath,
    key: String,
    depth: usize,
    is_dir: bool,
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
        let rows = Rc::from(rows);
        let version = slot.as_ref().map_or(0, |cache| cache.version + 1);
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
            key: format!("{}:{path}", if node.is_dir { "folder" } else { "file" }),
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
    let height = if narrow { 44.0 } else { 32.0 };
    let list = if rows.len() >= WINDOW_MIN_ROWS {
        let keys = Rc::clone(&rows);
        col()
            .key("file-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(
                rows.len(),
                height + 1.0,
                move |_: &WebAppState, i| Cow::Owned(keys[i].key.clone()),
                move |s: &WebAppState, i| file_row(s, Theme::new(s.light), &rows, i, height),
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.5, 0.25)
    } else {
        rows.iter().enumerate().fold(col().w_full(), |out, (i, _)| {
            out.child(file_row(s, t, &rows, i, height))
        })
    };

    let mut body = col()
        .w_full()
        .px(if narrow { 12.0 } else { 8.0 })
        .py(if narrow { 12.0 } else { 4.0 });
    if s.vault.index.is_empty() {
        body = body.child(empty(
            t,
            &icons::FOLDER,
            s.t("No notes yet", "Aún no hay notas"),
        ));
    }
    let out = scroll(FILES_SCROLL).child(body.child(list.on_key(navigate_files)));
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

fn file_row(s: &WebAppState, t: Theme, rows: &[FileRow], i: usize, height: f32) -> El {
    let file = &rows[i];
    let path = &file.path;
    let selected = !file.is_dir && s.note.as_ref() == Some(path);
    let mut item = row()
        .key(file.key.clone())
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
            t.accent_soft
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
                }),
        )
    } else {
        let title = note_title(s, path).to_owned();
        let path = path.clone();
        t.enabled(
            t.tactile(
                item.label(title.clone())
                    .gap(9.0)
                    .child(icon(&icons::FILE, 16.0).color(if selected {
                        t.accent
                    } else {
                        t.faint
                    }))
                    .child(
                        text(title)
                            .font(TextStyle::new(14.0, if selected { 600.0 } else { 450.0 }))
                            .w(0.0)
                            .grow(1.0)
                            .truncate()
                            .help_when_truncated(path.as_str().to_owned())
                            .color(if selected { t.accent } else { t.ink }),
                    ),
            )
            .on_press_tx(move |s: &mut WebAppState, tx| s.open(path.clone(), tx)),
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
        .and_then(|key| rows.iter().position(|row| row.key == key))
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
        tx.instant();
        tx.scroll_into_view_in(FILES_SCROLL, target.key.clone());
        tx.focus_when_shown(target.key.clone(), true);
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

pub(crate) fn search(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let title = s.t("Search", "Buscar");
    let mut results = col().w_full().pb(16.0);
    let query = s.query.text.trim();
    let mut count = None;
    if query.is_empty() {
        results = results.child(empty(
            t,
            &icons::SEARCH,
            s.t("Search titles and text", "Busca títulos y texto"),
        ));
    } else {
        match s.vault.index.search(&s.query.text, 60) {
            Ok(hits) if hits.is_empty() => {
                count = Some(0);
                results = results.child(empty(
                    t,
                    &icons::SEARCH,
                    s.t("No results", "No hay resultados"),
                ));
            }
            Ok(hits) => {
                count = Some(hits.len());
                for hit in hits {
                    let (snippet, ranges) = hit
                        .snippets
                        .into_iter()
                        .next()
                        .map_or_else(Default::default, |line| (line.text, line.ranges));
                    results = results.child(note_result(
                        s,
                        t,
                        format!("result:{}", hit.path),
                        hit.path,
                        Some(hit.title),
                        snippet,
                        ranges,
                    ));
                }
            }
            Err(_) => {
                results = results.child(
                    t.caption(s.t("Invalid search query", "Búsqueda no válida"))
                        .py(16.0)
                        .role("alert"),
                )
            }
        }
    }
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
            .on_input_change(|_: &mut WebAppState, tx| {
                tx.scroll_to_instant("search-results", 0.0, 0.0)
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
    let pane = col()
        .key("search-pane")
        .role("search")
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(head)
        .child(scroll("search-results").child(results));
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
