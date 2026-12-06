//! Rich card rendering (Markdown, code, images, LaTeX, cloze) for Study mode.
//!
//! A card keeps Markdown as written, so a card draws with the pieces the reading view uses:
//! headings, paragraphs, lists and task items, quotes, callouts, fenced code, GFM tables,
//! formulas and embeds. Two shapes are cards only:
//!
//! - `[...]`, the blank `core-study` leaves on a cloze front, draws as an accent pill.
//! - `==answer==`, a cloze answer written with its highlight markers, draws as an accent pill, so
//!   the tested term pops on the revealed side.
//!
//! Links are drawn, not pressable: a card sits in a modal, and a press there must not move the
//! panes behind it. Every element is keyed from `key_prefix`, so the same card shows on screen in
//! Daily, Quick Review and Mock Exam without sharing keys with the reading view.

use std::ops::Range;

use core_markdown::{
    Alignment, Block, BlockKind, Callout, Heading, Inline, List, Table, TaskState, inlines_text,
    parse,
};
use rune::{Align, Color, El, Span, SpanBox, TextStyle, col, el, icon, rich, row, text};

use crate::i18n::{self, Msg};
use crate::theme::Theme;
use crate::{State, embeds, icons, table};

/// Widest a picture draws when the note has no readable width, as in the reading view.
const FALLBACK_WIDTH: f32 = 700.0;
/// Deepest Markdown nesting a card draws. A hostile note can nest without a limit, and a card
/// must not exhaust the stack.
const MAX_DEPTH: u32 = 32;
/// Inline code, math and tag text inside a table cell.
const CELL_SMALL: f32 = 11.5;
/// The blank `core-study` leaves on the front of a cloze card.
const BLANK: &str = "[...]";
/// The question's paragraphs against the note's body size.
const QUESTION_SCALE: f32 = 1.12;

/// The card's question, drawn heavier than the answer.
pub fn render_front(theme: &Theme, state: &State, note: &str, front: &str, key_prefix: &str) -> El {
    render_markdown(theme, state, note, front, key_prefix, true)
}

/// The card's answer, drawn at the note's own weight.
pub fn render_back(theme: &Theme, state: &State, note: &str, back: &str, key_prefix: &str) -> El {
    render_markdown(theme, state, note, back, key_prefix, false)
}

/// One side of a card as Markdown. `note` is the vault-relative path of the note the card lives
/// in, which resolves relative and `![[...]]` embeds; `key_prefix` names every element drawn.
/// `emphasize` draws the plain paragraphs a step heavier, for the question side.
pub fn render_markdown(
    theme: &Theme,
    state: &State,
    note: &str,
    source: &str,
    key_prefix: &str,
    emphasize: bool,
) -> El {
    let cx = Ctx {
        theme,
        state,
        note,
        emphasize,
    };
    let document = parse(source);
    col()
        .key(key_prefix.to_owned())
        .w_full()
        .gap(10.0)
        .children(blocks(&cx, &document.blocks, key_prefix, 0))
}

/// What every block of one card side draws with.
struct Ctx<'a> {
    theme: &'a Theme,
    state: &'a State,
    /// Vault-relative path of the note the card lives in.
    note: &'a str,
    /// Whether this is the question side.
    emphasize: bool,
}

impl Ctx<'_> {
    /// Note body text: the question a step larger and heavier than the answer, so the prompt
    /// leads the card the way a heading leads a section.
    fn body(&self) -> TextStyle {
        if self.emphasize {
            let size = (self.theme.note_size * QUESTION_SCALE * 2.0).round() / 2.0;
            TextStyle::new(size, 500.0)
                .family(self.theme.note_family)
                .lh((size * 1.45).round())
        } else {
            self.theme.note(400.0)
        }
    }

    /// Inline code, math and tags shrink so their pill fits inside a line.
    fn small(&self) -> f32 {
        (self.theme.note_size - 2.0).max(9.0)
    }
}

/// The font a run of inline content draws with, and the size its code, math and tags use.
#[derive(Clone, Copy)]
struct Ink {
    font: TextStyle,
    color: Color,
    small: f32,
}

/// Draws `blocks` in order, one keyed element per block.
fn blocks(cx: &Ctx, blocks: &[Block], prefix: &str, depth: u32) -> Vec<El> {
    if depth > MAX_DEPTH {
        return Vec::new();
    }
    blocks
        .iter()
        .enumerate()
        .map(|(index, item)| block(cx, item, &format!("{prefix}:block-{index}"), depth))
        .collect()
}

fn block(cx: &Ctx, block: &Block, key: &str, depth: u32) -> El {
    match &block.kind {
        BlockKind::Heading(heading) => heading_view(cx, heading, key),
        BlockKind::Paragraph(inlines) => paragraph(cx, inlines, key),
        BlockKind::List(list) => list_view(cx, list, key, depth),
        BlockKind::Quote(inner) => quote_view(cx, inner, key, depth),
        BlockKind::Callout(callout) => callout_view(cx, callout, key, depth),
        BlockKind::CodeBlock(code) => code_block(cx.theme, code.lang.as_deref(), &code.text, key),
        BlockKind::Table(table) => table_block(cx, table, key),
        BlockKind::ThematicBreak => rule(cx.theme, key),
        BlockKind::Html(html) => text(html.trim_end().to_owned())
            .key(key.to_owned())
            .font(cx.theme.code())
            .color(cx.theme.text_faint)
            .w_full()
            .wrap(),
        BlockKind::FootnoteDefinition(footnote) => footnote_view(cx, footnote, key, depth),
    }
}

