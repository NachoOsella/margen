//! Sign-in: GitHub sign-in with its disclosure, the private repository picker and review step,
//! and the fine-grained token form as the fallback.

use core_web::WebRepoItem;
use rune::{El, Icon, TextEdit, TextStyle, Tx, col, el, icon, row, text, text_input};

use crate::{
    WebAppState,
    engine::Issue,
    icons,
    oauth::{AuthBusy, PICKER_ROWS, Service, SwitchIntent},
    theme::{RADIUS, RADIUS_LG, Theme, scroll},
};

type Submit = fn(&mut WebAppState, &mut Tx);

pub(crate) fn signin(s: &WebAppState, t: Theme, bottom: f32) -> El {
    let signed_in = s.auth.user.is_some() && !s.connecting && s.auth.redirect.is_none();
    let mut card = col()
        .key("signin-card")
        .w_full()
        .max_w(if signed_in { 480.0 } else { 420.0 })
        .padding(if s.narrow { 20.0 } else { 28.0 })
        .gap(20.0)
        .radius(RADIUS_LG + 4.0)
        .fill(t.elevated)
        .border(1.0, t.line)
        .box_shadow(t.elevation(12.0, 36.0));
    if !signed_in {
        card = card.child(brand(s, t));
    }
    if s.gpu_fallback {
        card = card.child(
            t.caption(s.t(
                "Graphics acceleration unavailable. Using software rendering.",
                "Aceleración gráfica no disponible. Se usa renderizado por software.",
            ))
            .role("status"),
        );
    }
    if s.connecting || s.auth.redirect.is_some() {
        let (key, label) = if s.connecting {
            ("connecting", s.t("Connecting…", "Conectando…"))
        } else {
            ("redirecting", s.t("Opening GitHub…", "Abriendo GitHub…"))
        };
        card = card.child(
            col()
                .w_full()
                .items_center()
                .gap(12.0)
                .py(24.0)
                .child(icon(&icons::SYNC, 22.0).color(t.accent))
                .child(
                    text(label)
                        .font(TextStyle::new(14.0, 500.0))
                        .color(t.muted)
                        .role("status")
                        .key(key),
                ),
        );
    } else {
        if let Some(issue) = s.issue {
            card = card.child(issue_view(s, t, issue));
        }
        card = if signed_in && s.auth.review {
            review_step(s, t, card)
        } else if signed_in {
            picker(s, t, card)
        } else {
            welcome(s, t, card)
        };
    }
    let mut top = row().w_full().h(56.0).px(8.0).justify_end().center_y();
    if s.connected && s.auth.choosing {
        top = top.child(
            t.ghost(
                "oauth-cancel",
                Some(&icons::ARROW_LEFT),
                s.t("Back to vault", "Volver a la bóveda"),
            )
            .on_press(|s: &mut WebAppState| s.cancel_choosing()),
        );
        top = top.child(el().w(0.0).grow(1.0));
    }
    col()
        .key("signin")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .pb(bottom)
        .child(top.child(preferences(s, t)))
        .child(
            scroll("signin-body").child(
                col()
                    .w_full()
                    .items_center()
                    .px(16.0)
                    .pt(if s.narrow { 12.0 } else { 48.0 })
                    .pb(32.0)
                    .child(card),
            ),
        )
}

fn brand(s: &WebAppState, t: Theme) -> El {
    col()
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
                "Your notes and reviews, synced with a private GitHub repository.",
                "Tus notas y repasos, sincronizados con un repositorio privado de GitHub.",
            ))
            .font(TextStyle::new(14.0, 400.0).lh(20.0))
            .color(t.muted)
            .wrap()
            .align(rune::Align::Center)
            .w_full(),
        )
}

