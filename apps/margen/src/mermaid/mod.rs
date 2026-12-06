//! Native Mermaid diagrams in the reading view.
//!
//! A fenced `mermaid` block is parsed, laid out deterministically and painted with Rune
//! shapes and text inside a calm card. The header names the diagram and switches between the
//! drawing and its source. A block the renderer cannot draw keeps its text: the source stays,
//! with a muted hint that names the line and the reason. Nothing here panics on bad input.

mod layout;
mod parse;
mod render;

#[cfg(test)]
mod tests;

use core_markdown::CodeBlock;
use rune::{Color, Cursor, El, col, el, icon, row, text};

use crate::State;
use crate::icons;
use crate::theme::Theme;

/// The strip above a diagram: its name, type and the diagram/source switch.
const HEADER_HEIGHT: f32 = 30.0;
const SEGMENT_HEIGHT: f32 = 20.0;
const CARD_PAD: f32 = 16.0;

/// The card for a fenced Mermaid block, or `None` when the block is another language.
pub(crate) fn view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    code: &CodeBlock,
    start: usize,
) -> Option<El> {
    let language = code.lang.as_deref()?;
    if !language.eq_ignore_ascii_case("mermaid") {
        return None;
    }
    let key = format!("pane:{pane}:mermaid-{start}");
    let toggle = toggle_key(path, start);
    let showing_source = state.mermaid_source.contains(&toggle);
    let available = state.mermaid_widths.get(&key).copied();
    let source = code.text.trim_end_matches('\n');

    let parsed = parse::parse(source);
    let kind = parsed.as_ref().ok().map(parse::Diagram::kind);
    let body = match &parsed {
        Ok(diagram) if !showing_source => {
            match render::diagram(theme, pane, start, diagram, available) {
                Ok(body) => body,
                Err(error) => fallback(theme, pane, start, source, &error),
            }
        }
        Ok(_) => render::source(theme, pane, start, source),
        Err(error) => fallback(theme, pane, start, source, error),
    };

    let mut card = col()
        .key(key.clone())
        .w_full()
        .fill(theme.bg_elevated)
        .border(1.0, theme.border)
        .radius(6.0)
        .clip_rounded(6.0)
        .child(header(
            theme,
            &key,
            kind,
            showing_source,
            toggle,
            kind.is_some(),
        ));
    let width_key = key.clone();
    card = card.child(
        el().w_full()
            .padding(CARD_PAD)
            .on_layout(move |state: &mut State, [_, _, width, _]| {
                state.set_mermaid_width(width_key.clone(), width);
            })
            .child(body),
    );
    Some(card)
}

impl State {
    /// The width the reading view gave a Mermaid card, so the next frame can fit a wide drawing.
    pub(crate) fn set_mermaid_width(&mut self, key: String, width: f32) {
        let width = (width - CARD_PAD * 2.0).max(160.0);
        match self.mermaid_widths.get(&key) {
            Some(current) if (current - width).abs() < 0.5 => {}
            _ => {
                self.mermaid_widths.insert(key, width);
            }
        }
    }
}

/// The key the reader's source toggle is stored under: a block in a note.
fn toggle_key(path: &str, start: usize) -> String {
    format!("{path}:mermaid:{start}")
}

fn header(
    theme: &Theme,
    key: &str,
    kind: Option<parse::Kind>,
    showing_source: bool,
    toggle: String,
    switchable: bool,
) -> El {
    let mut header = row()
        .key(format!("{key}:header"))
        .role("group")
        .label("Mermaid diagram")
        .w_full()
        .h(HEADER_HEIGHT)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .fill(Color::TRANSPARENT)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.65))
        .child(
            text("Mermaid")
                .font(theme.mono_at(11.0))
                .color(theme.accent)
                .nowrap(),
        )
        .child(
            text(kind.map_or("Not drawn", parse::Kind::label))
                .font(theme.ui_small(400.0))
                .color(theme.text_faint)
                .nowrap(),
        )
        .child(el().grow(1.0));
    if switchable {
        header = header.child(
            row()
                .key(format!("{key}:toggle"))
                .role("radiogroup")
                .label("Diagram or source")
                .h(SEGMENT_HEIGHT + 4.0)
                .padding(2.0)
                .gap(2.0)
                .items_center()
                .radius(5.0)
                .fill(if theme.dark {
                    theme.code_bg.alpha(0.55)
                } else {
                    theme.track
                })
                .border(1.0, theme.border)
                .child(segment(
                    theme,
                    format!("{key}:diagram"),
                    "Diagram",
                    "Show the diagram",
                    !showing_source,
                    false,
                    toggle.clone(),
                ))
                .child(segment(
                    theme,
                    format!("{key}:source"),
                    "Source",
                    "Show the Mermaid source",
                    showing_source,
                    true,
                    toggle,
                )),
        );
    }
    header
}

fn segment(
    theme: &Theme,
    key: String,
    label: &'static str,
    description: &'static str,
    active: bool,
    source: bool,
    toggle: String,
) -> El {
    let (fill, ink, hover) = if active {
        (theme.accent_soft, theme.accent, theme.accent_soft)
    } else {
        (Color::TRANSPARENT, theme.text_muted, theme.item_hover)
    };
    el().key(key)
        .role("radio")
        .label(description)
        .checked(active)
        .focusable(true)
        .press_on_return()
        .h(SEGMENT_HEIGHT)
        .px(9.0)
        .center()
        .radius(4.0)
        .fill(fill)
        .hover_fill(hover)
        .press_fill(theme.item_active)
        .press_scale(0.97)
        // A clear stroke at rest, so keyboard focus has an edge to paint.
        .border(1.0, Color::TRANSPARENT)
        .focus_border(theme.text_faint)
        .no_focus_ring()
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            if source {
                state.mermaid_source.insert(toggle.clone());
            } else {
                state.mermaid_source.remove(&toggle);
            }
        })
        .child(
            text(label)
                .font(theme.ui_small(if active { 600.0 } else { 500.0 }))
                .color(ink)
                .nowrap(),
        )
}

/// The source and a muted hint naming why the block was not drawn.
fn fallback(theme: &Theme, pane: usize, start: usize, source: &str, error: &parse::Error) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .key(format!("pane:{pane}:mermaid-{start}:error"))
                .w_full()
                .items_start()
                .gap(6.0)
                .child(
                    icon(&icons::CALLOUT_WARNING, 13.0)
                        .color(theme.warning)
                        .mt(1.0),
                )
                .child(
                    text(format!("Could not draw this diagram: {error}"))
                        .font(theme.ui(500.0))
                        .color(theme.text_muted)
                        .w_full()
                        .wrap(),
                ),
        )
        .child(render::source(theme, pane, start, source))
}
