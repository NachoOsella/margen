use rune::{Color, El, Span, TextStyle, Tx, col, el, icon, rich, row, text, tok::motion};

use crate::{
    WebAppState,
    engine::{Action, Issue},
    explorer::{files, note_title, search},
    icons, note_view,
    oauth::Service,
    signin_view::{info, issue_view},
    state::{Pane, Study},
    study_view,
    theme::{RADIUS, TNUM, Theme, column, scroll},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool, bottom: f32) -> El {
    let workspace = col()
        .key("workspace")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0);
    if s.local_action == Some(Action::SignOut) {
        return workspace.center().child(
            t.caption(s.t("Signing out…", "Cerrando sesión…"))
                .role("status"),
        );
    }
    if narrow {
        let main = col()
            .key("main")
            .role("main")
            .w_full()
            .items_center()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .children(notices(s, t, true))
            .child(main_pane(s, t, true));
        let workspace = workspace
            .child(if s.draft.is_some() {
                note_view::edit_bar(s, t, true)
            } else {
                mobile_header(s, t)
            })
            .child(main);
        if s.draft.is_some() {
            workspace.pb(bottom)
        } else {
            workspace.child(tab_bar(s, t, bottom))
        }
    } else {
        let main = col()
            .key("main")
            .role("main")
            .w(0.0)
            .grow(1.0)
            .shrink()
            .h_full()
            .items_center()
            .child(desktop_header(s, t))
            .children(notices(s, t, false))
            .child(main_pane(s, t, false));
        workspace.pb(bottom).child(
            row()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .child(sidebar(s, t))
                .child(main),
        )
    }
}

fn main_pane(s: &WebAppState, t: Theme, narrow: bool) -> El {
    if s.conflicts_open {
        return conflicts(s, t, narrow);
    }
    match s.pane {
        Pane::Files if narrow => files(s, t, true),
        Pane::Search if narrow => search(s, t, true),
        Pane::Study => study_view::view(s, t, narrow),
        _ => note_view::view(s, t, narrow),
    }
}