/// The first screen: what GitHub will be asked for, the sign-in button, and the token fallback.
fn welcome(s: &WebAppState, t: Theme, mut card: El) -> El {
    let available = s.auth.service != Service::Unavailable;
    if available {
        let starting = s.auth.busy == Some(AuthBusy::Start);
        card = card.child(disclosure(s, t)).child(
            t.enabled(
                t.primary(
                    "oauth-sign-in",
                    Some(&icons::GITHUB),
                    if starting {
                        s.t("Opening GitHub…", "Abriendo GitHub…")
                    } else {
                        s.t("Sign in with GitHub", "Iniciar sesión con GitHub")
                    },
                )
                .w_full()
                .on_press_tx(|s: &mut WebAppState, tx| s.sign_in_with_github(tx)),
                s.auth.busy.is_none(),
            ),
        );
    } else {
        card = card.child(info(
            t,
            "oauth-unavailable",
            &icons::KEY,
            s.t(
                "GitHub sign-in isn’t available at this address",
                "El inicio de sesión con GitHub no está disponible en esta dirección",
            ),
            s.t(
                "Connect with a fine-grained token or the pairing QR from Margen on your desktop.",
                "Conéctate con un token granular o con el QR de vinculación de Margen de escritorio.",
            ),
        ));
    }
    let open = s.auth.token_form || !available;
    if available {
        card = card.child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(t.line().w(0.0).grow(1.0))
                .child(
                    text(s.t("or", "o"))
                        .font(TextStyle::new(12.0, 500.0))
                        .color(t.faint),
                )
                .child(t.line().w(0.0).grow(1.0)),
        );
        card = card.child(
            t.ghost(
                "token-toggle",
                Some(if open {
                    &icons::CHEVRON_DOWN
                } else {
                    &icons::CHEVRON_RIGHT
                }),
                s.t("Use a fine-grained token instead", "Usar un token granular"),
            )
            .expanded(open)
            .w_full()
            .on_press_tx(|s: &mut WebAppState, tx| {
                s.auth.token_form = !s.auth.token_form;
                if s.auth.token_form {
                    tx.focus_when_shown("repo", false);
                }
            }),
        );
    }
    if open {
        card = card.child(token_form(s, t));
    }
    card
}

/// The pre-consent disclosure: the `repo` scope is broad, and the token stays on the server.
fn disclosure(s: &WebAppState, t: Theme) -> El {
    let point = |glyph: &'static Icon, title: &str, body: &str| {
        row()
            .w_full()
            .gap(12.0)
            .items_start()
            .child(
                el().size(30.0, 30.0)
                    .center()
                    .radius(RADIUS)
                    .fill(t.accent_soft)
                    .child(icon(glyph, 16.0).color(t.accent)),
            )
            .child(
                col()
                    .w(0.0)
                    .grow(1.0)
                    .gap(3.0)
                    .child(
                        text(title.to_owned())
                            .font(TextStyle::new(13.0, 650.0).lh(18.0))
                            .color(t.ink)
                            .wrap()
                            .w_full(),
                    )
                    .child(
                        text(body.to_owned())
                            .font(TextStyle::new(12.5, 400.0).lh(18.0))
                            .color(t.muted)
                            .wrap()
                            .w_full(),
                    ),
            )
    };
    col()
        .key("oauth-disclosure")
        .role("note")
        .w_full()
        .gap(14.0)
        .padding(16.0)
        .radius(RADIUS + 2.0)
        .fill(t.surface)
        .border(1.0, t.line)
        .child(point(
            &icons::SHIELD,
            s.t(
                "GitHub asks for the repo scope",
                "GitHub pedirá el permiso repo",
            ),
            s.t(
                "It covers every repository your account can reach, private ones included. Margen only opens the one you choose next.",
                "Abarca todos los repositorios a los que accede tu cuenta, también los privados. Margen solo abre el que elijas después.",
            ),
        ))
        .child(point(
            &icons::LOCK,
            s.t(
                "Your GitHub token never reaches this browser",
                "Tu token de GitHub nunca llega a este navegador",
            ),
            s.t(
                "It stays encrypted in Margen’s session service. This page and its IndexedDB storage only hold a session cookie and your cached notes.",
                "Se guarda cifrado en el servicio de sesión de Margen. Esta página y su almacenamiento IndexedDB solo guardan una cookie de sesión y tus notas en caché.",
            ),
        ))
        .child(point(
            &icons::KEY,
            s.t(
                "Prefer access to one repository only?",
                "¿Prefieres dar acceso a un solo repositorio?",
            ),
            s.t(
                "Use a fine-grained token below instead.",
                "Usa un token granular más abajo.",
            ),
        ))
}

