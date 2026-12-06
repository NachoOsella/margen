//! The elements an embed draws: an inline picture, a card that opens the file, a transcluded
//! note section, or a visible broken-link box.

use std::cell::Cell;

use core_markdown::{BlockKind, parse};
use core_vault::VaultPath;
use rune::{Cursor, El, Icon, Shadow, Tx, col, el, icon, row, text};

use super::{Kind, Picture};
use crate::theme::Theme;
use crate::widgets;
use crate::{State, pane_key, reading};

/// An opened full-window image lightbox, matching Obsidian's click-to-zoom preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageLightbox {
    pub path: String,
    pub caption: Option<String>,
}

/// Widest a picture draws when the note has no readable width.
const FALLBACK_WIDTH: f32 = 700.0;
/// Notes embedded in notes stop here, so a cycle cannot recurse forever.
const MAX_DEPTH: usize = 2;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

static FILE: Icon = Icon {
    name: "margen-embed-file",
    view: 16.0,
    body: r#"<path d="M4 2.5h5l3 3v8a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1Z" stroke="currentColor" stroke-linejoin="round"/>
        <path d="M9 2.5v3h3" stroke="currentColor" stroke-linejoin="round"/>"#,
};

static AUDIO: Icon = Icon {
    name: "margen-embed-audio",
    view: 16.0,
    body: r#"<path d="M6 11.5V3.5l6-1.5v8" stroke="currentColor" stroke-linejoin="round"/>
        <circle cx="4.5" cy="11.5" r="1.5" stroke="currentColor"/>
        <circle cx="10.5" cy="10" r="1.5" stroke="currentColor"/>"#,
};

static BROKEN: Icon = Icon {
    name: "margen-embed-broken",
    view: 16.0,
    body: r#"<path d="M6.5 9.5 9.5 6.5" stroke="currentColor" stroke-linecap="round"/>
        <path d="M7 4.5 8 3.5a2.5 2.5 0 0 1 3.5 3.5l-1 1" stroke="currentColor" stroke-linecap="round"/>
        <path d="M9 11.5 8 12.5A2.5 2.5 0 0 1 4.5 9l1-1" stroke="currentColor" stroke-linecap="round"/>"#,
};

/// What an embed names: `![[name#heading|size]]` or `![alt](name)`. `loose` is true for
/// wikilinks, which also match by file name anywhere in the vault.
pub struct Target<'a> {
    pub name: &'a str,
    pub heading: Option<&'a str>,
    pub size: Option<&'a str>,
    pub loose: bool,
}

/// Draws `![[target#heading|size]]` or `![alt](target)` found in the note at `source`.
pub fn view(theme: &Theme, state: &State, pane: usize, source: &str, embed: &Target) -> El {
    let Target {
        name: target,
        heading,
        size,
        loose,
    } = *embed;
    let key = pane_key(pane, &format!("embed-{target}"));
    let label = display(target, heading);
    if is_external(target) {
        return card(theme, key, &FILE, "External image", &label, None, false);
    }
    let attachments = &state.settings.config.files.attachment_folder;
    let Some(path) = state.embeds.resolve(source, target, attachments, loose) else {
        return broken(theme, key, &label);
    };
    match Kind::of(&path) {
        Kind::Image => image(theme, state, pane, key, &path, &label, size),
        Kind::Pdf => crate::pdf::embed(theme, state, pane, key, &path, heading, size),
        Kind::Audio => open_card(theme, key, &AUDIO, "Audio", &path),
        Kind::Video => open_card(theme, key, &FILE, "Video", &path),
        Kind::Other => open_card(theme, key, &FILE, "File", &path),
        Kind::Note => transclusion(theme, state, pane, key, &path, heading, &label),
    }
}

fn is_external(target: &str) -> bool {
    let lower = target.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:")
}

fn display(target: &str, heading: Option<&str>) -> String {
    match heading {
        Some(heading) => format!("{target}#{heading}"),
        None => target.to_owned(),
    }
}

