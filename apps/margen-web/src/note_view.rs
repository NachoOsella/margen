use rune::{El, TextStyle, col, row, text_input};

use crate::{
    WebAppState,
    engine::Action,
    explorer::note_result,
    render_md::markdown,
    theme::{Theme, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let outer = col()
        .w_full()
        .max_w(760.0)
        .grow(1.0)
        .shrink()
        .px(if narrow { 20.0 } else { 36.0 });
    let Some(path) = &s.note else {
        return outer.child(t.title(s.t("Open a note", "Abre una nota")).pt(28.0));
    };
    if let Some(draft) = &s.draft {
        let busy = s.local_action == Some(Action::Save);
        let composer = text_input(&draft.edit, TextStyle::new(15.0, 400.0).mono())
            .key("editor")
            .label(s.t("Markdown source", "Código Markdown"))
            .w_full()
            .min_h(280.0)
            .padding(12.0)
            .wrap_anywhere()
            .fill(t.surface)
            .color(t.ink)
            .caret(t.ink, t.selection)
            .border(1.0, t.line)
            .focus_ring(2.0, -2.0, t.accent);
        let composer = if busy {
            composer.disabled(true)
        } else {
            composer
                .on_edit(|s: &mut WebAppState| &mut s.draft.as_mut().expect("editing").edit)
                .on_submit(|s: &mut WebAppState, tx| {
                    s.draft.as_mut().expect("editing").edit.insert("\n");
                    tx.instant();
                })
        };
        return outer
            .child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(8.0)
                    .child(t.caption(s.t("Markdown source", "Código Markdown")))
                    .child(
                        row()
                            .gap(6.0)
                            .child(
                                t.item("cancel-edit", s.t("Cancel", "Cancelar"))
                                    .disabled(busy)
                                    .on_press(|s: &mut WebAppState| s.cancel_edit()),
                            )
                            .child(
                                t.primary("save", s.t("Save", "Guardar"))
                                    .disabled(busy)
                                    .on_press_tx(|s: &mut WebAppState, tx| s.save(tx)),
                            ),
                    ),
            )
            .child(scroll("editor-body").child(col().w_full().py(6.0).child(composer)));
    }
    let source = s.vault.note(path).unwrap_or_default();
    let mut content = col()
        .w_full()
        .gap(16.0)
        .pb(28.0)
        .child(markdown(s, t, path, source, "note-md"));
    let backlinks = s.vault.index.backlinks(path);
    if !backlinks.is_empty() {
        let mut footer = col().w_full().gap(4.0).child(t.line()).child(
            t.caption(s.t("Backlinks", "Enlaces entrantes"))
                .pt(10.0)
                .role("heading")
                .level(2),
        );
        for link in backlinks {
            footer = footer.child(note_result(
                s,
                t,
                format!(
                    "backlink:{}:{}:{}",
                    link.source, link.line, link.highlight.start
                ),
                link.source,
                None,
                link.context,
            ));
        }
        content = content.child(footer);
    }
    outer
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(6.0)
                .child(t.caption(path.as_str()).truncate().w(0.0).grow(1.0))
                .child(
                    t.item("edit", s.t("Edit", "Editar"))
                        .on_press_tx(|s: &mut WebAppState, tx| s.edit(tx)),
                ),
        )
        .child(scroll("note-body").child(content))
}