/// The manual token form and QR pairing hint, unchanged from the token-only client.
fn token_form(s: &WebAppState, t: Theme) -> El {
    let connect: Submit = |s, tx| s.connect(tx);
    col()
        .key("token-form")
        .w_full()
        .gap(14.0)
        .child(t.caption(s.t(
            "Paired from desktop? Scan the pairing QR in Margen on your desktop. Or enter a fine-grained token with Contents read and write access to your vault repository only.",
            "¿Vinculas desde el escritorio? Escanea el QR de vinculación en Margen de escritorio. O introduce un token granular con acceso de lectura y escritura a Contents solo en el repositorio de tu bóveda.",
        )))
        .child(field(
            t,
            "repo",
            Some(&icons::REPO),
            s.t("Repository", "Repositorio"),
            "owner/name",
            &s.repo,
            |s| &mut s.repo,
            connect,
        ))
        .child(field(
            t,
            "branch",
            Some(&icons::BRANCH),
            s.t("Branch", "Rama"),
            "main",
            &s.branch,
            |s| &mut s.branch,
            connect,
        ))
        .child(field(
            t,
            "token",
            Some(&icons::KEY),
            s.t("GitHub token", "Token de GitHub"),
            "github_pat_…",
            &s.token,
            |s| &mut s.token,
            connect,
        ))
        .child(
            t.button("connect", None, s.t("Connect with token", "Conectar con token"))
                .w_full()
                .h(46.0)
                .on_press_tx(|s: &mut WebAppState, tx| s.connect(tx)),
        )
        .child(
            t.ghost(
                "create-token",
                Some(&icons::EXTERNAL),
                s.t("Create fine-grained token", "Crear token granular"),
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
}

/// The signed-in account, with Switch account.
fn account(s: &WebAppState, t: Theme) -> El {
    let login = s
        .auth
        .user
        .as_ref()
        .map(|user| format!("@{}", user.login))
        .unwrap_or_default();
    row()
        .key("oauth-account")
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            el().size(40.0, 40.0)
                .center()
                .radius(20.0)
                .fill(t.accent_soft)
                .child(icon(&icons::GITHUB, 20.0).color(t.accent)),
        )
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(2.0)
                .child(
                    text(s.t("Signed in as", "Sesión iniciada como"))
                        .font(TextStyle::new(12.0, 500.0))
                        .color(t.faint),
                )
                .child(
                    text(login)
                        .font(TextStyle::new(15.0, 650.0))
                        .color(t.ink)
                        .truncate()
                        .w_full(),
                ),
        )
        .child(
            t.enabled(
                t.ghost(
                    "oauth-switch-account",
                    Some(&icons::SWITCH),
                    s.t("Switch account", "Cambiar de cuenta"),
                )
                .on_press_tx(|s: &mut WebAppState, tx| s.request_switch(SwitchIntent::Account, tx)),
                s.auth.busy.is_none(),
            ),
        )
}

