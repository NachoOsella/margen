//! Native preview and headless snapshot runner for Margen Web.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use margen_web::scene;

    let desktop = std::env::args_os()
        .skip(1)
        .zip(std::env::args_os().skip(2))
        .any(|(flag, name)| {
            flag == "--scene"
                && name
                    .to_str()
                    .is_some_and(|name| name.starts_with("desktop-"))
        });
    rune::App::new(rune::AppSpec {
        size: if desktop {
            (1280.0, 800.0)
        } else {
            (390.0, 844.0)
        },
        scenes: &[
            ("signin", |s| scene("signin", s)),
            ("signin-es", |s| scene("signin-es", s)),
            ("mobile-note", |s| scene("mobile-note", s)),
            ("mobile-note-light", |s| scene("mobile-note-light", s)),
            ("mobile-edit", |s| scene("mobile-edit", s)),
            ("mobile-files", |s| scene("mobile-files", s)),
            ("mobile-search", |s| scene("mobile-search", s)),
            ("mobile-study", |s| scene("mobile-study", s)),
            ("mobile-study-card", |s| scene("mobile-study-card", s)),
            ("mobile-study-light", |s| scene("mobile-study-light", s)),
            ("mobile-menu", |s| scene("mobile-menu", s)),
            ("desktop-note", |s| scene("desktop-note", s)),
            ("desktop-study", |s| scene("desktop-study", s)),
        ],
        ..margen_web::spec()
    })
    .run();
}

#[cfg(target_arch = "wasm32")]
fn main() {}
