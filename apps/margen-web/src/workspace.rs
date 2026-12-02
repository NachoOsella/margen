use rune::{El, TextStyle, Tx, col, el, row, text};

use crate::{
    WebAppState,
    engine::Action,
    explorer::{files, note_title, search},
    note_view,
    signin_view::{issue_view, preferences},
    state::Pane,
    study_view,
    theme::{Theme, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut workspace = col().key("workspace").w_full().grow(1.0).shrink();
    workspace = workspace.child(header(s, t, narrow)).child(t.line());
    if s.local_action == Some(Action::SignOut) {
        return workspace.child(
            t.caption(s.t("Signing out…", "Cerrando sesión…"))
                .padding(20.0)
                .role("status"),
        );
    }
    if let Some(issue) = s.issue {
        workspace = workspace.child(issue_view(s, t, issue));
    }
    if !s.vault.conflicts.is_empty() {
        let label = if s.conflicts_open {
            s.t("Close conflicts", "Cerrar conflictos")
        } else {
            s.t("View conflicts", "Ver conflictos")
        };
        workspace = workspace
            .child(
                row().w_full().px(12.0).child(
                    t.item("conflicts", label)
                        .on_press(|s: &mut WebAppState| s.conflicts_open = !s.conflicts_open),
                ),
            )
            .child(t.line());
    }
    if s.gpu_fallback {
        workspace = workspace.child(
            t.caption(s.t(
                "Graphics acceleration unavailable. Using software rendering.",
                "Aceleración gráfica no disponible. Se usa renderizado por software.",
            ))
            .padding(12.0)
            .role("status"),
        );
    }

    let main = if s.conflicts_open {
        conflicts(s, t, narrow)
    } else {
        match s.pane {
            Pane::Files if narrow => files(s, t, true),
            Pane::Files | Pane::Note => note_view::view(s, t, narrow),
            Pane::Search => search(s, t, narrow),
            Pane::Study => study_view::view(s, t, narrow),
        }
    };
    if narrow {
        workspace
            .child(
                col()
                    .key("main")
                    .role("main")
                    .w_full()
                    .items_center()
                    .grow(1.0)
                    .shrink()
                    .child(main),
            )
            .child(t.line())
            .child(navigation(s, t, true))
    } else {
        let sidebar = col()
            .key("sidebar")
            .w(268.0)
            .h_full()
            .min_w(268.0)
            .fill(t.surface)
            .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
            .child(navigation(s, t, false))
            .child(t.line())
            .child(files(s, t, false));
        workspace.child(
            row().w_full().grow(1.0).shrink().child(sidebar).child(
                col()
                    .key("main")
                    .role("main")
                    .w(0.0)
                    .grow(1.0)
                    .shrink()
                    .h_full()
                    .items_center()
                    .child(main),
            ),
        )
    }
}

fn header(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let active = if s.conflicts_open {
        s.t("Conflicts", "Conflictos")
    } else if matches!(s.pane, Pane::Note) || (!narrow && s.pane == Pane::Files) {
        s.note
            .as_ref()
            .map_or(pane_name(s, s.pane), |path| note_title(s, path))
    } else {
        pane_name(s, s.pane)
    };
    let status = if s.syncing {
        s.t("Syncing…", "Sincronizando…").to_owned()
    } else if !s.vault.conflicts.is_empty() {
        s.t("Conflict", "Conflicto").to_owned()
    } else if s.vault.pending > 0 {
        let word = if s.vault.pending == 1 {
            s.t("pending", "pendiente")
        } else {
            s.t("pending", "pendientes")
        };
        let pending = format!("{} {word}", s.vault.pending);
        if s.offline {
            format!("{} · {pending}", s.t("Offline", "Sin conexión"))
        } else {
            pending
        }
    } else if s.offline {
        s.t("Offline", "Sin conexión").to_owned()
    } else if matches!(
        s.issue,
        Some(
            crate::engine::Issue::Denied | crate::engine::Issue::Sync | crate::engine::Issue::Cache
        )
    ) {
        s.t("Sync unavailable", "Sincronización no disponible")
            .to_owned()
    } else {
        s.t("Synced", "Sincronizado").to_owned()
    };
    let tone = if !s.vault.conflicts.is_empty() {
        t.alert
    } else if s.syncing || s.offline || s.vault.pending > 0 || s.issue.is_some() {
        t.muted
    } else {
        t.green
    };
    let identity = col()
        .w(0.0)
        .grow(1.0)
        .shrink()
        .gap(4.0)
        .py(8.0)
        .child(
            text(active.to_owned())
                .font(TextStyle::new(16.0, 600.0))
                .color(t.ink)
                .truncate()
                .w_full(),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.0)
                .child(el().w(6.0).h(6.0).radius(3.0).fill(tone))
                .child(
                    text(status)
                        .font(TextStyle::new(12.0, 400.0))
                        .color(t.muted)
                        .truncate()
                        .role("status")
                        .w(0.0)
                        .grow(1.0),
                ),
        );
    let controls = row()
        .center_y()
        .child(
            t.item("sync", s.t("Sync", "Sincronizar"))
                .disabled(s.syncing || s.local_action == Some(Action::SignOut))
                .on_press_tx(|s: &mut WebAppState, tx| s.sync(tx)),
        )
        .child(preferences(s, t))
        .child(
            t.item("sign-out", s.t("Sign out", "Cerrar sesión"))
                .disabled(s.draft.is_some() || s.local_action.is_some())
                .on_press_tx(|s: &mut WebAppState, tx| s.sign_out(tx)),
        );
    if narrow {
        // Keep the title usable with long note names and the controls usable with translations.
        col()
            .w_full()
            .px(12.0)
            .child(row().w_full().child(identity))
            .child(controls.w_full())
    } else {
        row()
            .w_full()
            .px(20.0)
            .center_y()
            .gap(16.0)
            .child(identity)
            .child(controls)
    }
}