/// After sign-in: search the account's private repositories, create one, or set the branch.
fn picker(s: &WebAppState, t: Theme, card: El) -> El {
    let none: Submit = |_, _| {};
    let mut card = card
        .child(account(s, t))
        .child(t.line())
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    text(s.t(
                        "Choose a private repository",
                        "Elige un repositorio privado",
                    ))
                    .font(TextStyle::new(20.0, 700.0).tracking(-0.3))
                    .color(t.ink)
                    .wrap()
                    .w_full()
                    .role("heading")
                    .level(1),
                )
                .child(t.caption(s.t(
                    "Margen syncs your notes and reviews with this repository only.",
                    "Margen sincroniza tus notas y repasos solo con este repositorio.",
                ))),
        )
        .child(field(
            t,
            "repo-search",
            Some(&icons::SEARCH),
            s.t("Search repositories", "Buscar repositorios"),
            s.t("Filter by name", "Filtrar por nombre"),
            &s.auth.filter,
            |s| &mut s.auth.filter,
            none,
        ));
    card = card.child(repo_list(s, t));
    card = card.child(create_drawer(s, t)).child(advanced(s, t));
    let selected = s.auth.selected.as_ref().map(|repo| repo.full_name.clone());
    card.child(
        t.enabled(
            t.primary(
                "oauth-review",
                None,
                &match selected {
                    Some(name) => format!("{} {name}", s.t("Review", "Revisar")),
                    None => s
                        .t("Select a repository", "Selecciona un repositorio")
                        .to_owned(),
                },
            )
            .w_full()
            .on_press_tx(|s: &mut WebAppState, tx| s.review_target(tx)),
            s.can_review(),
        ),
    )
}

fn repo_list(s: &WebAppState, t: Theme) -> El {
    let mut list = col()
        .key("repo-list")
        .role("radiogroup")
        .label(s.t("Private repositories", "Repositorios privados"))
        .w_full()
        .gap(6.0);
    let Some(repos) = &s.auth.repos else {
        let label = if s.auth.busy == Some(AuthBusy::Repos) {
            s.t("Loading repositories…", "Cargando repositorios…")
        } else {
            s.t(
                "Repositories haven’t loaded.",
                "Los repositorios no se han cargado.",
            )
        };
        list = list.child(t.caption(label).role("status").key("repos-loading"));
        if s.auth.busy.is_none() {
            list = list.child(
                t.button(
                    "repos-retry",
                    Some(&icons::SYNC),
                    s.t("Retry", "Reintentar"),
                )
                .on_press_tx(|s: &mut WebAppState, tx| s.load_repos(tx)),
            );
        }
        return list;
    };
    let matches = s.auth.matches();
    if matches.is_empty() {
        list = list.child(
            t.caption(if repos.repos.is_empty() {
                s.t(
                    "No private repositories yet. Create one below.",
                    "Aún no hay repositorios privados. Crea uno abajo.",
                )
            } else {
                s.t(
                    "No private repositories match.",
                    "Ningún repositorio privado coincide.",
                )
            })
            .key("repos-empty"),
        );
    }
    let selected = s.auth.selected.as_ref().map(|repo| repo.full_name.as_str());
    for repo in matches.iter().take(PICKER_ROWS) {
        list = list.child(repo_row(
            s,
            t,
            repo,
            selected == Some(repo.full_name.as_str()),
        ));
    }
    if matches.len() > PICKER_ROWS {
        list = list.child(t.caption(format!(
            "{} {}",
            matches.len() - PICKER_ROWS,
            s.t(
                "more — refine the search to see them.",
                "más; afina la búsqueda para verlos.",
            )
        )));
    }
    let hidden = repos.skipped_public + repos.skipped_archived;
    if hidden > 0 {
        list = list.child(
            t.caption(if s.spanish {
                format!(
                    "Solo se muestran repositorios privados: se ocultan {} públicos y {} archivados.",
                    repos.skipped_public, repos.skipped_archived
                )
            } else {
                format!(
                    "Only private repositories are shown: {} public and {} archived are hidden.",
                    repos.skipped_public, repos.skipped_archived
                )
            })
            .key("repos-hidden")
            .pt(4.0),
        );
    }
    if repos.org_restricted {
        list = list.child(info(
            t,
            "repos-org-restricted",
            &icons::ALERT,
            s.t(
                "Some organizations restrict OAuth apps",
                "Algunas organizaciones restringen las apps OAuth",
            ),
            s.t(
                "Their repositories are missing until an owner approves Margen on GitHub.",
                "Sus repositorios no aparecen hasta que un propietario apruebe Margen en GitHub.",
            ),
        ));
    }
    list
}

