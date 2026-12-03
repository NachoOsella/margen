//! Margen Web's Rune interface and native preview.

#[cfg(target_arch = "wasm32")]
mod browser;
mod engine;
mod explorer;
mod icons;
mod menu;
mod note_view;
mod render_md;
mod signin_view;
mod state;
mod study_view;
mod theme;
mod workspace;

pub use state::{WebAppState, on_key};

use rune::{AppSpec, Cx, El, KeyEvent, Tx, col};

use signin_view::signin;
use theme::Theme;

pub fn app_view(state: &WebAppState, cx: &mut Cx<WebAppState>) -> El {
    // Focus shows through hover-style fills; no view draws a coloured outline.
    cx.focus_ring(0.0, 0.0, rune::Color::TRANSPARENT);
    let theme = Theme::new(state.light);
    cx.help_look(theme.help_look());
    let [top, right, bottom, left] = cx.safe_area();
    let mut root = col()
        .key("margen-web")
        .w_full()
        .h_full()
        .pt(top)
        .pr(right)
        .pl(left)
        .fill(theme.bg)
        .on_layout_tx(|s: &mut WebAppState, [_, _, width, _], tx| {
            let narrow = width < theme::BREAKPOINT;
            if narrow == s.narrow {
                tx.live_only();
            } else {
                s.narrow = narrow;
                tx.instant();
            }
        })
        .child(if state.connected {
            workspace::view(state, theme, state.narrow, bottom)
        } else {
            signin(state, theme, bottom)
        });
    if state.connected && state.menu_open {
        root = root.child(menu::view(state, theme, state.narrow, top));
    }
    root
}

fn key(state: &mut WebAppState, key: &KeyEvent, tx: &mut Tx) -> bool {
    on_key(state, key.clone(), tx)
}

pub fn spec() -> AppSpec<WebAppState> {
    AppSpec {
        on_key: Some(key),
        min_size: Some((320.0, 420.0)),
        ..AppSpec::new("Margen Web", (390.0, 844.0), WebAppState::default, app_view)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn demo_now() -> time::OffsetDateTime {
    core_review::parse_date("2026-01-05")
        .expect("valid demo date")
        .midnight()
        .assume_utc()
}

pub fn scene(name: &str, state: &mut WebAppState) {
    *state = WebAppState::default();
    state.spanish = name.ends_with("-es");
    state.light = name.ends_with("-light");
    state.narrow = !name.starts_with("desktop-");
    #[cfg(not(target_arch = "wasm32"))]
    if !name.starts_with("signin") {
        use core_github::{Repo, Token};
        use core_vault::VaultPath;
        use core_web::WebSession;
        use rune::TextEdit;
        use state::Pane;

        let date = demo_now().date();
        state.preview.load_demo_fixture(date);
        state.preview.session = Some(WebSession::new(
            &Repo::parse("demo/vault").expect("valid demo repo"),
            "main".to_owned(),
            &Token::new("preview-only"),
            None,
        ));
        state.vault = engine::Vault::from_store(&state.preview, date);
        state.sync_status = engine::SyncStatus::from_store(&state.preview);
        state.connected = true;
        state.note = Some(VaultPath::new("Welcome.md").expect("fixture path"));
        state.pane = if name.starts_with("mobile-search") {
            Pane::Search
        } else if name.starts_with("mobile-study") || name == "desktop-study" {
            Pane::Study
        } else if name == "mobile-files" {
            Pane::Files
        } else {
            Pane::Note
        };
        let mut tx = Tx::default();
        match name {
            "mobile-search" => state.query = TextEdit::new("Rust"),
            "mobile-menu" => state.menu_open = true,
            "mobile-edit" => state.edit(&mut tx),
            "mobile-study-card" | "mobile-study-light" | "desktop-study" => {
                state.start_review(None, &mut tx);
                state.reveal();
            }
            _ => {}
        }
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    #[cfg(target_arch = "wasm32")]
    {
        let fragment = core_web::read_and_clear_location_fragment();
        // A failed history replacement must not start the app with credentials in the URL.
        if fragment.is_none()
            && web_sys::window().is_some_and(|w| w.location().hash().is_ok_and(|h| h.len() > 1))
        {
            return;
        }
        let pairing = fragment
            .as_deref()
            .map(core_github::PairingPayload::parse_fragment)
            .transpose()
            .map_err(|_| ());
        drop(fragment);
        browser::run(pairing);
    }
    #[cfg(not(target_arch = "wasm32"))]
    rune::App::new(spec()).run();
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