fn heading_view(cx: &Ctx, heading: &Heading, key: &str) -> El {
    let (font, margin) = match heading.level {
        1 => (cx.theme.heading(1), 2.0),
        2 => (cx.theme.heading(2), 14.0),
        3 => (cx.theme.heading(3), 12.0),
        4 => (cx.theme.heading(4), 10.0),
        5 => (cx.theme.heading(5), 8.0),
        _ => (cx.theme.heading(6), 6.0),
    };
    let ink = Ink {
        font,
        color: cx.theme.text_normal,
        small: font.size * 0.85,
    };
    flow(cx, &heading.inlines, ink)
        .into_el(cx.theme, ink)
        .key(key.to_owned())
        .mt(margin)
        .mb(2.0)
}

fn paragraph(cx: &Ctx, inlines: &[Inline], key: &str) -> El {
    if let [
        Inline::Math {
            text,
            display: true,
        },
    ] = inlines
    {
        return math_block(cx.theme, text, key);
    }
    if let [inline] = inlines {
        match inline {
            Inline::WikiLink {
                target,
                heading,
                alias,
                embed: true,
                ..
            } if !target.is_empty() => {
                return embed(cx, key, target, heading.as_deref(), alias.as_deref(), true);
            }
            Inline::Image { src, alt } => {
                let (target, _) = src.split_once('#').unwrap_or((src, ""));
                let target = percent_decode(target);
                if !target.trim().is_empty() {
                    return embed(cx, key, &target, None, Some(alt), false);
                }
            }
            _ => {}
        }
    }
    let ink = Ink {
        font: cx.body(),
        color: cx.theme.text_normal,
        small: cx.small(),
    };
    flow(cx, inlines, ink)
        .into_el(cx.theme, ink)
        .key(key.to_owned())
}

fn list_view(cx: &Ctx, list: &List, key: &str, depth: u32) -> El {
    let mut block = col().key(key.to_owned()).w_full().gap(4.0);
    for (index, item) in list.items.iter().enumerate() {
        let marker = match item.task {
            Some(task) => task_marker(cx.theme, task, format!("{key}:task-{index}")),
            None if list.ordered => text(format!("{}.", list.start + index as u64))
                .font(cx.body())
                .color(cx.theme.text_muted)
                .nowrap(),
            None => text("\u{2022}")
                .font(cx.body())
                .color(cx.theme.text_muted)
                .nowrap(),
        };
        let content = col().gap(4.0).grow(1.0).min_w(0.0).mt(2.0).children(blocks(
            cx,
            &item.blocks,
            &format!("{key}:item-{index}"),
            depth + 1,
        ));
        block = block.child(
            row()
                .key(format!("{key}:row-{index}"))
                .w_full()
                .items_start()
                .gap(2.0)
                .child(el().w(20.0).h(24.0).center().child(marker))
                .child(content),
        );
    }
    block
}

fn task_marker(theme: &Theme, task: TaskState, key: String) -> El {
    let checked = task == TaskState::Checked;
    el().key(key)
        .role("checkbox")
        .label(i18n::t(Msg::Task))
        .checked(checked)
        .disabled(true)
        .size(14.0, 14.0)
        .radius(3.0)
        .fill(if checked {
            theme.accent
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if checked {
                theme.accent
            } else {
                theme.text_faint
            },
        )
        .center()
        .child(if checked {
            icon(&icons::CHECK, 10.0).color(theme.bg_primary)
        } else {
            el()
        })
}

fn quote_view(cx: &Ctx, inner: &[Block], key: &str, depth: u32) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .border_sides([0.0, 0.0, 0.0, 3.0], cx.theme.accent.alpha(0.7))
        .pl(16.0)
        .pr(4.0)
        .py(6.0)
        .gap(8.0)
        .children(blocks(cx, inner, key, depth + 1))
}

fn callout_view(cx: &Ctx, callout: &Callout, key: &str, depth: u32) -> El {
    let theme = cx.theme;
    let (tint, glyph) = callout_style(theme, &callout.kind);
    let ink = Ink {
        font: theme.heading(4),
        color: theme.text_normal,
        small: 13.0,
    };
    let title = flow(cx, &callout.title, ink)
        .into_el(theme, ink)
        .key(format!("{key}:title"));
    col()
        .key(key.to_owned())
        .w_full()
        .fill(tint.alpha(0.10))
        .border_sides([0.0, 0.0, 0.0, 3.0], tint)
        .radius(8.0)
        .clip_rounded(8.0)
        .child(
            row()
                .key(format!("{key}:header"))
                .w_full()
                .items_center()
                .gap(8.0)
                .px(14.0)
                .pt(10.0)
                .pb(6.0)
                .child(icon(glyph, 16.0).color(tint))
                .child(el().grow(1.0).min_w(0.0).child(title)),
        )
        .child(
            col()
                .w_full()
                .px(14.0)
                .pt(2.0)
                .pb(12.0)
                .gap(8.0)
                .children(blocks(
                    cx,
                    &callout.blocks,
                    &format!("{key}:body"),
                    depth + 1,
                )),
        )
}

