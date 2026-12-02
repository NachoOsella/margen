use rune::{El, TextEdit, TextStyle, col, el, row, text, text_input};

use crate::{
    WebAppState,
    engine::Issue,
    theme::{Theme, scroll},
};

pub(crate) fn signin(s: &WebAppState, t: Theme) -> El {
    let brand = col()
        .w_full()
        .gap(9.0)
        .child(el().w(28.0).h(2.0).fill(t.accent))
        .child(t.title("Margen Web"))
        .child(t.caption(s.t(
            "Connect your private GitHub vault.",
            "Conecta tu bóveda privada de GitHub.",
        )));
    let mut form = col()
        .w_full()
        .max_w(430.0)
        .gap(18.0)
        .px(24.0)
        .pb(36.0)
        .child(brand);
    if s.gpu_fallback {
        form = form.child(
            t.caption(s.t(
                "Graphics acceleration unavailable. Using software rendering.",
                "Aceleración gráfica no disponible. Se usa renderizado por software.",
            ))
            .role("status"),
        );
    }
    if s.connecting {
        form = form.child(
            t.caption(s.t("Connecting…", "Conectando…"))
                .role("status")
                .key("connecting"),
        );
    } else {
        if let Some(issue) = s.issue {
            form = form.child(issue_view(s, t, issue));
        }
        form = form
            .child(
                col()
                    .w_full()
                    .gap(12.0)
                    .child(field(
                        t,
                        "repo",
                        s.t("Repository", "Repositorio"),
                        "owner/name",
                        &s.repo,
                        |s| &mut s.repo,
                    ))
                    .child(field(
                        t,
                        "branch",
                        s.t("Branch", "Rama"),
                        "main",
                        &s.branch,
                        |s| &mut s.branch,
                    ))
                    .child(field(t, "token", "Token", "", &s.token, |s| &mut s.token)),
            )
            .child(
                t.primary("connect", s.t("Connect", "Conectar"))
                    .w_full()
                    .on_press_tx(|s: &mut WebAppState, tx| s.connect(tx)),
            )
            .child(
                t.item(
                    "create-token",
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
            );
    }
    col()
        .key("signin")
        .w_full()
        .grow(1.0)
        .shrink()
        .child(
            row()
                .w_full()
                .justify_end()
                .px(12.0)
                .child(preferences(s, t)),
        )
        .child(scroll("signin-body").child(col().w_full().items_center().pt(48.0).child(form)))
}

fn field(
    t: Theme,
    key: &str,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    accessor: fn(&mut WebAppState) -> &mut TextEdit,
) -> El {
    col()
        .w_full()
        .gap(5.0)
        .child(text(label).font(TextStyle::new(13.0, 600.0)).color(t.ink))
        .child(
            text_input(edit, TextStyle::new(16.0, 400.0))
                .key(key)
                .label(label)
                .placeholder(placeholder, t.muted)
                .single_line()
                .w_full()
                .h(48.0)
                .padding(12.0)
                .color(t.ink)
                .fill(t.surface)
                .border(1.0, t.line)
                .radius(4.0)
                .focus_ring(2.0, -2.0, t.accent)
                .on_edit(accessor)
                .on_submit(|s: &mut WebAppState, tx| s.connect(tx)),
        )
}

pub(crate) fn preferences(s: &WebAppState, t: Theme) -> El {
    let theme = if s.light {
        s.t("Dark", "Oscuro")
    } else {
        s.t("Light", "Claro")
    };
    let language = s.t("ES", "EN");
    row()
        .center_y()
        .child(
            t.item("theme", theme)
                .on_press(|s: &mut WebAppState| s.toggle_theme()),
        )
        .child(
            t.item("language", language)
                .label(s.t("Cambiar a español", "Switch to English"))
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
    col()
        .w_full()
        .px(12.0)
        .py(8.0)
        .border_sides([0.0, 0.0, 0.0, 2.0], t.alert)
        .fill(t.surface)
        .child(
            text(message)
                .font(TextStyle::new(13.0, 400.0))
                .color(t.alert)
                .w_full()
                .wrap()
                .key("error")
                .role("alert"),
        )
}