fn repo_row(s: &WebAppState, t: Theme, repo: &WebRepoItem, selected: bool) -> El {
    let name = repo.full_name.clone();
    let tint = if selected { t.accent } else { t.faint };
    let mut out = row()
        .key(format!("repo:{}", repo.full_name))
        .role("radio")
        .label(repo.full_name.clone())
        .checked(selected)
        .w_full()
        .min_h(54.0)
        .px(12.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .radius(RADIUS)
        .fill(if selected { t.accent_soft } else { t.surface })
        .border(
            1.0,
            if selected {
                t.accent.alpha(0.55)
            } else {
                t.line
            },
        )
        .child(icon(&icons::LOCK, 16.0).color(tint))
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(3.0)
                .child(
                    text(repo.full_name.clone())
                        .font(TextStyle::new(14.0, 600.0))
                        .color(t.ink)
                        .truncate()
                        .w_full(),
                )
                .child(
                    row()
                        .gap(5.0)
                        .center_y()
                        .child(icon(&icons::BRANCH, 12.0).color(t.faint))
                        .child(
                            text(repo.default_branch.clone())
                                .font(TextStyle::new(12.0, 500.0))
                                .color(t.muted)
                                .truncate(),
                        ),
                ),
        );
    if !repo.can_push {
        out = out.child(
            text(s.t("Read-only", "Solo lectura"))
                .font(TextStyle::new(11.0, 650.0))
                .color(t.hard.ink)
                .px(8.0)
                .py(3.0)
                .radius(RADIUS - 2.0)
                .fill(t.hard.surface)
                .border(1.0, t.hard.border)
                .key(format!("read-only:{}", repo.full_name)),
        );
    } else if selected {
        out = out.child(icon(&icons::CHECK, 18.0).color(t.accent));
    }
    let out = if repo.can_push {
        t.tactile(out)
            .on_press(move |s: &mut WebAppState| s.select_repo(&name))
    } else {
        out.help(s.t(
            "Your account can’t push to this repository.",
            "Tu cuenta no puede enviar cambios a este repositorio.",
        ))
    };
    t.enabled(out, repo.can_push)
}

fn create_drawer(s: &WebAppState, t: Theme) -> El {
    let open = s.auth.creating;
    let mut out = col().w_full().gap(12.0).child(
        t.button(
            "create-repo-toggle",
            Some(if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::PLUS
            }),
            s.t("Create private repository", "Crear repositorio privado"),
        )
        .expanded(open)
        .w_full()
        .on_press_tx(|s: &mut WebAppState, tx| {
            s.auth.creating = !s.auth.creating;
            if s.auth.creating {
                tx.focus_when_shown("new-repo-name", false);
            }
        }),
    );
    if open {
        let create: Submit = |s, tx| s.create_repo(tx);
        let owner = s
            .auth
            .user
            .as_ref()
            .map(|user| format!("@{}", user.login))
            .unwrap_or_default();
        let busy = s.auth.busy == Some(AuthBusy::Create);
        out = out.child(
            col()
                .key("create-repo-drawer")
                .w_full()
                .gap(12.0)
                .padding(14.0)
                .radius(RADIUS + 2.0)
                .fill(t.surface)
                .border(1.0, t.line)
                .child(field(
                    t,
                    "new-repo-name",
                    Some(&icons::REPO),
                    s.t("Repository name", "Nombre del repositorio"),
                    "margen-vault",
                    &s.auth.new_name,
                    |s| &mut s.auth.new_name,
                    create,
                ))
                .child(field(
                    t,
                    "new-repo-description",
                    None,
                    s.t("Description (optional)", "Descripción (opcional)"),
                    s.t("My Margen notes", "Mis notas de Margen"),
                    &s.auth.new_description,
                    |s| &mut s.auth.new_description,
                    create,
                ))
                .child(t.caption(format!(
                    "{} {owner}. {}",
                    s.t(
                        "Margen creates it as a private repository owned by",
                        "Margen lo crea como repositorio privado de",
                    ),
                    s.t(
                        "Nothing else is created on GitHub.",
                        "No se crea nada más en GitHub.",
                    )
                )))
                .child(
                    t.enabled(
                        t.button(
                            "create-repo",
                            Some(&icons::PLUS),
                            if busy {
                                s.t("Creating…", "Creando…")
                            } else {
                                s.t("Create and select", "Crear y seleccionar")
                            },
                        )
                        .w_full()
                        .on_press_tx(|s: &mut WebAppState, tx| s.create_repo(tx)),
                        s.auth.busy.is_none(),
                    ),
                ),
        );
    }
    out
}