/// The tint and glyph of a callout kind, as the reading view draws them.
fn callout_style(theme: &Theme, kind: &str) -> (Color, &'static rune::Icon) {
    match kind {
        "warning" | "caution" | "attention" => (tone("#e0b341"), &icons::CALLOUT_WARNING),
        "danger" | "error" | "failure" | "fail" | "bug" | "missing" => {
            (tone("#e05252"), &icons::CALLOUT_DANGER)
        }
        "success" | "check" | "done" => (tone("#4caf7d"), &icons::CALLOUT_SUCCESS),
        "tip" | "hint" | "important" => (tone("#4cc2a5"), &icons::CALLOUT_TIP),
        "quote" | "cite" => (theme.text_muted, &icons::CALLOUT_QUOTE),
        "example" => (theme.accent, &icons::CALLOUT_INFO),
        "abstract" | "summary" | "tldr" => (tone("#54c2c2"), &icons::CALLOUT_INFO),
        _ => (tone("#7aa2f7"), &icons::CALLOUT_INFO),
    }
}

fn tone(value: &str) -> Color {
    rune::color::hex(value).expect("callout tones are valid sRGB hex")
}

/// A fenced block on the code surface, under a quiet header naming its language when the fence
/// gave one. The code reads a point larger than in a note: a card is read at arm's length.
fn code_block(theme: &Theme, lang: Option<&str>, source: &str, key: &str) -> El {
    let mut block = col()
        .key(key.to_owned())
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(8.0)
        .clip_rounded(8.0);
    if let Some(lang) = lang.filter(|lang| !lang.is_empty()) {
        block = block.child(
            row()
                .key(format!("{key}:lang"))
                .w_full()
                .h(26.0)
                .px(14.0)
                .items_center()
                .fill(
                    theme
                        .text_normal
                        .alpha(if theme.dark { 0.03 } else { 0.025 }),
                )
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.7))
                .child(
                    text(lang.to_owned())
                        .font(theme.mono_at((theme.code_size - 2.0).max(9.0)))
                        .color(theme.text_faint)
                        .nowrap(),
                ),
        );
    }
    block.child(
        el().w_full().px(14.0).py(12.0).child(
            text(source.trim_end_matches('\n').to_owned())
                .font(theme.mono_at(theme.code_size + 1.0))
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        ),
    )
}

/// A display formula, centered in its own frame with room above and below, as a printed
/// equation sits.
fn math_block(theme: &Theme, source: &str, key: &str) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border.alpha(0.8))
        .radius(8.0)
        .px(18.0)
        .py(16.0)
        .justify_center()
        .child(
            text(core_markdown::format_math(source.trim()))
                .font(theme.mono_at(theme.code_size + 1.0))
                .color(theme.text_normal)
                .align(Align::Center)
                .wrap(),
        )
}

fn table_block(cx: &Ctx, table: &Table, key: &str) -> El {
    let theme = cx.theme;
    let columns = table.header.len();
    let weights = table_weights(table);
    let cell = |inlines: &[Inline], ink: Ink, index: usize| {
        flow(cx, inlines, ink)
            .into_el(theme, ink)
            .align(alignment(table.alignments.get(index).copied()))
    };
    let header_ink = Ink {
        font: theme.table_text(600.0),
        color: theme.text_normal,
        small: CELL_SMALL,
    };
    let headers = table
        .header
        .iter()
        .enumerate()
        .map(|(index, inlines)| cell(inlines, header_ink, index))
        .collect();
    let body_ink = Ink {
        font: theme.table_text(400.0),
        color: theme.text_muted,
        small: CELL_SMALL,
    };
    let rows = table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(index, inlines)| {
                    let ink = if index == 0 || index + 1 == columns {
                        Ink {
                            color: theme.text_normal,
                            ..body_ink
                        }
                    } else {
                        body_ink
                    };
                    cell(inlines, ink, index)
                })
                .collect()
        })
        .collect();
    table::view(theme, key.to_owned(), headers, rows, &weights, &[], false)
}

fn alignment(value: Option<Alignment>) -> Align {
    match value {
        Some(Alignment::Center) => Align::Center,
        Some(Alignment::Right) => Align::End,
        _ => Align::Start,
    }
}

/// Column widths from the longest cell in each column: the first and last columns get the room a
/// question and an answer need, as in the reading view.
fn table_weights(table: &Table) -> Vec<f32> {
    let columns = table.header.len().max(1);
    let mut lengths = vec![0usize; columns];
    for (index, cell) in table.header.iter().enumerate() {
        lengths[index] = lengths[index].max(inlines_text(cell).chars().count());
    }
    for row in &table.rows {
        for (index, cell) in row.iter().enumerate().take(columns) {
            lengths[index] = lengths[index].max(inlines_text(cell).chars().count());
        }
    }
    lengths
        .into_iter()
        .enumerate()
        .map(|(index, length)| {
            let cap = if index == 0 {
                20.0
            } else if index + 1 == columns {
                36.0
            } else {
                16.0
            };
            let base = (length as f32).clamp(6.0, cap);
            base + if index == 0 {
                6.0
            } else if index + 1 == columns {
                1.0
            } else {
                4.0
            }
        })
        .collect()
}

fn rule(theme: &Theme, key: &str) -> El {
    el().key(key.to_owned())
        .w_full()
        .h(1.0)
        .fill(theme.border)
        .mt(8.0)
        .mb(8.0)
}