/// Banners for errors, conflicts and the graphics fallback, under the header.
fn notices(s: &WebAppState, t: Theme, narrow: bool) -> Vec<El> {
    let mut out = Vec::new();
    let wrap = |e: El| column(narrow).pt(12.0).child(e);
    if s.expired {
        out.push(wrap(session_expired(s, t)));
    }
    if s.sync_status.legacy() && s.sync_status.pending > 0 && s.auth.service != Service::Available {
        out.push(wrap(migration_notice(s, t)));
    }
    if let Some(issue) = s.issue {
        out.push(wrap(issue_view(s, t, issue)));
    }
    if !s.sync_status.conflicts.is_empty() {
        let count = s.sync_status.conflicts.len();
        let label = if count == 1 {
            s.t("1 conflict copy", "1 copia en conflicto").to_owned()
        } else {
            format!("{count} {}", s.t("conflict copies", "copias en conflicto"))
        };
        let action = if s.conflicts_open {
            s.t("Close", "Cerrar")
        } else {
            s.t("Review", "Revisar")
        };
        out.push(wrap(
            row()
                .key("conflicts")
                .role("button")
                .label(format!("{label} · {action}"))
                .expanded(s.conflicts_open)
                .w_full()
                .h(48.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .radius(RADIUS)
                .fill(t.hard.surface)
                .border(1.0, t.hard.border)
                .cursor(rune::Cursor::Pointer)
                .press_scale(0.99)
                .no_focus_ring()
                .child(icon(&icons::ALERT, 17.0).color(t.hard.ink))
                .child(
                    text(label)
                        .font(TextStyle::new(14.0, 600.0))
                        .color(t.hard.ink)
                        .w(0.0)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(action)
                        .font(TextStyle::new(13.0, 600.0))
                        .color(t.hard.ink),
                )
                .on_press(|s: &mut WebAppState| s.conflicts_open = !s.conflicts_open),
        ));
    }
    if s.gpu_fallback {
        out.push(wrap(
            t.caption(s.t(
                "Graphics acceleration unavailable. Using software rendering.",
                "Aceleración gráfica no disponible. Se usa renderizado por software.",
            ))
            .role("status"),
        ));
    }
    out
}

/// A word for the queued work, such as "3 edits and reviews", in the interface language.
pub(crate) fn pending_summary(s: &WebAppState) -> String {
    let pending = s.sync_status.pending;
    let reviews = s.sync_status.reviews.min(pending);
    let edits = pending - reviews;
    match (edits, reviews, s.spanish) {
        (_, 0, false) => format!(
            "{edits} unsynced {}",
            if edits == 1 { "edit" } else { "edits" }
        ),
        (_, 0, true) => format!(
            "{edits} {} sin sincronizar",
            if edits == 1 { "edición" } else { "ediciones" }
        ),
        (0, _, false) => "unsynced reviews".to_owned(),
        (0, _, true) => "repasos sin sincronizar".to_owned(),
        (_, _, false) => format!(
            "{edits} unsynced {} and reviews",
            if edits == 1 { "edit" } else { "edits" }
        ),
        (_, _, true) => format!(
            "{edits} {} y repasos sin sincronizar",
            if edits == 1 { "edición" } else { "ediciones" }
        ),
    }
}

/// Session expiry is not a sign-out: everything stays here until the user reconnects.
fn session_expired(s: &WebAppState, t: Theme) -> El {
    let mut detail = s
        .t(
            "Pending edits and reviews are safe on this device. Reconnect to keep syncing.",
            "Las ediciones y los repasos pendientes están a salvo en este dispositivo. Vuelve a conectar para seguir sincronizando.",
        )
        .to_owned();
    if s.sync_status.pending > 0 {
        detail = format!("{detail} ({})", pending_summary(s));
    }
    let starting = s.auth.busy.is_some() || s.auth.redirect.is_some();
    col()
        .key("session-expired")
        .role("status")
        .w_full()
        .gap(12.0)
        .padding(14.0)
        .radius(RADIUS)
        .fill(t.hard.surface)
        .border(1.0, t.hard.border)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_start()
                .child(icon(&icons::LOCK, 17.0).color(t.hard.ink))
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .gap(3.0)
                        .child(
                            text(s.t(
                                "Your GitHub session expired.",
                                "Tu sesión de GitHub caducó.",
                            ))
                            .font(TextStyle::new(14.0, 650.0).lh(19.0))
                            .color(t.hard.ink)
                            .wrap()
                            .w_full(),
                        )
                        .child(
                            text(detail)
                                .font(TextStyle::new(13.0, 400.0).lh(18.0))
                                .color(t.ink)
                                .wrap()
                                .w_full(),
                        ),
                ),
        )
        .child(
            t.enabled(
                t.primary(
                    "reconnect-oauth",
                    Some(&icons::GITHUB),
                    if starting {
                        s.t("Opening GitHub…", "Abriendo GitHub…")
                    } else {
                        s.t("Reconnect", "Reconectar")
                    },
                )
                .w_full()
                .h(44.0)
                .on_press_tx(|s: &mut WebAppState, tx| s.reconnect(tx)),
                !starting && s.local_action.is_none(),
            ),
        )
}

/// On the old token route, queued work cannot follow the user to the new sign-in address.
fn migration_notice(s: &WebAppState, t: Theme) -> El {
    col()
        .w_full()
        .gap(10.0)
        .child(info(
            t,
            "migration-notice",
            &icons::ALERT,
            &format!(
                "{} · {}",
                s.t(
                    "Sync before moving to GitHub sign-in",
                    "Sincroniza antes de pasar al inicio de sesión con GitHub",
                ),
                pending_summary(s)
            ),
            s.t(
                "Margen Web now signs in with GitHub at a new address, and browser storage doesn’t move between addresses. Sync or export your pending edits and reviews here first. Your token is never copied to the new address.",
                "Margen Web ahora inicia sesión con GitHub en una nueva dirección, y el almacenamiento del navegador no se traslada entre direcciones. Sincroniza o exporta aquí primero tus ediciones y repasos pendientes. Tu token nunca se copia a la nueva dirección.",
            ),
        ))
        .child(t.enabled(
            t.button(
                "migration-sync",
                Some(&icons::SYNC),
                s.t("Sync now", "Sincronizar ahora"),
            )
            .w_full()
            .on_press_tx(|s: &mut WebAppState, tx| s.sync(tx)),
            !s.syncing && s.local_action.is_none(),
        ))
}

/// The label and dot colour of the vault's sync state.
pub(crate) fn sync_status(s: &WebAppState, t: Theme) -> (String, Color) {
    if s.expired {
        return (
            s.t("Reconnect to sync", "Reconecta para sincronizar")
                .to_owned(),
            t.amber,
        );
    }
    if s.syncing {
        return (s.t("Syncing…", "Sincronizando…").to_owned(), t.accent);
    }
    if !s.sync_status.conflicts.is_empty() {
        return (s.t("Conflict", "Conflicto").to_owned(), t.coral);
    }
    if s.sync_status.pending > 0 {
        let word = if s.sync_status.pending == 1 {
            s.t("pending", "pendiente")
        } else {
            s.t("pending", "pendientes")
        };
        let pending = format!("{} {word}", s.sync_status.pending);
        let label = if s.offline {
            format!("{} · {pending}", s.t("Offline", "Sin conexión"))
        } else {
            pending
        };
        return (label, t.amber);
    }
    if s.offline {
        return (s.t("Offline", "Sin conexión").to_owned(), t.amber);
    }
    if matches!(s.issue, Some(Issue::Denied | Issue::Sync | Issue::Cache)) {
        return (
            s.t("Sync unavailable", "Sincronización no disponible")
                .to_owned(),
            t.coral,
        );
    }
    (s.t("Synced", "Sincronizado").to_owned(), t.green)
}

