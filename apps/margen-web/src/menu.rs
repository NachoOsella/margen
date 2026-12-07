//! The account and settings popover: vault, sync, conflicts, appearance, language, sign out.

use rune::{El, TextStyle, Tx, col, el, icon, row, text};

use crate::{
    WebAppState,
    engine::{Action, Issue},
    icons,
    theme::{RADIUS, RADIUS_LG, TNUM, Theme},
    workspace::{resolve_actions, sync_status},
};

pub(crate) fn view(s: &WebAppState, t: Theme, narrow: bool, top: f32) -> El {
    let discard_pending = s.issue == Some(Issue::PendingSignOut) && s.sync_status.pending > 0;
    let sign_out = if discard_pending {
        s.t(
            "Discard unsynced changes and sign out",
            "Descartar cambios sin sincronizar y cerrar sesión",
        )
    } else {
        s.t("Sign out", "Cerrar sesión")
    };
    let panel = col()
        .key("settings")
        .role("dialog")
        .label(s.t("Settings", "Ajustes"))
        .modal_tx(true, |s: &mut WebAppState, tx: &mut Tx| {
            s.menu_open = false;
            tx.focus("menu", false);
        })
        .w_full()
        .max_w(340.0)
        .radius(RADIUS_LG)
        .fill(t.elevated)
        .border(1.0, t.line)
        .box_shadow(t.elevation(16.0, 40.0))
        .clip_rounded(RADIUS_LG)
        .child(vault(s, t))
        .child(t.line())
        .child(preferences(s, t).padding(16.0))
        .child(t.line())
        .child(
            col().w_full().padding(8.0).child(
                t.enabled(
                    t.tactile(
                        row()
                            .key(if discard_pending {
                                "discard-sign-out"
                            } else {
                                "sign-out"
                            })
                            .role("button")
                            .label(sign_out)
                            .w_full()
                            .h(44.0)
                            .px(10.0)
                            .gap(12.0)
                            .center_y()
                            .radius(RADIUS - 2.0)
                            .child(icon(&icons::LOG_OUT, 18.0).color(t.coral))
                            .child(
                                text(sign_out)
                                    .font(TextStyle::new(14.0, 600.0))
                                    .color(t.coral),
                            ),
                    )
                    .on_press_tx(move |s: &mut WebAppState, tx| s.sign_out(discard_pending, tx)),
                    s.draft.is_none() && s.local_action.is_none(),
                ),
            ),
        );
    let layer = col()
        .key("settings-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(t.scrim)
        .pt(top + if narrow { 60.0 } else { 64.0 });
    if narrow {
        layer.px(12.0).items_end().child(panel)
    } else {
        layer.pl(12.0).items_start().child(panel.ml(0.0))
    }
}

fn vault(s: &WebAppState, t: Theme) -> El {
    let (status, dot) = sync_status(s, t);
    let synced = s.sync_status.last_synced.map(|at| ago(s, at));
    let mut detail = status;
    if let Some(synced) = synced {
        detail.push_str(" · ");
        detail.push_str(&synced);
    }
    let mut out = col()
        .w_full()
        .padding(16.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    el().size(36.0, 36.0)
                        .center()
                        .radius(RADIUS)
                        .fill(t.accent_soft)
                        .child(icon(&icons::REPO, 18.0).color(t.accent)),
                )
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .gap(3.0)
                        .child(
                            text(s.sync_status.repo.clone())
                                .font(TextStyle::new(15.0, 650.0))
                                .color(t.ink)
                                .truncate()
                                .w_full(),
                        )
                        .child(
                            row()
                                .gap(5.0)
                                .center_y()
                                .child(icon(&icons::BRANCH, 13.0).color(t.faint))
                                .child(
                                    text(s.sync_status.branch.clone())
                                        .font(TextStyle::new(12.0, 500.0))
                                        .color(t.muted)
                                        .truncate(),
                                ),
                        ),
                ),
        )
        .child(
            t.enabled(
                t.tactile(
                    row()
                        .key("menu-sync")
                        .role("button")
                        .label(s.t("Sync now", "Sincronizar ahora"))
                        .w_full()
                        .h(48.0)
                        .px(12.0)
                        .gap(12.0)
                        .center_y()
                        .radius(RADIUS)
                        .fill(t.surface)
                        .border(1.0, t.line)
                        .press_scale(0.99)
                        .child(icon(&icons::SYNC, 17.0).color(t.ink))
                        .child(
                            col()
                                .w(0.0)
                                .grow(1.0)
                                .gap(2.0)
                                .child(
                                    text(s.t("Sync now", "Sincronizar ahora"))
                                        .font(TextStyle::new(14.0, 600.0))
                                        .color(t.ink),
                                )
                                .child(
                                    text(detail)
                                        .font(TextStyle::new(12.0, 400.0).features(TNUM))
                                        .color(t.muted)
                                        .truncate(),
                                ),
                        )
                        .child(el().w(7.0).h(7.0).radius(3.5).fill(dot)),
                )
                .on_press_tx(|s: &mut WebAppState, tx| s.sync(tx)),
                !s.syncing && s.local_action != Some(Action::SignOut),
            ),
        );
    let busy = s.local_action.is_some() || s.draft.is_some();
    for path in &s.sync_status.conflicts {
        out = out.child(
            col()
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(RADIUS)
                .fill(t.hard.surface)
                .border(1.0, t.hard.border)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::ALERT, 15.0).color(t.hard.ink))
                        .child(
                            text(path.clone())
                                .font(TextStyle::new(13.0, 600.0))
                                .color(t.hard.ink)
                                .w(0.0)
                                .grow(1.0)
                                .truncate(),
                        ),
                )
                .child(resolve_actions(s, t, path, busy)),
        );
    }
    out
}