fn footnote_view(
    cx: &Ctx,
    footnote: &core_markdown::FootnoteDefinition,
    key: &str,
    depth: u32,
) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .gap(4.0)
        .mt(4.0)
        .child(
            text(format!("[{}]", footnote.label))
                .key(format!("{key}:label"))
                .font(cx.theme.ui(400.0))
                .color(cx.theme.text_faint),
        )
        .child(col().w_full().gap(6.0).children(blocks(
            cx,
            &footnote.blocks,
            &format!("{key}:body"),
            depth + 1,
        )))
}

/// The picture, file card or broken badge for one `![[...]]` or `![...](...)` that stands alone.
/// `loose` is true for a wikilink, which also matches by file name anywhere in the vault.
fn embed(
    cx: &Ctx,
    key: &str,
    target: &str,
    heading: Option<&str>,
    label: Option<&str>,
    loose: bool,
) -> El {
    let target = target.trim();
    let label = label.filter(|label| !label.is_empty()).unwrap_or(target);
    let resolved = cx.state.embeds.resolve(
        cx.note,
        target,
        &cx.state.settings.config.files.attachment_folder,
        loose,
    );
    let Some(path) = resolved else {
        return missing(cx.theme, key, display(target, heading));
    };
    match embeds::Kind::of(&path) {
        embeds::Kind::Image => picture(cx, key, &path, &display(label, heading)),
        kind => file_card(cx.theme, key, &path, kind),
    }
}

fn display(target: &str, heading: Option<&str>) -> String {
    match heading {
        Some(heading) => format!("{target}#{heading}"),
        None => target.to_owned(),
    }
}

fn picture(cx: &Ctx, key: &str, path: &str, label: &str) -> El {
    let theme = cx.theme;
    match cx.state.embeds.picture(path) {
        embeds::Picture::Pending => el()
            .key(key.to_owned())
            .w_full()
            .h(110.0)
            .fill(theme.bg_secondary)
            .border(1.0, theme.border.alpha(0.6))
            .radius(8.0)
            .center()
            .child(
                text(file_name(path).to_owned())
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
            ),
        embeds::Picture::Failed => missing(theme, key, label.to_owned()),
        embeds::Picture::Ready(image) => {
            let Some([width, _]) = image.intrinsic_size() else {
                return missing(theme, key, label.to_owned());
            };
            let cap = if theme.readable_line_length {
                theme.readable_width
            } else {
                FALLBACK_WIDTH
            };
            el().key(key.to_owned())
                .w(width.min(cap))
                .self_center()
                .radius(8.0)
                .clip_rounded(8.0)
                .border(1.0, theme.border.alpha(0.6))
                .label(label.to_owned())
                .pixels(image.pixels())
        }
    }
}

/// An embed the vault cannot resolve or decode keeps its target visible, dashed and muted, like
/// an unresolved link in a note.
fn missing(theme: &Theme, key: &str, label: String) -> El {
    row()
        .key(key.to_owned())
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(9.0)
        .radius(8.0)
        .border(1.0, theme.warning)
        .border_dash(4.0, 3.0)
        .label(i18n::fill(Msg::StudyEmbedMissing, &label))
        .child(icon(&icons::FILES, 16.0).color(theme.warning))
        .child(
            text(label)
                .font(theme.code())
                .color(theme.text_muted)
                .truncate(),
        )
}

/// A file that is not a picture: named, not drawn, because a card is read and dismissed.
fn file_card(theme: &Theme, key: &str, path: &str, kind: embeds::Kind) -> El {
    let label = match kind {
        embeds::Kind::Pdf => "PDF",
        embeds::Kind::Audio => i18n::t(Msg::StudyEmbedAudio),
        embeds::Kind::Video => i18n::t(Msg::StudyEmbedVideo),
        embeds::Kind::Note => i18n::t(Msg::StudyEmbedNote),
        embeds::Kind::Image | embeds::Kind::Other => i18n::t(Msg::StudyEmbedFile),
    };
    row()
        .key(key.to_owned())
        .w_full()
        .items_center()
        .gap(10.0)
        .px(12.0)
        .py(10.0)
        .fill(theme.bg_secondary)
        .radius(8.0)
        .border(1.0, theme.border)
        .label(format!("{label} {}", file_name(path)))
        .child(icon(&icons::FILES, 18.0).color(theme.text_muted))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    text(file_name(path).to_owned())
                        .font(theme.ui(500.0))
                        .color(theme.text_normal)
                        .truncate(),
                )
                .child(
                    text(label.to_owned())
                        .font(theme.ui_at((theme.ui_size - 1.5).max(9.0), 400.0))
                        .color(theme.text_faint),
                ),
        )
}

fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

// A Markdown destination is percent-decoded before it names a vault file, as in the reading view:
// `![](%C3%A1rbol.png)` has to find `árbol.png`.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A run of inline content: text, styled ranges, strike ranges and pills, all indexed by byte
/// offset into the generated text.
#[derive(Default)]
struct Flow {
    text: String,
    spans: Vec<Span>,
    strikes: Vec<(usize, usize)>,
    boxes: Vec<(Range<usize>, SpanBox)>,
}

/// One cloze marker found in literal text.
struct Marker<'a> {
    start: usize,
    end: usize,
    /// What the card shows in place of the marker: the dots of a blank, or the answer.
    shown: &'a str,
    answer: bool,
}

impl Flow {
    fn len(&self) -> usize {
        self.text.len()
    }