/// Splits an Obsidian embed pipe parameter into explicit dimensions (`400` or `400x260`) or a
/// readable caption (`Architecture overview`).
fn parse_size_or_caption(
    raw: Option<&str>,
    file: &str,
) -> (Option<(f32, Option<f32>)>, Option<String>) {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    if let Some((w, h)) = raw.split_once(['x', 'X'])
        && let Ok(width) = w.trim().parse::<f32>()
        && let Ok(height) = h.trim().parse::<f32>()
        && width >= 1.0
        && height >= 1.0
    {
        return (Some((width, Some(height))), None);
    }
    if let Ok(width) = raw.parse::<f32>()
        && width >= 1.0
    {
        return (Some((width, None)), None);
    }
    if raw.eq_ignore_ascii_case(file) {
        return (None, None);
    }
    (None, Some(raw.to_owned()))
}

fn image_shadow(theme: &Theme) -> Shadow {
    Shadow {
        x: 0.0,
        y: 3.0,
        blur: 14.0,
        spread: 0.0,
        color: theme.shadow,
        inset: false,
    }
}

fn image(
    theme: &Theme,
    state: &State,
    pane: usize,
    key: String,
    path: &str,
    label: &str,
    size: Option<&str>,
) -> El {
    match state.embeds.picture(path) {
        Picture::Pending => el()
            .key(key)
            .w_full()
            .h(120.0)
            .fill(theme.bg_elevated)
            .border(1.0, theme.border)
            .radius(6.0)
            .center()
            .child(
                text(file_name(path).to_owned())
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
            ),
        Picture::Failed => broken(theme, key, label),
        Picture::Ready(picture) => {
            let Some([natural_w, natural_h]) = picture.intrinsic_size() else {
                return broken(theme, key, label);
            };
            let pane_cap = state
                .panes
                .get(pane)
                .map(|p| (p.width - 72.0).max(260.0))
                .filter(|w| *w > 0.0)
                .unwrap_or(FALLBACK_WIDTH);
            let cap = if theme.readable_line_length {
                theme.readable_width.min(pane_cap)
            } else {
                pane_cap
            };
            let (dims, caption) = parse_size_or_caption(size, file_name(path));
            let (draw_w, draw_h) = match dims {
                Some((w, Some(h))) => {
                    let scale = (cap / w).min(1.0);
                    (w * scale, Some(h * scale))
                }
                Some((w, None)) => (w.min(cap), None),
                None => (natural_w.min(cap), None),
            };
            let open_path = path.to_owned();
            let open_caption = caption.clone();
            let mut frame = el()
                .w(draw_w)
                .radius(6.0)
                .clip_rounded(6.0)
                .border(1.0, theme.border)
                .hover_border(theme.accent.alpha(0.65))
                .box_shadow(image_shadow(theme))
                .cursor(Cursor::Pointer)
                .role("button")
                .label(format!("{label} ({:.0} × {:.0})", natural_w, natural_h))
                .focusable(true)
                .pixels(picture.pixels())
                .on_press(move |state: &mut State| {
                    state.open_image_lightbox(open_path.clone(), open_caption.clone());
                });
            if let Some(h) = draw_h {
                frame = frame.h(h);
            }
            let mut figure = col()
                .key(key)
                .w_full()
                .items_center()
                .gap(6.0)
                .my(4.0)
                .child(frame);
            if let Some(caption) = caption {
                figure = figure.child(
                    text(caption)
                        .font(theme.ui_small(400.0))
                        .color(theme.text_muted)
                        .max_w(draw_w)
                        .wrap(),
                );
            }
            figure
        }
    }
}

