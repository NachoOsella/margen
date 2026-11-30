//! Margen's window: the Rune app that will host the editor, the explorer and the study views.
//!
//! `cargo run -p margen` opens the window. Debug builds also accept Rune's headless flags, so
//! `cargo run -p margen -- --snap target/snap.png` renders the same view without a window and
//! `--tree` dumps its elements.

#![forbid(unsafe_code)]

use rune::tok::{self, type_};
use rune::{AppSpec, Color, Cx, El, col, text};

/// `#1e1e1e`, the reference dark surface, sRGB-decoded into Rune's linear light.
const SURFACE: Color = Color {
    r: 0.012_983,
    g: 0.012_983,
    b: 0.012_983,
    a: 1.0,
};

#[derive(Default)]
struct State {}

fn view(_: &State, _: &mut Cx<State>) -> El {
    let t = tok::theme(true);
    let title = text("Margen").font(type_::TITLE).color(t.text);
    let hint = text("The editor lands in the next phase.").color(t.text_secondary);
    col()
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .fill(SURFACE)
        .child(title)
        .child(hint)
}

fn main() {
    let spec = AppSpec::new("Margen", (1000.0, 700.0), State::default, view);
    rune::run(spec);
}