fn status_line(s: &WebAppState, t: Theme) -> El {
    let (label, dot) = sync_status(s, t);
    row()
        .center_y()
        .gap(6.0)
        .child(el().w(6.0).h(6.0).radius(3.0).fill(dot))
        .child(
            text(label.clone())
                .font(TextStyle::new(12.0, 500.0))
                .color(t.muted)
                .truncate()
                .help_when_truncated(label)
                .role("status"),
        )
}

fn sync_button(s: &WebAppState, t: Theme) -> El {
    t.enabled(
        t.icon_button("sync", &icons::SYNC, s.t("Sync now", "Sincronizar ahora"))
            .on_press_tx(|s: &mut WebAppState, tx| s.sync(tx)),
        !s.syncing && s.local_action != Some(Action::SignOut),
    )
}

fn menu_button(s: &WebAppState, t: Theme) -> El {
    t.icon_button("menu", &icons::MORE, s.t("Settings", "Ajustes"))
        .has_popup(rune::HasPopup::Dialog)
        .expanded(s.menu_open)
        .on_press(|s: &mut WebAppState| s.menu_open = !s.menu_open)
}

/// The context title: a pane name, or the open note with its folders.
fn breadcrumb(s: &WebAppState, t: Theme, size: f32, narrow: bool) -> El {
    let style = TextStyle::new(size, 650.0).tracking(-0.1);
    let showing_note = !s.conflicts_open
        && match s.pane {
            Pane::Note => true,
            Pane::Files | Pane::Search => !narrow,
            Pane::Study => false,
        };
    let plain = |label: &str| {
        text(label.to_owned())
            .font(style)
            .color(t.ink)
            .truncate()
            .role("heading")
            .level(1)
    };
    if s.conflicts_open {
        return plain(s.t("Conflicts", "Conflictos"));
    }
    if s.pane == Pane::Study && !narrow {
        let mut value = s.t("Study", "Estudio").to_owned();
        let start = value.len();
        if matches!(s.study, Study::Session { .. }) {
            value.push_str(" / ");
            value.push_str(s.t("Review", "Repaso"));
        }
        let end = value.len();
        return rich(value, vec![Span::new(start, end).color(t.faint)])
            .font(style)
            .color(t.ink)
            .truncate()
            .role("heading")
            .level(1);
    }
    if !showing_note {
        return plain(pane_name(s, s.pane));
    }
    let Some(path) = &s.note else {
        return plain(s.t("Margen", "Margen"));
    };
    let mut value = String::new();
    if let Some((folders, _)) = path.as_str().rsplit_once('/') {
        for folder in folders.split('/') {
            value.push_str(folder);
            value.push_str(" / ");
        }
    }
    let prefix = value.len();
    value.push_str(note_title(s, path));
    rich(
        value,
        vec![Span::new(0, prefix).color(t.faint).weight(500.0)],
    )
    .font(style)
    .color(t.ink)
    .truncate()
    .role("heading")
    .level(1)
}

fn mobile_header(s: &WebAppState, t: Theme) -> El {
    let mut bar = row()
        .key("header")
        .w_full()
        .h(56.0)
        .pl(20.0)
        .pr(6.0)
        .center_y()
        .gap(2.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .shrink()
                .gap(3.0)
                .child(breadcrumb(s, t, 17.0, true).w_full())
                .child(status_line(s, t)),
        )
        .child(sync_button(s, t));
    if s.pane == Pane::Note && s.note.is_some() && !s.conflicts_open {
        bar = bar.child(
            t.icon_button("edit", &icons::PENCIL, s.t("Edit", "Editar"))
                .on_press_tx(|s: &mut WebAppState, tx| s.edit(tx)),
        );
    }
    bar.child(menu_button(s, t))
}