/// Full-window image lightbox modal opened by clicking any embedded image.
pub fn lightbox_overlay(theme: &Theme, state: &State) -> Option<El> {
    let lightbox = state.image_lightbox.as_ref()?;
    let Picture::Ready(picture) = state.embeds.picture(&lightbox.path) else {
        return None;
    };
    let [natural_w, natural_h] = picture.intrinsic_size()?;
    let max_w = (state.window_width - 120.0).clamp(320.0, 1400.0);
    let max_h = (state.window_height_or(844.0) - 160.0).clamp(240.0, 960.0);
    let scale = (max_w / natural_w.max(1.0))
        .min(max_h / natural_h.max(1.0))
        .min(2.0);
    let draw_w = (natural_w * scale).max(120.0);
    let draw_h = (natural_h * scale).max(80.0);
    let name = file_name(&lightbox.path).to_owned();
    let dims = format!("{:.0} × {:.0}", natural_w, natural_h);
    let external_path = lightbox.path.clone();

    let header = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .px(14.0)
        .py(9.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border)
        .child(
            text(name)
                .font(theme.ui(500.0))
                .color(theme.text_normal)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            text(dims)
                .font(theme.mono_at(11.5))
                .color(theme.text_faint)
                .nowrap(),
        )
        .child(
            widgets::ghost_button(theme, "lightbox:external", "Open externally").on_press_tx(
                move |state: &mut State, tx: &mut Tx| {
                    crate::pdf::open_external(state, &external_path, tx);
                },
            ),
        )
        .child(
            el().key("lightbox:close")
                .role("button")
                .label("Close image preview")
                .size(26.0, 26.0)
                .radius(5.0)
                .center()
                .focusable(true)
                .cursor(Cursor::Pointer)
                .hover_fill(theme.item_hover)
                .on_press(|state: &mut State| state.close_image_lightbox())
                .child(
                    text("×")
                        .font(theme.ui_at(16.0, 500.0))
                        .color(theme.tab_close_ink),
                ),
        );

    let mut dialog = col()
        .key("lightbox:dialog")
        .role("dialog")
        .label("Image preview")
        .modal_tx(true, |state: &mut State, _: &mut Tx| {
            state.close_image_lightbox();
        })
        .w((draw_w + 32.0).max(380.0))
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(theme.bg_elevated)
        .border(1.0, theme.modal_border)
        .box_shadow(theme.modal_shadow())
        .child(header)
        .child(
            el().w_full()
                .center()
                .padding(16.0)
                .fill(if theme.dark {
                    crate::theme::hex("#161819")
                } else {
                    theme.bg_secondary
                })
                .child(
                    el().w(draw_w)
                        .h(draw_h)
                        .radius(4.0)
                        .clip_rounded(4.0)
                        .border(1.0, theme.border)
                        .pixels(picture.pixels()),
                ),
        );

    if let Some(caption) = &lightbox.caption {
        dialog = dialog.child(
            el().w_full()
                .px(16.0)
                .py(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], theme.border)
                .child(
                    text(caption.clone())
                        .font(theme.ui_small(400.0))
                        .color(theme.text_muted)
                        .wrap(),
                ),
        );
    }

    Some(
        col()
            .key("lightbox:overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(theme.scrim())
            .on_press(|state: &mut State| state.close_image_lightbox())
            .child(dialog),
    )
}

fn open_card(theme: &Theme, key: String, glyph: &'static Icon, kind: &str, path: &str) -> El {
    card(
        theme,
        key,
        glyph,
        kind,
        file_name(path),
        Some(path.to_owned()),
        true,
    )
}

fn card(
    theme: &Theme,
    key: String,
    glyph: &'static Icon,
    kind: &str,
    name: &str,
    open: Option<String>,
    resolved: bool,
) -> El {
    let mut card = row()
        .key(key)
        .w_full()
        .items_center()
        .gap(10.0)
        .px(12.0)
        .py(10.0)
        .fill(theme.bg_secondary)
        .radius(6.0)
        .border(1.0, theme.border)
        .hover_border(theme.modal_border)
        .child(icon(glyph, 18.0).color(theme.text_muted))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(name.to_owned())
                        .font(theme.ui(500.0))
                        .color(if resolved {
                            theme.text_normal
                        } else {
                            theme.text_muted
                        })
                        .truncate(),
                )
                .child(
                    text(kind.to_owned())
                        .font(theme.ui_at(11.5, 400.0))
                        .color(theme.text_faint),
                ),
        );
    if let Some(path) = open {
        card = card
            .role("button")
            .label(format!("Open {name}"))
            .focusable(true)
            .hover_fill(theme.item_hover)
            .on_press_tx(move |state: &mut State, tx: &mut rune::Tx| {
                // Checked at the click: the file may have been replaced by a link since the listing.
                let opened = state
                    .embeds
                    .openable(&path)
                    .is_some_and(|absolute| tx.open_path(absolute).is_ok());
                if !opened {
                    state.show_notice(format!("Could not open {path}"));
                }
            });
    }
    card
}

