use std::{borrow::Cow, rc::Rc};

use rune::{El, GrowthSpec, TextStyle, Tx, col, el, icon, row, text, text_input};

use crate::{
    WebAppState,
    engine::Action,
    explorer::note_result,
    icons,
    render_md::markdown_reader,
    theme::{RADIUS, RADIUS_LG, TNUM, Theme, column, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let Some(path) = &s.note else {
        return column(narrow).grow(1.0).center().gap(14.0).child(
            col()
                .items_center()
                .gap(12.0)
                .child(
                    el().size(48.0, 48.0)
                        .center()
                        .radius(RADIUS_LG)
                        .fill(t.surface)
                        .border(1.0, t.line)
                        .child(icon(&icons::FILE, 22.0).color(t.faint)),
                )
                .child(
                    text(s.t("Open a note", "Abre una nota"))
                        .font(TextStyle::new(16.0, 600.0))
                        .color(t.ink)
                        .role("heading")
                        .level(1),
                )
                .child(t.caption(s.t(
                    "Choose one from Files or Search.",
                    "Elige una en Archivos o Buscar.",
                ))),
        );
    };
    if let Some(draft) = &s.draft {
        let busy = s.local_action == Some(Action::Save);
        let pad = if narrow { 16.0 } else { 22.0 };
        // A long note edits in contiguous chunks, each its own field inside the note's scroll
        // viewport: entering the editor and every keystroke then lay out the chunk on screen
        // instead of the whole source. A short note is one chunk and reads as one field.
        let body = if draft.chunks() == 1 {
            scroll("editor-body").child(editor_field(s, 0, busy, pad, pad, pad))
        } else {
            let rows = draft.chunks();
            let estimate = draft.row_estimate();
            scroll("editor-body").child(
                col()
                    .key("editor-rows")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        rows,
                        estimate,
                        |_: &WebAppState, i| Cow::Owned(format!("editor-chunk-{i}")),
                        move |s: &WebAppState, i| {
                            let top = if i == 0 { pad } else { 0.0 };
                            let bottom = if i + 1 == rows { pad } else { 0.0 };
                            editor_field(
                                s,
                                i,
                                s.local_action == Some(Action::Save),
                                pad,
                                top,
                                bottom,
                            )
                        },
                    )
                    .virtual_rows_version(rows)
                    .virtual_overscan(0.5, 0.25),
            )
        };
        // The frame takes the rest of the pane so the editor never ends above an empty band.
        return column(narrow)
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .pt(if narrow { 12.0 } else { 20.0 })
            .pb(if narrow { 12.0 } else { 24.0 })
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .shrink()
                    .min_h(0.0)
                    .radius(RADIUS)
                    .fill(t.input)
                    .border(1.0, t.line)
                    .clip_rounded(RADIUS)
                    .child(body),
            );
    }
    let source = s.vault.note(path).unwrap_or_default();
    let body = markdown_reader(s, t, path, source, "note-md");
    let mut content = col()
        .key(format!("note-content:{}", path.as_str()))
        .w_full()
        .gap(28.0)
        .pt(if narrow { 20.0 } else { 36.0 })
        .pb(56.0)
        .child(body);
    if s.has_heading_reveal(path) {
        let target_path = path.clone();
        content = content.on_layout_tx(move |s: &mut WebAppState, _, tx: &mut Tx| {
            if let Some(target) = s.take_heading_reveal(&target_path) {
                tx.scroll_into_view_in("note-body", target);
            }
        });
    }
    let backlinks = s.note_backlinks(path);
    if !backlinks.is_empty() {
        let count = backlinks.len();
        let footer = col().w_full().gap(10.0).pt(8.0).child(t.line()).child(
            row()
                .w_full()
                .pt(14.0)
                .pb(2.0)
                .gap(8.0)
                .center_y()
                .child(icon(&icons::LINK, 14.0).color(t.faint))
                .child(t.eyebrow(s.t("Backlinks", "Enlaces entrantes")))
                .child(
                    text(count.to_string())
                        .font(TextStyle::new(12.0, 600.0).features(TNUM))
                        .color(t.faint),
                ),
        );
        let list = if count >= BACKLINK_WINDOW_MIN {
            // A note many others link to mounts only the rows around the viewport, like the body
            // above it: building and laying out every backlink on each commit made a hub note
            // open several frames slower than a note nothing links to.
            let rows = Rc::clone(&backlinks);
            let keys = Rc::clone(&backlinks);
            let revision = s.vault.revision;
            let version = (revision, path.clone());
            col()
                .w_full()
                .ml(-10.0)
                .mr(-10.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    count,
                    BACKLINK_ROW_HEIGHT,
                    move |_: &WebAppState, i| Cow::Owned(backlink_key(&keys[i])),
                    move |s: &WebAppState, i| {
                        let light = s.light;
                        let link = &rows[i];
                        rune::memo(backlink_key(link), (revision, light), || {
                            col()
                                .w_full()
                                .role("article")
                                .position_in_set(i + 1, count)
                                .child(backlink_row(s, Theme::new(light), link))
                        })
                    },
                )
                .virtual_rows_version(version)
                .virtual_overscan(0.5, 0.25)
        } else {
            let mut list = col().w_full().gap(2.0).ml(-10.0).mr(-10.0);
            for link in backlinks.iter() {
                list = list.child(backlink_row(s, t, link));
            }
            list
        };
        content = content.child(footer.child(list));
    }
    column(narrow)
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(scroll("note-body").child(content))
}