fn preferences(s: &WebAppState, t: Theme) -> El {
    let label = |glyph, value: &str| {
        row()
            .gap(6.0)
            .center_y()
            .child(icon(glyph, 13.0).color(t.faint))
            .child(
                text(value.to_owned())
                    .font(TextStyle::new(12.0, 600.0))
                    .color(t.muted),
            )
    };
    col()
        .w_full()
        .gap(10.0)
        .child(label(&icons::SUN, s.t("Appearance", "Apariencia")))
        .child(appearance(s, t))
        .child(label(&icons::GLOBE, s.t("Language", "Idioma")).pt(4.0))
        .child(language(s, t))
}

/// Dark and Light, as one segmented control.
pub(crate) fn appearance(s: &WebAppState, t: Theme) -> El {
    t.segmented()
        .label(s.t("Appearance", "Apariencia"))
        .child(
            t.segment(
                "theme-dark",
                Some(&icons::MOON),
                s.t("Dark", "Oscuro"),
                !s.light,
            )
            .on_press(|s: &mut WebAppState| {
                if s.light {
                    s.toggle_theme();
                }
            }),
        )
        .child(
            t.segment(
                "theme-light",
                Some(&icons::SUN),
                s.t("Light", "Claro"),
                s.light,
            )
            .on_press(|s: &mut WebAppState| {
                if !s.light {
                    s.toggle_theme();
                }
            }),
        )
}

/// English and Spanish, as one segmented control.
pub(crate) fn language(s: &WebAppState, t: Theme) -> El {
    t.segmented()
        .label(s.t("Language", "Idioma"))
        .child(
            t.segment("lang-en", None, "English", !s.spanish)
                .on_press(|s: &mut WebAppState| {
                    if s.spanish {
                        s.toggle_language();
                    }
                }),
        )
        .child(
            t.segment("lang-es", None, "Español", s.spanish)
                .on_press(|s: &mut WebAppState| {
                    if !s.spanish {
                        s.toggle_language();
                    }
                }),
        )
}

/// How long ago `at` was, such as "5 min ago", in the interface language.
fn ago(s: &WebAppState, at: i64) -> String {
    let minutes = (core_web::clock::now_unix_secs() - at).max(0) / 60;
    let amount = match minutes {
        0 => return s.t("just now", "justo ahora").to_owned(),
        1..60 => format!("{minutes} min"),
        60..1440 => format!("{} h", minutes / 60),
        _ => format!("{} d", minutes / 1440),
    };
    if s.spanish {
        format!("hace {amount}")
    } else {
        format!("{amount} ago")
    }
}
