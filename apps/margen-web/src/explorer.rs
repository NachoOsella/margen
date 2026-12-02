use core_vault::{Node, VaultPath};
use rune::{El, TextStyle, col, row, text, text_input};

use crate::{
    WebAppState,
    theme::{Theme, scroll},
};

pub(crate) fn files(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut body = col()
        .w_full()
        .px(if narrow { 20.0 } else { 12.0 })
        .py(20.0)
        .gap(3.0);
    if narrow {
        body = body.child(t.title(s.t("Files", "Archivos")).pb(12.0));
    }
    if s.vault.index.is_empty() {
        body = body.child(t.caption(s.t("No notes", "No hay notas")));
    }
    body = append_nodes(s, t, body, s.vault.tree.children(), 0);
    scroll("files-body").child(body)
}

fn append_nodes(s: &WebAppState, t: Theme, mut body: El, nodes: &[Node], depth: usize) -> El {
    for node in nodes {
        let path = &node.path;
        if path.as_str().starts_with('.') {
            continue;
        }
        let indent = 10.0 + 12.0 * depth.min(8) as f32;
        if node.is_dir {
            let folded = s.collapsed.contains(path);
            let selected_path = path.clone();
            body = body.child(
                row()
                    .key(format!("folder:{path}"))
                    .role("button")
                    .label(path.file_name())
                    .expanded(!folded)
                    .h(48.0)
                    .w_full()
                    .pl(indent)
                    .center_y()
                    .gap(8.0)
                    .hover_fill(t.selection)
                    .focus_ring(2.0, -2.0, t.accent)
                    .child(t.caption(if folded { "▸" } else { "▾" }))
                    .child(
                        text(path.file_name().to_owned())
                            .font(TextStyle::new(14.0, 600.0))
                            .color(t.ink)
                            .truncate(),
                    )
                    .on_press(move |s: &mut WebAppState| {
                        if !s.collapsed.remove(&selected_path) {
                            s.collapsed.insert(selected_path.clone());
                        }
                    }),
            );
            if !folded {
                body = append_nodes(s, t, body, &node.children, depth + 1);
            }
        } else if s.vault.note(path).is_some() {
            let selected = s.note.as_ref() == Some(path);
            let path = path.clone();
            body = body.child(
                row()
                    .key(format!("file:{path}"))
                    .role("button")
                    .label(note_title(s, &path))
                    .h(48.0)
                    .w_full()
                    .pl(indent + 12.0)
                    .center_y()
                    .fill(if selected {
                        t.selection
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .hover_fill(t.selection)
                    .focus_ring(2.0, -2.0, t.accent)
                    .disabled(s.draft.is_some() && !selected)
                    .child(
                        text(note_title(s, &path).to_owned())
                            .font(TextStyle::new(14.0, 400.0))
                            .w_full()
                            .truncate()
                            .color(if selected { t.accent } else { t.ink }),
                    )
                    .on_press_tx(move |s: &mut WebAppState, tx| s.open(path.clone(), tx)),
            );
        }
    }
    body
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

pub(crate) fn search(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let title = s.t("Search", "Buscar");
    let mut results = col().w_full().py(12.0);
    if !s.query.text.trim().is_empty() {
        match s.vault.index.search(&s.query.text, 60) {
            Ok(hits) if hits.is_empty() => {
                results = results.child(t.caption(s.t("No results", "No hay resultados")))
            }
            Ok(hits) => {
                for hit in hits {
                    let snippet = hit
                        .snippets
                        .into_iter()
                        .next()
                        .map_or_else(|| hit.path.as_str().to_owned(), |line| line.text);
                    results = results.child(note_result(
                        s,
                        t,
                        format!("result:{}", hit.path),
                        hit.path,
                        Some(hit.title),
                        snippet,
                    ));
                }
            }
            Err(_) => {
                results = results.child(
                    t.caption(s.t("Invalid search query", "Búsqueda no válida"))
                        .role("alert"),
                )
            }
        }
    }
    col()
        .key("search-pane")
        .role("search")
        .w_full()
        .max_w(760.0)
        .grow(1.0)
        .shrink()
        .px(if narrow { 20.0 } else { 36.0 })
        .pt(24.0)
        .gap(12.0)
        .child(t.title(title))
        .child(
            text_input(&s.query, TextStyle::new(16.0, 400.0))
                .key("search")
                .label(title)
                .single_line()
                .w_full()
                .h(48.0)
                .padding(12.0)
                .placeholder(s.t("Title or text", "Título o texto"), t.muted)
                .color(t.ink)
                .fill(t.surface)
                .border(1.0, t.line)
                .focus_ring(2.0, -2.0, t.accent)
                .on_edit(|s: &mut WebAppState| &mut s.query)
                .on_input_change(|_: &mut WebAppState, tx| {
                    tx.scroll_to_instant("search-results", 0.0, 0.0)
                }),
        )
        .child(scroll("search-results").child(results))
}

pub(crate) fn note_result(
    s: &WebAppState,
    t: Theme,
    key: String,
    path: VaultPath,
    title: Option<String>,
    detail: String,
) -> El {
    let title = title.unwrap_or_else(|| note_title(s, &path).to_owned());
    col()
        .key(key)
        .role("button")
        .label(title.clone())
        .w_full()
        .min_h(52.0)
        .gap(4.0)
        .py(9.0)
        .px(4.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .hover_fill(t.selection)
        .focus_ring(2.0, -2.0, t.accent)
        .disabled(s.draft.is_some() && s.note.as_ref() != Some(&path))
        .child(
            text(title)
                .font(TextStyle::new(15.0, 600.0))
                .color(t.accent)
                .truncate(),
        )
        .child(t.caption(detail).truncate())
        .on_press_tx(move |s: &mut WebAppState, tx| s.open(path.clone(), tx))
}