fn navigation(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut out = row()
        .key("navigation")
        .role("navigation")
        .w_full()
        .fill(t.surface);
    for (key, pane) in [
        ("nav-files", Pane::Files),
        ("nav-note", Pane::Note),
        ("nav-search", Pane::Search),
        ("nav-study", Pane::Study),
    ] {
        if !narrow && pane == Pane::Note {
            continue;
        }
        let is_active = !s.conflicts_open
            && (s.pane == pane || (!narrow && s.pane == Pane::Note && pane == Pane::Files));
        let button = t
            .item(key, pane_name(s, pane))
            .w(0.0)
            .grow(1.0)
            .px(2.0)
            .focus_selected(is_active)
            .on_press_tx(move |s: &mut WebAppState, tx| {
                s.pane = pane;
                s.conflicts_open = false;
                if pane == Pane::Search {
                    tx.focus_when_shown("search", false);
                }
            });
        out = out.child(if is_active {
            button.border_sides(
                [
                    if narrow { 2.0 } else { 0.0 },
                    0.0,
                    if narrow { 0.0 } else { 2.0 },
                    0.0,
                ],
                t.accent,
            )
        } else {
            button
        });
    }
    out
}

fn pane_name(s: &WebAppState, pane: Pane) -> &str {
    match pane {
        Pane::Files => s.t("Files", "Archivos"),
        Pane::Note => s.t("Note", "Nota"),
        Pane::Search => s.t("Search", "Buscar"),
        Pane::Study => s.t("Study", "Estudio"),
    }
}

fn conflicts(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut body = col()
        .w_full()
        .gap(14.0)
        .py(24.0)
        .child(t.title(s.t("Conflict copies", "Copias en conflicto")));
    for path in &s.vault.conflicts {
        let keep = path.clone();
        let use_copy = path.clone();
        let busy = s.local_action.is_some() || s.draft.is_some();
        let source = s
            .vault
            .files
            .get(path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        let mut copy = col()
            .w_full()
            .gap(10.0)
            .child(t.line())
            .child(t.caption(path).role("heading").level(2));
        if let Some(source) = source {
            copy = copy.child(
                text(source.to_owned())
                    .font(TextStyle::new(14.0, 400.0).mono())
                    .color(t.ink)
                    .wrap_anywhere()
                    .w_full()
                    .padding(10.0)
                    .fill(t.surface),
            );
        }
        body = body.child(
            copy.child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(
                        t.item(
                            format!("keep:{path}"),
                            s.t("Keep current", "Conservar actual"),
                        )
                        .disabled(busy)
                        .on_press_tx(
                            move |s: &mut WebAppState, tx: &mut Tx| {
                                s.resolve(keep.clone(), false, tx)
                            },
                        ),
                    )
                    .child(
                        t.item(format!("use:{path}"), s.t("Use copy", "Usar copia"))
                            .disabled(busy)
                            .on_press_tx(move |s: &mut WebAppState, tx: &mut Tx| {
                                s.resolve(use_copy.clone(), true, tx)
                            }),
                    ),
            ),
        );
    }
    col()
        .w_full()
        .max_w(760.0)
        .grow(1.0)
        .shrink()
        .px(if narrow { 20.0 } else { 36.0 })
        .child(scroll("conflict-body").child(body))
}
