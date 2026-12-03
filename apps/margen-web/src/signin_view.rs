use rune::{El, Icon, TextEdit, TextStyle, col, el, icon, row, text, text_input};

use crate::{
    WebAppState,
    engine::Issue,
    icons,
    theme::{RADIUS, RADIUS_LG, Theme, scroll},
};

pub(crate) fn signin(s: &WebAppState, t: Theme, bottom: f32) -> El {
    let brand = col()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            el().size(52.0, 52.0)
                .center()
                .radius(RADIUS_LG)
                .fill(t.accent_soft)
                .border(1.0, t.accent.alpha(0.28))
                .child(icon(&icons::BRAND, 26.0).color(t.accent)),
        )
        .child(
            text("Margen")
                .font(TextStyle::new(28.0, 700.0).tracking(-0.6))
                .color(t.ink)
                .pt(6.0)
                .role("heading")
                .level(1),
        )
        .child(
            text(s.t(
                "Read, edit and study your private GitHub vault.",
                "Lee, edita y estudia tu bóveda privada de GitHub.",
            ))
            .font(TextStyle::new(14.0, 400.0).lh(20.0))
            .color(t.muted)
            .wrap()
            .align(rune::Align::Center)
            .w_full(),
        );
    let mut card = col()
        .key("signin-card")
        .w_full()
        .max_w(400.0)
        .padding(24.0)
        .gap(20.0)
        .radius(RADIUS_LG + 4.0)
        .fill(t.elevated)
        .border(1.0, t.line)
        .box_shadow(t.elevation(12.0, 36.0))
        .child(brand);
    if s.gpu_fallback {
        card = card.child(
            t.caption(s.t(
                "Graphics acceleration unavailable. Using software rendering.",
                "Aceleración gráfica no disponible. Se usa renderizado por software.",
            ))
            .role("status"),
        );
    }
    if s.connecting {
        card = card.child(
            col()
                .w_full()
                .items_center()
                .gap(12.0)
                .py(24.0)
                .child(icon(&icons::SYNC, 22.0).color(t.accent))
                .child(
                    text(s.t("Connecting…", "Conectando…"))
                        .font(TextStyle::new(14.0, 500.0))
                        .color(t.muted)
                        .role("status")
                        .key("connecting"),
                ),
        );
    } else {
        if let Some(issue) = s.issue {
            card = card.child(issue_view(s, t, issue));
        }
        card = card
            .child(
                col()
                    .w_full()
                    .gap(14.0)
                    .child(field(
                        t,
                        "repo",
                        &icons::REPO,
                        s.t("Repository", "Repositorio"),
                        "owner/name",
                        &s.repo,
                        |s| &mut s.repo,
                    ))
                    .child(field(
                        t,
                        "branch",
                        &icons::BRANCH,
                        s.t("Branch", "Rama"),
                        "main",
                        &s.branch,
                        |s| &mut s.branch,
                    ))
                    .child(field(
                        t,
                        "token",
                        &icons::KEY,
                        "Token",
                        "github_pat_…",
                        &s.token,
                        |s| &mut s.token,
                    )),
            )
            .child(
                t.primary("connect", None, s.t("Connect", "Conectar"))
                    .w_full()
                    .on_press_tx(|s: &mut WebAppState, tx| s.connect(tx)),
            )
            .child(t.line())
            .child(
                col()
                    .w_full()
                    .gap(10.0)
                    .child(
                        t.ghost(
                            "create-token",
                            Some(&icons::EXTERNAL),
                            s.t("Create fine-grained token", "Crear token de grano fino"),
                        )
                        .role("link")
                        .w_full()
                        .on_press_tx(|_: &mut WebAppState, tx| {
                            let url = "https://github.com/settings/personal-access-tokens/new";
                            #[cfg(target_arch = "wasm32")]
                            {
                                let _ = tx;
                                let _ = rune::web::open_url(url);
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                let _ = tx.open_url(url);
                            }
                        }),
                    )
                    .child(
                        text(s.t(
                            "Or scan the pairing code from Margen on your desktop.",
                            "O escanea el código de vinculación de Margen en tu escritorio.",
                        ))
                        .font(TextStyle::new(12.0, 400.0).lh(17.0))
                        .color(t.faint)
                        .wrap()
                        .align(rune::Align::Center)
                        .w_full(),
                    ),
            );
    }
    col()
        .key("signin")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .pb(bottom)
        .child(
            row()
                .w_full()
                .h(56.0)
                .px(8.0)
                .justify_end()
                .center_y()
                .child(preferences(s, t)),
        )
        .child(
            scroll("signin-body").child(
                col()
                    .w_full()
                    .items_center()
                    .px(16.0)
                    .pt(if s.narrow { 12.0 } else { 56.0 })
                    .pb(32.0)
                    .child(card),
            ),
        )
}