fn advanced(s: &WebAppState, t: Theme) -> El {
    let open = s.auth.advanced;
    let mut out = col().w_full().gap(10.0).child(
        t.ghost(
            "advanced-toggle",
            Some(if open {
                &icons::CHEVRON_DOWN
            } else {
                &icons::CHEVRON_RIGHT
            }),
            s.t("Advanced", "Avanzado"),
        )
        .expanded(open)
        .on_press_tx(|s: &mut WebAppState, tx| {
            s.auth.advanced = !s.auth.advanced;
            if s.auth.advanced {
                tx.focus_when_shown("oauth-branch", false);
            }
        }),
    );
    if open {
        let review: Submit = |s, tx| s.review_target(tx);
        let default = s
            .auth
            .selected
            .as_ref()
            .map(|repo| repo.default_branch.as_str())
            .unwrap_or("");
        out = out
            .child(field(
                t,
                "oauth-branch",
                Some(&icons::BRANCH),
                s.t("Branch", "Rama"),
                default,
                &s.auth.branch,
                |s| &mut s.auth.branch,
                review,
            ))
            .child(t.caption(s.t(
                "Defaults to the repository’s default branch.",
                "Por defecto, la rama principal del repositorio.",
            )));
    }
    out
}

/// The confirmation before anything is linked: account, repository and branch.
fn review_step(s: &WebAppState, t: Theme, card: El) -> El {
    let login = s
        .auth
        .user
        .as_ref()
        .map(|user| format!("@{}", user.login))
        .unwrap_or_default();
    let repo = s
        .auth
        .selected
        .as_ref()
        .map(|repo| repo.full_name.clone())
        .unwrap_or_default();
    let branch = s.auth.branch.text.trim().to_owned();
    let line = |key: &str, glyph: &'static Icon, label: &str, value: String| {
        row()
            .key(key)
            .w_full()
            .min_h(48.0)
            .px(14.0)
            .gap(12.0)
            .center_y()
            .child(icon(glyph, 17.0).color(t.faint))
            .child(
                text(label.to_owned())
                    .font(TextStyle::new(13.0, 500.0))
                    .color(t.muted)
                    .w(104.0),
            )
            .child(
                text(value)
                    .font(TextStyle::new(14.0, 650.0))
                    .color(t.ink)
                    .w(0.0)
                    .grow(1.0)
                    .truncate(),
            )
    };
    card.child(
        col()
            .w_full()
            .gap(4.0)
            .child(
                text(s.t("Review and connect", "Revisa y conecta"))
                    .font(TextStyle::new(20.0, 700.0).tracking(-0.3))
                    .color(t.ink)
                    .role("heading")
                    .level(1),
            )
            .child(t.caption(s.t(
                "Nothing syncs until you connect.",
                "No se sincroniza nada hasta que conectes.",
            ))),
    )
    .child(
        col()
            .key("oauth-review-step")
            .role("group")
            .w_full()
            .radius(RADIUS + 2.0)
            .fill(t.surface)
            .border(1.0, t.line)
            .clip_rounded(RADIUS + 2.0)
            .child(line(
                "review-account",
                &icons::USER,
                s.t("Account", "Cuenta"),
                login,
            ))
            .child(t.line())
            .child(line(
                "review-repo",
                &icons::LOCK,
                s.t("Repository", "Repositorio"),
                repo,
            ))
            .child(t.line())
            .child(line(
                "review-branch",
                &icons::BRANCH,
                s.t("Branch", "Rama"),
                branch,
            )),
    )
    .child(t.caption(s.t(
        "Margen downloads this repository’s notes into this browser and uploads your edits and reviews to it. Notes already in the repository are kept.",
        "Margen descarga las notas de este repositorio en este navegador y le envía tus ediciones y repasos. Las notas que ya estén en el repositorio se conservan.",
    )))
    .child(
        row()
            .w_full()
            .gap(10.0)
            .child(
                t.button("oauth-back", Some(&icons::ARROW_LEFT), s.t("Back", "Atrás"))
                    .h(48.0)
                    .on_press(|s: &mut WebAppState| s.auth.review = false),
            )
            .child(
                t.primary(
                    "oauth-connect",
                    Some(&icons::CHECK),
                    s.t("Connect vault", "Conectar bóveda"),
                )
                .w(0.0)
                .grow(1.0)
                .on_press_tx(|s: &mut WebAppState, tx| s.link_vault(tx)),
            ),
    )
}