/// One editor chunk: the field bound to `draft.chunk(i)`. Interior chunks take no vertical
/// padding, so the chunks read as one continuous source.
fn editor_field(s: &WebAppState, i: usize, busy: bool, pad: f32, top: f32, bottom: f32) -> El {
    let t = Theme::new(s.light);
    let draft = s.draft.as_ref().expect("editing");
    let field = text_input(draft.chunk(i), TextStyle::new(15.0, 400.0).mono().lh(24.0))
        .key(if i == 0 {
            "editor".to_owned()
        } else {
            format!("editor-chunk-{i}")
        })
        .label(s.t("Markdown source", "Código Markdown"))
        .w_full()
        .padding(pad)
        .pt(top)
        .pb(bottom)
        .wrap_anywhere()
        .color(t.ink)
        .caret(t.accent, t.accent_soft)
        .reveal_caret_on_focus(true)
        .no_focus_ring();
    if busy {
        return field.disabled(true);
    }
    field
        .on_edit(move |s: &mut WebAppState| s.draft.as_mut().expect("editing").chunk_mut(i))
        .on_submit(move |s: &mut WebAppState, tx| {
            s.draft.as_mut().expect("editing").chunk_mut(i).insert("\n");
            tx.instant();
        })
}

/// A backlink list this long windows its rows; shorter lists mount whole.
const BACKLINK_WINDOW_MIN: usize = 12;

/// A backlink row's height estimate in points: its two text lines and the gap between rows.
const BACKLINK_ROW_HEIGHT: f32 = 64.0;

/// One backlink: the note that links here and the line that does, with the mention highlighted.
fn backlink_row(s: &WebAppState, t: Theme, link: &core_index::Backlink) -> El {
    note_result(
        s,
        t,
        backlink_key(link),
        link.source.clone(),
        None,
        link.context.clone(),
        vec![link.highlight.clone()],
    )
}

/// A backlink's stable key: the source note, the line and where the mention starts in it.
fn backlink_key(link: &core_index::Backlink) -> String {
    format!(
        "backlink:{}:{}:{}",
        link.source, link.line, link.highlight.start
    )
}

/// The editing toolbar: Cancel, unsaved state with a live word count, and Save.
pub(crate) fn edit_bar(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let Some(draft) = &s.draft else {
        return el();
    };
    let busy = s.local_action == Some(Action::Save);
    let changed = draft.changed();
    let words = draft.words();
    let word_label = match (words, s.spanish) {
        (1, false) => "1 word".to_owned(),
        (1, true) => "1 palabra".to_owned(),
        (n, false) => format!("{n} words"),
        (n, true) => format!("{n} palabras"),
    };
    let status = row()
        .w(0.0)
        .grow(1.0)
        .shrink()
        .center()
        .gap(7.0)
        .child(
            el().w(6.0)
                .h(6.0)
                .radius(3.0)
                .fill(if changed { t.accent } else { t.line_strong }),
        )
        .child(
            text(if busy {
                s.t("Saving…", "Guardando…").to_owned()
            } else if changed {
                format!("{} · {word_label}", s.t("Unsaved", "Sin guardar"))
            } else {
                word_label
            })
            .font(TextStyle::new(12.0, 500.0).features(TNUM))
            .color(t.muted)
            .truncate()
            .role("status"),
        );
    let bar = row()
        .w_full()
        .h(56.0)
        .gap(8.0)
        .center_y()
        .child(
            t.enabled(
                t.ghost("cancel-edit", None, s.t("Cancel", "Cancelar"))
                    .on_press(|s: &mut WebAppState| s.cancel_edit()),
                !busy,
            ),
        )
        .child(status)
        .child(
            t.enabled(
                t.primary("save", Some(&icons::CHECK), s.t("Save", "Guardar"))
                    .h(40.0)
                    .px(16.0)
                    .on_press_tx(|s: &mut WebAppState, tx| s.save(tx)),
                !busy,
            ),
        );
    let out = col()
        .key("header")
        .w_full()
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line);
    if narrow {
        out.child(bar.pl(8.0).pr(12.0))
    } else {
        out.child(column(false).child(bar))
    }
}