fn desktop_header(s: &WebAppState, t: Theme) -> El {
    if s.draft.is_some() {
        return note_view::edit_bar(s, t, false);
    }
    let tab_title = if s.conflicts_open {
        s.t("Conflicts", "Conflictos").to_owned()
    } else if s.pane == Pane::Study {
        s.t("Study", "Estudio").to_owned()
    } else if let Some(path) = &s.note {
        note_title(s, path).to_owned()
    } else {
        s.t("Margen", "Margen").to_owned()
    };
    let tab_strip = row()
        .w_full()
        .h(40.0)
        .px(8.0)
        .pt(6.0)
        .fill(t.sidebar)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .items_end()
        .child(
            row()
                .h(34.0)
                .max_w(260.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .corners([10.0, 10.0, 0.0, 0.0])
                .fill(t.bg)
                .border_sides([1.0, 1.0, 0.0, 1.0], t.line)
                .child(icon(&icons::FILE, 14.0).color(t.faint))
                .child(
                    text(tab_title)
                        .font(TextStyle::new(13.0, 600.0))
                        .color(t.tab_active_ink)
                        .truncate(),
                ),
        );
    let mut bar = row()
        .w_full()
        .h(40.0)
        .center_y()
        .gap(8.0)
        .child(breadcrumb(s, t, 14.0, false).w(0.0).grow(1.0).shrink());
    if s.pane != Pane::Study && s.note.is_some() && !s.conflicts_open {
        bar = bar.child(
            t.ghost("edit", Some(&icons::PENCIL), s.t("Edit", "Editar"))
                .help(s.t("Edit this note", "Editar esta nota"))
                .on_press_tx(|s: &mut WebAppState, tx| s.edit(tx)),
        );
    }
    col()
        .key("header")
        .w_full()
        .items_center()
        .child(tab_strip)
        .child(column(false).child(bar))
}

fn tab_bar(s: &WebAppState, t: Theme, bottom: f32) -> El {
    let mut tabs = row().w_full().h(58.0);
    for (key, pane, glyph) in [
        ("nav-files", Pane::Files, &icons::FOLDER),
        ("nav-note", Pane::Note, &icons::FILE),
        ("nav-search", Pane::Search, &icons::SEARCH),
        ("nav-study", Pane::Study, &icons::STUDY),
    ] {
        let active = !s.conflicts_open && s.pane == pane;
        let ink = if active { t.accent } else { t.faint };
        let mut label = row().gap(4.0).center_y().child(
            text(pane_name(s, pane))
                .font(TextStyle::new(11.0, if active { 650.0 } else { 550.0 }))
                .color(if active { t.accent } else { t.muted }),
        );
        let due = s.vault.queue.len();
        if pane == Pane::Study && due > 0 {
            label = label.child(
                text(due.to_string())
                    .font(TextStyle::new(11.0, 650.0).features(TNUM))
                    .color(t.accent),
            );
        }
        let indicator = el()
            .w(28.0)
            .h(2.0)
            .corners([0.0, 0.0, 2.0, 2.0])
            .fill(if active { t.accent } else { Color::TRANSPARENT });
        tabs = tabs.child(
            col()
                .key(key)
                .role("tab")
                .label(pane_name(s, pane))
                .help(pane_name(s, pane))
                .help_above()
                .focus_selected(active)
                .w(0.0)
                .grow(1.0)
                .h_full()
                .items_center()
                .cursor(rune::Cursor::Pointer)
                .press_scale(0.96)
                // A tab answers at the touch and stops: the default release spring kept the
                // whole canvas drawing for another ten frames after every tap.
                .press_motion(motion::INSTANT, motion::INSTANT)
                .hover_fill(t.hover)
                .press_fill(t.press)
                .focus_fill(t.hover)
                .no_focus_ring()
                .child(indicator)
                .child(
                    col()
                        .grow(1.0)
                        .center()
                        .gap(4.0)
                        .child(icon(glyph, 20.0).color(ink))
                        .child(label),
                )
                .on_press_tx(move |s: &mut WebAppState, tx| select_pane(s, pane, tx)),
        );
    }
    col()
        .key("navigation")
        .role("tablist")
        .w_full()
        .pb(bottom)
        .fill(t.sidebar)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(tabs)
}

fn select_pane(s: &mut WebAppState, pane: Pane, tx: &mut Tx) {
    s.pane = pane;
    s.conflicts_open = false;
    if pane == Pane::Search {
        tx.focus_when_shown("search", false);
    }
}

fn sidebar(s: &WebAppState, t: Theme) -> El {
    let repo = if s.sync_status.repo.is_empty() {
        s.t("Vault", "Bóveda").to_owned()
    } else {
        format!("{} · {}", s.sync_status.repo, s.sync_status.branch)
    };
    let head = row()
        .w_full()
        .h(40.0)
        .pl(12.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            text(repo.clone())
                .font(TextStyle::new(13.0, 600.0))
                .color(t.muted)
                .truncate()
                .help_when_truncated(repo)
                .w(0.0)
                .grow(1.0),
        )
        .child(sync_button(s, t).size(32.0, 32.0))
        .child(menu_button(s, t).size(32.0, 32.0));
    let mut switcher = t.segmented().key("navigation").role("tablist");
    for (key, pane, glyph) in [
        ("nav-files", Pane::Files, &icons::FOLDER),
        ("nav-search", Pane::Search, &icons::SEARCH),
        ("nav-study", Pane::Study, &icons::STUDY),
    ] {
        let active =
            !s.conflicts_open && (s.pane == pane || (pane == Pane::Files && s.pane == Pane::Note));
        switcher = switcher.child(
            t.segment(key, Some(glyph), pane_name(s, pane), active)
                .help(pane_name(s, pane))
                .role("tab")
                .focus_selected(active)
                .on_press_tx(move |s: &mut WebAppState, tx| select_pane(s, pane, tx)),
        );
    }
    let content = if s.pane == Pane::Search {
        search(s, t, false)
    } else {
        files(s, t, false)
    };
    col()
        .key("sidebar")
        .w(272.0)
        .min_w(272.0)
        .h_full()
        .fill(t.sidebar)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .child(head)
        .child(col().w_full().px(10.0).py(8.0).child(switcher))
        .child(content)
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(12.0)
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .child(status_line(s, t)),
        )
}