/// A neutral notice with a title and an explanation.
pub(crate) fn info(t: Theme, key: &str, glyph: &'static Icon, title: &str, body: &str) -> El {
    row()
        .key(key)
        .role("note")
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .items_start()
        .radius(RADIUS)
        .fill(t.hard.surface)
        .border(1.0, t.hard.border)
        .child(icon(glyph, 17.0).color(t.hard.ink))
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .gap(3.0)
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.0, 650.0).lh(18.0))
                        .color(t.hard.ink)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(body.to_owned())
                        .font(TextStyle::new(13.0, 400.0).lh(18.0))
                        .color(t.ink)
                        .wrap()
                        .w_full(),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn field(
    t: Theme,
    key: &str,
    glyph: Option<&'static Icon>,
    label: &str,
    placeholder: &str,
    edit: &TextEdit,
    accessor: fn(&mut WebAppState) -> &mut TextEdit,
    submit: Submit,
) -> El {
    col()
        .w_full()
        .gap(7.0)
        .child(text(label).font(TextStyle::new(13.0, 600.0)).color(t.muted))
        .child(
            t.field_frame(
                glyph,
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
                    .on_submit(submit),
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
            "Check the branch and your access to the repository.",
            "Revisa la rama y tu acceso al repositorio.",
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
        Issue::PendingSignOut => s.t(
            "Sync your local changes before signing out, or choose to discard them.",
            "Sincroniza tus cambios locales antes de cerrar sesión o elige descartarlos.",
        ),
        Issue::Changed => s.t(
            "The note changed during editing. Copy your draft before reopening it.",
            "La nota cambió durante la edición. Copia tu borrador antes de volver a abrirla.",
        ),
        Issue::SessionExpired => s.t(
            "Your GitHub session expired. Sign in again to continue; nothing on this device was removed.",
            "Tu sesión de GitHub caducó. Vuelve a iniciar sesión para continuar; no se eliminó nada de este dispositivo.",
        ),
        Issue::TargetPending => s.t(
            "Edits or reviews on this device haven’t synced yet. They belong to the current repository and won’t be sent to a different one. Sync them first.",
            "Hay ediciones o repasos en este dispositivo sin sincronizar. Pertenecen al repositorio actual y no se enviarán a otro. Sincronízalos primero.",
        ),
        Issue::OrgRestricted => s.t(
            "This organization restricts OAuth apps. Ask an owner to approve Margen on GitHub, or use a fine-grained token.",
            "Esta organización restringe las apps OAuth. Pide a un propietario que apruebe Margen en GitHub o usa un token granular.",
        ),
        Issue::RepoExists => s.t(
            "A repository with that name already exists. Pick it from the list or choose another name.",
            "Ya existe un repositorio con ese nombre. Elígelo de la lista o usa otro nombre.",
        ),
        Issue::RepoName => s.t(
            "Use letters, numbers, hyphens, underscores or dots for the repository name.",
            "Usa letras, números, guiones, guiones bajos o puntos en el nombre del repositorio.",
        ),
        Issue::AuthUnavailable => s.t(
            "GitHub sign-in isn’t available right now. Try again, or use a fine-grained token.",
            "El inicio de sesión con GitHub no está disponible ahora. Vuelve a intentarlo o usa un token granular.",
        ),
    };
    t.banner(message)
}