    fn push_inlines(&mut self, cx: &Ctx, ink: Ink, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(value) => self.push_text(cx.theme, value),
                Inline::Code(value) => {
                    let start = self.len();
                    self.text.push_str(value);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(ink.small)
                            .color(cx.theme.text_normal)
                            .bg(cx.theme.code_bg, ink.small * 0.1),
                    );
                }
                Inline::Emphasis(children) => {
                    let start = self.len();
                    self.push_inlines(cx, ink, children);
                    self.spans.push(Span::new(start, self.len()).italic());
                }
                Inline::Strong(children) => {
                    let start = self.len();
                    self.push_inlines(cx, ink, children);
                    self.spans.push(Span::new(start, self.len()).weight(600.0));
                }
                Inline::Strike(children) => {
                    let start = self.len();
                    self.push_inlines(cx, ink, children);
                    self.strikes.push((start, self.len()));
                }
                // A plain `==answer==` is a cloze: the card's own markers draw it as a blank or
                // an answer pill, as before the parser knew highlights.
                Inline::Highlight(children)
                    if children
                        .iter()
                        .all(|child| matches!(child, Inline::Text(_))) =>
                {
                    let answer = core_markdown::inlines_text(children);
                    self.push_text(cx.theme, &format!("=={answer}=="));
                }
                Inline::Highlight(children) => {
                    let start = self.len();
                    self.push_inlines(cx, ink, children);
                    self.spans.insert(
                        0,
                        Span::new(start, self.len())
                            .color(cx.theme.md.highlight_fg)
                            .bg(cx.theme.md.highlight_bg, 2.0),
                    );
                }
                Inline::Underline(children) => {
                    let start = self.len();
                    let at = self.spans.len();
                    self.push_inlines(cx, ink, children);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len())
                            .color(cx.theme.md.underline)
                            .underline(cx.theme.md.underline),
                    );
                }
                Inline::Link { url, children } => {
                    let start = self.len();
                    if children.is_empty() {
                        self.text.push_str(url);
                    } else {
                        self.push_inlines(cx, ink, children);
                    }
                    let end = self.len();
                    let color = cx.theme.link;
                    self.spans
                        .push(Span::new(start, end).color(color).underline(color));
                }
                Inline::WikiLink {
                    target,
                    heading,
                    alias,
                    embed,
                    ..
                } => self.push_wikilink(cx, target, heading.as_deref(), alias.as_deref(), *embed),
                Inline::Tag { name } => {
                    let start = self.len();
                    self.text.push('#');
                    self.text.push_str(name);
                    let range = start..self.len();
                    self.spans.push(
                        Span::new(range.start, range.end)
                            .color(cx.theme.accent)
                            .size(ink.small),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new()
                            .bg(cx.theme.accent.alpha(0.10))
                            .radius(999.0)
                            .pad(5.0),
                    ));
                }
                Inline::LineBreak | Inline::SoftBreak => self.text.push('\n'),
                Inline::Image { src, alt } => {
                    let start = self.len();
                    self.text.push_str(if alt.is_empty() { src } else { alt });
                    self.spans
                        .push(Span::new(start, self.len()).color(cx.theme.text_faint));
                }
                Inline::Math { text, .. } => {
                    let start = self.len();
                    self.text.push_str(&core_markdown::format_math(text.trim()));
                    let range = start..self.len();
                    self.spans.push(
                        Span::new(range.start, range.end)
                            .mono()
                            .size(ink.small)
                            .color(cx.theme.text_normal),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new().bg(cx.theme.code_bg).radius(4.0).pad(3.0),
                    ));
                }
                Inline::FootnoteReference { label } => {
                    let start = self.len();
                    self.text.push('[');
                    self.text.push_str(label);
                    self.text.push(']');
                    self.spans.push(
                        Span::new(start, self.len())
                            .color(cx.theme.text_faint)
                            .size(12.0),
                    );
                }
                Inline::Html(value) => {
                    let start = self.len();
                    self.text.push_str(value);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(ink.small)
                            .color(cx.theme.text_faint),
                    );
                }
            }
        }
    }

    fn push_wikilink(
        &mut self,
        cx: &Ctx,
        target: &str,
        heading: Option<&str>,
        alias: Option<&str>,
        embed: bool,
    ) {
        let display = alias
            .map(str::to_owned)
            .or_else(|| {
                if target.is_empty() {
                    heading.map(str::to_owned)
                } else {
                    Some(target.to_owned())
                }
            })
            .unwrap_or_default();
        let start = self.len();
        self.text.push_str(&display);
        let end = self.len();
        if end == start {
            return;
        }
        let style = if embed {
            Span::new(start, end).color(cx.theme.text_muted).italic()
        } else if target.is_empty() || cx.state.resolve_link(cx.note, target).is_some() {
            Span::new(start, end)
                .color(cx.theme.link)
                .underline(cx.theme.link)
        } else {
            // A link to a note the vault does not hold: dimmed, as in the reading view.
            Span::new(start, end)
                .color(cx.theme.text_muted)
                .underline(cx.theme.text_muted)
                .italic()
        };
        self.spans.push(style);
    }

    /// Appends literal text, drawing a cloze blank and a cloze answer as accent pills.
    fn push_text(&mut self, theme: &Theme, value: &str) {
        let mut rest = value;
        while let Some(found) = marker(rest) {
            self.text.push_str(&rest[..found.start]);
            let start = self.len();
            self.text.push_str(found.shown);
            let range = start..self.len();
            // The blank writes in the accent so the gap reads as a question; the answer keeps
            // the body color at full contrast on the same pill, so the tested term pops.
            let color = if found.answer {
                theme.text_normal
            } else {
                theme.accent
            };
            self.spans
                .push(Span::new(range.start, range.end).color(color).weight(600.0));
            self.boxes.push((
                range,
                SpanBox::new()
                    .bg(theme.accent_soft)
                    .border(theme.accent, 1.0)
                    .radius(5.0)
                    .pad(5.0),
            ));
            rest = &rest[found.end..];
        }
        self.text.push_str(rest);
    }

    fn into_el(self, theme: &Theme, ink: Ink) -> El {
        let Flow {
            text: value,
            spans,
            strikes,
            boxes,
        } = self;
        let mut element = rich(value, spans)
            .font(ink.font)
            .color(ink.color)
            .w_full()
            .wrap()
            .span_radius(4.0);
        if !strikes.is_empty() {
            element = element.strikes(
                strikes
                    .into_iter()
                    .map(|(start, end)| (start, end, Some(theme.text_muted))),
            );
        }
        if !boxes.is_empty() {
            element = element.span_boxes(boxes);
        }
        element
    }
}