pub(crate) fn pane_name(s: &WebAppState, pane: Pane) -> &str {
    match pane {
        Pane::Files => s.t("Files", "Archivos"),
        Pane::Note => s.t("Note", "Nota"),
        Pane::Search => s.t("Search", "Buscar"),
        Pane::Study => s.t("Study", "Estudio"),
    }
}

fn conflicts(s: &WebAppState, t: Theme, narrow: bool) -> El {
    let mut body = col().w_full().gap(20.0).py(24.0).child(t.caption(s.t(
        "Sync kept both versions. Choose which one stays.",
        "La sincronización conservó ambas versiones. Elige cuál se queda.",
    )));
    let busy = s.local_action.is_some() || s.draft.is_some();
    for path in &s.sync_status.conflicts {
        let source = s
            .vault
            .files
            .get(path)
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        let mut copy = col()
            .w_full()
            .radius(RADIUS)
            .fill(t.surface)
            .border(1.0, t.line)
            .clip_rounded(RADIUS)
            .child(
                row()
                    .w_full()
                    .px(14.0)
                    .py(12.0)
                    .gap(10.0)
                    .center_y()
                    .fill(t.code_head)
                    .child(icon(&icons::FILE, 16.0).color(t.muted))
                    .child(
                        text(path.clone())
                            .font(TextStyle::new(13.0, 600.0))
                            .color(t.ink)
                            .w(0.0)
                            .grow(1.0)
                            .truncate()
                            .role("heading")
                            .level(2),
                    ),
            );
        if let Some(source) = source {
            copy = copy.child(t.line()).child(
                text(source.to_owned())
                    .font(TextStyle::new(13.0, 400.0).mono().lh(20.0))
                    .color(t.ink)
                    .wrap_anywhere()
                    .w_full()
                    .padding(14.0),
            );
        }
        body = body.child(
            copy.child(t.line())
                .child(resolve_actions(s, t, path, busy).padding(10.0)),
        );
    }
    column(narrow)
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(scroll("conflict-body").child(body))
}

/// "Keep current" and "Use copy" for one conflict copy.
pub(crate) fn resolve_actions(s: &WebAppState, t: Theme, path: &str, busy: bool) -> El {
    let keep = path.to_owned();
    let use_copy = path.to_owned();
    row()
        .w_full()
        .gap(8.0)
        .child(
            t.enabled(
                t.button(
                    &format!("keep:{path}"),
                    None,
                    s.t("Keep current", "Conservar actual"),
                )
                .w(0.0)
                .grow(1.0)
                .on_press_tx(move |s: &mut WebAppState, tx: &mut Tx| {
                    s.resolve(keep.clone(), false, tx)
                }),
                !busy,
            ),
        )
        .child(
            t.enabled(
                t.button(&format!("use:{path}"), None, s.t("Use copy", "Usar copia"))
                    .w(0.0)
                    .grow(1.0)
                    .on_press_tx(move |s: &mut WebAppState, tx: &mut Tx| {
                        s.resolve(use_copy.clone(), true, tx)
                    }),
                !busy,
            ),
        )
}
