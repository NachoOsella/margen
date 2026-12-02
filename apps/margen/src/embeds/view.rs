//! The elements an embed draws: an inline picture, a card that opens the file, a transcluded
//! note section, or a visible broken-link box.

use std::cell::Cell;

use core_markdown::{BlockKind, parse};
use core_vault::VaultPath;
use rune::{El, Icon, col, el, icon, row, text};

use super::{Kind, Picture};
use crate::theme::{self, Theme};
use crate::{State, pane_key, reading};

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
        Kind::Image => image(theme, state, key, &path, &label, size),
        Kind::Pdf => open_card(theme, key, &FILE, "PDF", &path),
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

fn image(
    theme: &Theme,
    state: &State,
    key: String,
    path: &str,
    label: &str,
    size: Option<&str>,
) -> El {
    match state.embeds.picture(path) {
        Picture::Pending => el()
            .key(key)
            .w_full()
            .h(110.0)
            .fill(theme.bg_secondary)
            .radius(4.0)
            .center()
            .child(
                text(file_name(path).to_owned())
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
            ),
        Picture::Failed => broken(theme, key, label),
        Picture::Ready(picture) => {
            let Some([width, _]) = picture.intrinsic_size() else {
                return broken(theme, key, label);
            };
            let cap = if theme.readable_line_length {
                theme.readable_width
            } else {
                FALLBACK_WIDTH
            };
            let wanted = size
                .and_then(|size| size.split('x').next()?.trim().parse::<f32>().ok())
                .filter(|wanted| *wanted >= 1.0)
                .unwrap_or(width);
            row().key(key).w_full().child(
                el().w(wanted.min(cap))
                    .radius(4.0)
                    .label(label.to_owned())
                    .pixels(picture.pixels()),
            )
        }
    }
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
                        .font(rune::TextStyle::new(11.5, 400.0))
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
                .font(theme::mono(13.0))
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
    col()
        .key(key)
        .w_full()
        .gap(6.0)
        .px(14.0)
        .py(8.0)
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.border)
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