/// A missing file keeps its target visible, dashed and muted, like an unresolved link.
fn broken(theme: &Theme, key: String, label: &str) -> El {
    row()
        .key(key)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(8.0)
        .radius(4.0)
        .border(1.0, theme.warning)
        .border_dash(4.0, 3.0)
        .label(format!("Missing embed {label}"))
        .child(icon(&BROKEN, 16.0).color(theme.warning))
        .child(
            text(label.to_owned())
                .font(theme.code())
                .color(theme.text_muted)
                .truncate(),
        )
}

fn transclusion(
    theme: &Theme,
    state: &State,
    pane: usize,
    key: String,
    path: &str,
    heading: Option<&str>,
    label: &str,
) -> El {
    let depth = DEPTH.with(Cell::get);
    let source = VaultPath::new(path)
        .ok()
        .and_then(|vault_path| state.note_source(&vault_path));
    let (Some(source), true) = (source, depth < MAX_DEPTH) else {
        return broken(theme, key, label);
    };
    let document = parse(&source);
    let blocks = match heading {
        None => document.blocks.iter().collect::<Vec<_>>(),
        Some(wanted) => {
            let Some(blocks) = section(&document.blocks, wanted) else {
                return broken(theme, key, label);
            };
            blocks
        }
    };
    let lines = reading::Lines::new(&source);
    let links = reading::new_links();
    DEPTH.with(|d| d.set(depth + 1));
    let _scope = reading::ScopeGuard::embed();
    let mut body = col().w_full().gap(10.0);
    for (index, block) in blocks.into_iter().enumerate() {
        body = body.child(reading::block_view(
            theme,
            state,
            pane,
            path,
            block,
            &lines,
            &format!("{key}:block-{index}"),
            &links,
        ));
    }
    DEPTH.with(|d| d.set(depth));
    let title = label.strip_suffix(".md").unwrap_or(label).to_owned();
    let open_target = path.to_owned();
    let open_heading = heading.map(str::to_owned);
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .px(14.0)
        .py(10.0)
        .corners([0.0, 5.0, 5.0, 0.0])
        .fill(theme.bg_elevated.alpha(0.55))
        .border_sides([0.0, 0.0, 0.0, 3.0], theme.accent)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .cursor(Cursor::Pointer)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    state.navigate(
                        pane,
                        &open_target,
                        open_heading.as_deref(),
                        crate::OpenKind::Replace,
                        tx,
                        None,
                    );
                })
                .child(
                    text(title)
                        .font(theme.ui(600.0))
                        .color(theme.md.headings[1])
                        .truncate(),
                ),
        )
        .child(body)
}

/// The blocks under the heading whose id or text equals `wanted`, up to the next heading of the
/// same or a shallower level.
fn section<'a>(
    blocks: &'a [core_markdown::Block],
    wanted: &str,
) -> Option<Vec<&'a core_markdown::Block>> {
    let wanted = wanted.trim();
    let start = blocks.iter().position(|block| match &block.kind {
        BlockKind::Heading(heading) => {
            heading.id == wanted || heading.text().trim().eq_ignore_ascii_case(wanted)
        }
        _ => false,
    })?;
    let BlockKind::Heading(first) = &blocks[start].kind else {
        return None;
    };
    let level = first.level;
    let mut out = vec![&blocks[start]];
    for block in &blocks[start + 1..] {
        if matches!(&block.kind, BlockKind::Heading(heading) if heading.level <= level) {
            break;
        }
        out.push(block);
    }
    Some(out)
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}