fn field(
    t: Theme,
    key: &str,
    glyph: &'static Icon,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    accessor: fn(&mut WebAppState) -> &mut TextEdit,
) -> El {
    col()
        .w_full()
        .gap(7.0)
        .child(text(label).font(TextStyle::new(13.0, 600.0)).color(t.muted))
        .child(
            t.field_frame(
                Some(glyph),
                text_input(edit, TextStyle::new(15.0, 400.0))
                    .key(key)
                    .label(label)
                    .placeholder(placeholder, t.faint)
                    .single_line()
                    .h(46.0)
                    .padding(10.0)
                    .color(t.ink)
                    .caret(t.accent, t.accent_soft)
                    .no_focus_ring()
                    .on_edit(accessor)
                    .on_submit(|s: &mut WebAppState, tx| s.connect(tx)),
                48.0,
            ),
        )
}

/// Icon-only appearance and language toggles for the sign-in screen.
pub(crate) fn preferences(s: &WebAppState, t: Theme) -> El {
    let (glyph, theme) = if s.light {
        (&icons::MOON, s.t("Dark", "Oscuro"))
    } else {
        (&icons::SUN, s.t("Light", "Claro"))
    };
    row()
        .center_y()
        .gap(2.0)
        .child(
            t.icon_button("theme", glyph, theme)
                .on_press(|s: &mut WebAppState| s.toggle_theme()),
        )
        .child(
            t.tactile(
                row()
                    .key("language")
                    .role("button")
                    .label(s.t("Cambiar a español", "Switch to English"))
                    .h(44.0)
                    .px(12.0)
                    .gap(6.0)
                    .center_y()
                    .radius(RADIUS)
                    .press_scale(0.96)
                    .child(icon(&icons::GLOBE, 18.0).color(t.muted))
                    .child(
                        text(s.t("ES", "EN"))
                            .font(TextStyle::new(13.0, 650.0))
                            .color(t.muted),
                    ),
            )
            .on_press(|s: &mut WebAppState| s.toggle_language()),
        )
}

pub(crate) fn issue_view(s: &WebAppState, t: Theme, issue: Issue) -> El {
    let message = match issue {
        Issue::Fields => s.t(
            "Enter a repository, branch, and token.",
            "Introduce el repositorio, la rama y el token.",
        ),
        Issue::Coordinates => s.t(
            "Check the repository (owner/name) and branch.",
            "Revisa el repositorio (propietario/nombre) y la rama.",
        ),
        #[cfg(any(target_arch = "wasm32", test))]
        Issue::Pairing => s.t(
            "This pairing link is invalid.",
            "Este enlace de vinculación no es válido.",
        ),
        Issue::OtherVault => s.t(
            "Sign out before pairing a different vault.",
            "Cierra sesión antes de vincular otra bóveda.",
        ),
        Issue::Denied => s.t(
            "Check the branch and the token’s repository access.",
            "Revisa la rama y el acceso del token al repositorio.",
        ),
        Issue::Public => s.t("Use a private repository.", "Usa un repositorio privado."),
        Issue::Offline => s.t(
            "Cannot reach GitHub. Try again when online.",
            "No se puede conectar con GitHub. Vuelve a intentarlo cuando tengas conexión.",
        ),
        Issue::Sync => s.t(
            "Sync failed. Try again.",
            "No se pudo sincronizar. Vuelve a intentarlo.",
        ),
        Issue::Cache => s.t(
            "Could not access browser storage. Try again.",
            "No se pudo acceder al almacenamiento del navegador. Vuelve a intentarlo.",
        ),
        Issue::Changed => s.t(
            "The note changed during editing. Copy your draft before reopening it.",
            "La nota cambió durante la edición. Copia tu borrador antes de volver a abrirla.",
        ),
    };
    t.banner(message)
}