fn flow(cx: &Ctx, inlines: &[Inline], ink: Ink) -> Flow {
    let mut flow = Flow::default();
    flow.push_inlines(cx, ink, inlines);
    flow
}

/// The next cloze marker in `text`: a `[...]` blank, or the `==answer==` it reveals.
fn marker(text: &str) -> Option<Marker<'_>> {
    let blank = text.find(BLANK).map(|start| Marker {
        start,
        end: start + BLANK.len(),
        shown: "...",
        answer: false,
    });
    let answer = answer_marker(text);
    match (blank, answer) {
        (Some(blank), Some(answer)) => Some(if blank.start <= answer.start {
            blank
        } else {
            answer
        }),
        (Some(found), None) | (None, Some(found)) => Some(found),
        (None, None) => None,
    }
}

/// The first `==answer==` in `text`. Empty pairs are not answers, so `a == b` stays text.
fn answer_marker(text: &str) -> Option<Marker<'_>> {
    let mut rest = text;
    let mut offset = 0;
    while let Some(open) = rest.find("==") {
        let after = &rest[open + 2..];
        let close = after.find("==")?;
        if close > 0 {
            return Some(Marker {
                start: offset + open,
                end: offset + open + 2 + close + 2,
                shown: &after[..close],
                answer: true,
            });
        }
        offset += open + 4;
        rest = &rest[open + 4..];
    }
    None
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use rune::{Cx, ElementInfo, Env, Runtime};

    use super::*;

    thread_local! {
        /// The card the test view draws. `Runtime` takes a plain function, so the source travels
        /// through a thread local: every test runs on its own thread.
        static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
    }

    #[derive(Clone)]
    struct Card {
        note: String,
        source: String,
        emphasize: bool,
    }

    fn card_view(state: &State, _cx: &mut Cx<State>) -> El {
        let theme = state.theme(true);
        let card = CARD
            .with(|cell| cell.borrow().clone())
            .expect("a test card");
        if card.emphasize {
            render_front(&theme, state, &card.note, &card.source, "card")
        } else {
            render_back(&theme, state, &card.note, &card.source, "card")
        }
    }

    /// A state over the sample vault, which holds a picture for the embed tests.
    fn shell() -> State {
        State::open_with(vec![crate::fixture::root()], true, false)
    }

    /// One rendered side of a card, with the source the view function reads.
    fn render(source: &str, emphasize: bool) -> Runtime<State> {
        let state = shell();
        CARD.with(|cell| {
            *cell.borrow_mut() = Some(Card {
                note: "Deck.md".to_owned(),
                source: source.to_owned(),
                emphasize,
            })
        });
        let mut rt = Runtime::new(state, card_view, (900.0, 1200.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }

    fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("{key} is drawn"))
    }

    fn texts(rt: &Runtime<State>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|element| element.text.clone())
            .collect()
    }

    /// The inline plan for the only paragraph of `source`, which is what its text element draws,
    /// and the theme it was planned with.
    fn plan(source: &str) -> (Flow, Theme) {
        let state = shell();
        let theme = state.theme(true);
        let cx = Ctx {
            theme: &theme,
            state: &state,
            note: "Deck.md",
            emphasize: true,
        };
        let document = parse(source);
        let Some(Block {
            kind: BlockKind::Paragraph(inlines),
            ..
        }) = document.blocks.first()
        else {
            panic!("{source:?} is one paragraph");
        };
        let ink = Ink {
            font: cx.body(),
            color: cx.theme.text_normal,
            small: cx.small(),
        };
        (flow(&cx, inlines, ink), theme)
    }

    #[test]
    fn paragraphs_draw_their_text_under_one_key_per_block() {
        let rt = render("What is a mutex?\n\nA **mutual** exclusion lock.", true);
        assert!(element(&rt, "card").rect[2] > 0.0);
        let front = element(&rt, "card:block-0");
        assert_eq!(front.text.as_deref(), Some("What is a mutex?"));
        let back = element(&rt, "card:block-1");
        assert_eq!(back.text.as_deref(), Some("A mutual exclusion lock."));
        assert!(
            rt.elements()
                .iter()
                .all(|element| element.key.as_deref() != Some("card:block-2")),
            "two paragraphs draw two blocks"
        );
    }

    #[test]
    fn bold_italic_strike_and_inline_code_style_their_runs() {
        let (flow, theme) = plan("**bold** *italic* ~~gone~~ `code`");
        assert_eq!(flow.text, "bold italic gone code");
        let weight = flow
            .spans
            .iter()
            .find(|span| span.weight == Some(600.0))
            .expect("a bold span");
        assert_eq!(
            &flow.text[weight.start as usize..weight.end as usize],
            "bold"
        );
        let italic = flow
            .spans
            .iter()
            .find(|span| span.italic)
            .expect("an italic span");
        assert_eq!(
            &flow.text[italic.start as usize..italic.end as usize],
            "italic"
        );
        let mono = flow
            .spans
            .iter()
            .find(|span| span.mono)
            .expect("a monospace span");
        assert_eq!(&flow.text[mono.start as usize..mono.end as usize], "code");
        assert_eq!(mono.bg, Some(theme.code_bg), "inline code keeps its pill");
        assert_eq!(flow.strikes.len(), 1);
        assert_eq!(&flow.text[flow.strikes[0].0..flow.strikes[0].1], "gone");
    }

    #[test]
    fn a_fenced_block_draws_on_the_code_surface() {
        let rt = render("```rust\nfn main() {}\n```", false);
        let theme = rt.state.theme(true);
        let code = element(&rt, "card:block-0");
        assert_eq!(code.fill, theme.code_bg);
        assert_eq!(code.border_color, Some(theme.border));
        assert!(texts(&rt).iter().any(|text| text == "fn main() {}"));
        let inner = rt
            .elements()
            .into_iter()
            .find(|element| element.text.as_deref() == Some("fn main() {}"))
            .expect("the code text");
        assert_eq!(
            inner.text_style.expect("code style").size,
            theme.code_size + 1.0
        );
        assert!(
            texts(&rt).iter().any(|text| text == "rust"),
            "the fence's language names the block"
        );
        let bare = render("```\nplain\n```", false);
        assert!(
            bare.find("card:block-0:lang").is_none(),
            "a fence without a language draws no header"
        );
    }

    #[test]
    fn lists_draw_bullets_numbers_and_task_boxes() {
        let rt = render("- one\n- two\n\n1. first\n\n- [x] done\n- [ ] later", false);
        let texts = texts(&rt);
        assert!(texts.iter().any(|text| text == "\u{2022}"));
        assert!(texts.iter().any(|text| text == "1."));
        assert!(texts.iter().any(|text| text == "one"));
        assert!(texts.iter().any(|text| text == "later"));
        assert_eq!(element(&rt, "card:block-2:task-0").role, "checkbox");
        assert_eq!(element(&rt, "card:block-2:task-1").role, "checkbox");
    }

    #[test]
    fn a_quote_draws_the_accent_rule() {
        let rt = render("> quoted words", false);
        let theme = rt.state.theme(true);
        let quote = element(&rt, "card:block-0");
        assert_eq!(quote.border_color, Some(theme.accent.alpha(0.7)));
        assert!(texts(&rt).iter().any(|text| text == "quoted words"));
    }

    #[test]
    fn a_callout_keeps_its_tint_title_and_body() {
        let rt = render("> [!warning] Careful\n> the body", false);
        let callout = element(&rt, "card:block-0");
        assert_eq!(callout.fill, tone("#e0b341").alpha(0.10));
        let texts = texts(&rt);
        assert!(texts.iter().any(|text| text == "Careful"));
        assert!(texts.iter().any(|text| text == "the body"));
    }

    #[test]
    fn a_gfm_table_draws_through_the_shared_frame() {
        let rt = render(
            "| Sides | Degrees |\n| --- | ---: |\n| Triangle | 180 |",
            false,
        );
        let theme = rt.state.theme(true);
        let frame = element(&rt, "card:block-0");
        assert_eq!(frame.border_color, Some(theme.border));
        assert_eq!(frame.fill, theme.bg_primary);
        let texts = texts(&rt);
        for cell in ["Sides", "Degrees", "Triangle", "180"] {
            assert!(texts.iter().any(|text| text == cell), "{cell} is drawn");
        }
    }

    #[test]
    fn formulas_draw_inline_and_as_a_centered_block() {
        let (flow, _) = plan("moves as $v = d/t$ per second");
        assert_eq!(flow.text, "moves as v = d/t per second");
        let math = flow
            .spans
            .iter()
            .find(|span| span.mono)
            .expect("a monospace formula");
        assert_eq!(
            &flow.text[math.start as usize..math.end as usize],
            "v = d/t"
        );
        assert!(
            flow.boxes
                .iter()
                .any(|(range, _)| &flow.text[range.clone()] == "v = d/t"),
            "an inline formula keeps a badge"
        );

        let rt = render("$$x = \\frac{1}{2}$$", false);
        let block = element(&rt, "card:block-0");
        assert_eq!(block.fill, rt.state.theme(true).code_bg);
        assert!(
            texts(&rt).iter().any(|text| text == "x = 1/2"),
            "the display formula draws formatted, not as LaTeX source"
        );

        let (flow, _) = plan("area $\\pi r^2$ and $\\alpha_i$");
        assert_eq!(flow.text, "area π r² and αᵢ");
    }

    #[test]
    fn a_cloze_blank_and_its_answer_draw_accent_pills() {
        let (front, theme) = plan("The [...] handshake has three steps");
        assert_eq!(front.text, "The ... handshake has three steps");
        let blank = front
            .boxes
            .iter()
            .find(|(range, _)| &front.text[range.clone()] == "...")
            .expect("the blank draws a pill");
        assert_eq!(blank.1.bg_color(), Some(theme.accent_soft));
        assert_eq!(blank.1.border_ring(), Some((theme.accent, 1.0)));
        let blank_text = front
            .spans
            .iter()
            .find(|span| span.color == Some(theme.accent))
            .expect("the blank writes in the accent colour");
        assert_eq!(
            &front.text[blank_text.start as usize..blank_text.end as usize],
            "..."
        );

        let (back, theme) = plan("The TCP ==3==-way handshake has three steps");
        assert_eq!(back.text, "The TCP 3-way handshake has three steps");
        let answer = back
            .boxes
            .iter()
            .find(|(range, _)| &back.text[range.clone()] == "3")
            .expect("the answer draws a pill");
        assert_eq!(answer.1.bg_color(), Some(theme.accent_soft));
        assert_eq!(answer.1.border_ring(), Some((theme.accent, 1.0)));
        assert!(
            back.spans
                .iter()
                .any(|span| span.weight == Some(600.0) && span.color == Some(theme.text_normal)),
            "the answer pops in the body colour at 600"
        );
    }

    #[test]
    fn markers_that_are_not_cloze_stay_text() {
        for source in ["a == b", "====", "[] and [..] and [..]"] {
            let (flow, _) = plan(source);
            assert!(
                flow.boxes.is_empty(),
                "{source:?} is not a cloze marker and draws no pill"
            );
            assert_eq!(flow.text, source, "{source:?} keeps its text");
        }
    }

    #[test]
    fn an_image_embed_draws_the_picture_and_a_missing_one_a_badge() {
        let rt = render("![[Assets/margen-diagram.png]]\n\n![[Nowhere.png]]", false);
        let picture = element(&rt, "card:block-0");
        assert_eq!(
            picture.label.as_deref(),
            Some("Assets/margen-diagram.png"),
            "the picture names itself for tools"
        );
        assert!(picture.rect[2] > 0.0 && picture.rect[3] > 0.0);

        let missing = element(&rt, "card:block-1");
        assert_eq!(missing.label.as_deref(), Some("Missing embed Nowhere.png"));
        assert_eq!(missing.border_color, Some(rt.state.theme(true).warning));
        assert!(texts(&rt).iter().any(|text| text == "Nowhere.png"));
    }

    #[test]
    fn a_markdown_image_resolves_against_the_note() {
        let rt = render("![a diagram](Assets/margen-diagram.png)", false);
        let picture = element(&rt, "card:block-0");
        assert_eq!(picture.label.as_deref(), Some("a diagram"));
        assert!(picture.rect[2] > 0.0);

        let escaped = render("![a diagram](Assets/margen%2Ddiagram.png)", false);
        let decoded = element(&escaped, "card:block-0");
        assert_eq!(
            decoded.label.as_deref(),
            Some("a diagram"),
            "a percent-encoded destination finds the file"
        );
    }

    #[test]
    fn an_empty_card_draws_its_key_and_nothing_else() {
        let rt = render("", false);
        assert!(element(&rt, "card").rect[2] > 0.0);
        assert!(
            rt.elements()
                .iter()
                .all(|element| element.key.as_deref() != Some("card:block-0")),
            "an empty side draws no block"
        );
    }

    #[test]
    fn utf8_text_and_markers_keep_char_boundaries() {
        let (flow, _) = plan("¿Qué es un ==mutex==? — Лок [`código`] and `ünïcode`");
        assert_eq!(flow.text, "¿Qué es un mutex? — Лок [código] and ünïcode");
        let answer = flow
            .boxes
            .iter()
            .find(|(range, _)| &flow.text[range.clone()] == "mutex")
            .expect("the answer is marked");
        assert!(flow.text.is_char_boundary(answer.0.start));
        assert!(flow.text.is_char_boundary(answer.0.end));
        assert!(
            flow.spans
                .iter()
                .all(|span| flow.text.is_char_boundary(span.start as usize)),
            "every span starts on a char boundary"
        );
    }

    #[test]
    fn a_full_card_lays_out_every_block() {
        let rt = render(
            "# Locks\n\n\
             The *fast* `mutex` costs $O(1)$ and reads [the guide](https://example.com).\n\n\
             - [x] taken\n- [ ] free\n\n\
             > [!note] Holding\n> a lock for one line\n\n\
             ```rust\nlet x = 1;\n```\n\n\
             | Field | Cost |\n| --- | ---: |\n| spin | 3 |\n\n\
             $$x^2 + y^2$$\n\n\
             ![[Nowhere.png]]\n",
            false,
        );
        for index in 0..8 {
            let key = format!("card:block-{index}");
            let block = element(&rt, &key);
            assert!(block.rect[2] > 0.0, "{key} has width");
            assert!(block.rect[3] > 0.0, "{key} has height");
        }
        assert!(
            rt.elements()
                .iter()
                .any(|element| element.key.as_deref() == Some("card:block-2:task-0")),
            "the task box is drawn"
        );
    }

    #[test]
    fn emphasize_only_changes_the_plain_paragraph_weight() {
        let answer = render("plain", false);
        let question = render("plain", true);
        let answer = element(&answer, "card:block-0");
        let question = element(&question, "card:block-0");
        assert_eq!(answer.text, question.text);
        assert!(
            question.text_style.expect("weight").weight > answer.text_style.expect("weight").weight
        );
    }
}
