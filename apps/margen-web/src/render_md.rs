use std::{borrow::Cow, rc::Rc};

use core_markdown::{Block, BlockKind, Inline, TaskState, TokenKind, format_math, highlight_code};
use core_vault::VaultPath;
use rune::{
    Align, El, GrowthSpec, Link, LinkPaint, Span, TextStyle, Tx, col, el, icon, rich, row, text,
};

use crate::{
    WebAppState, icons,
    theme::{RADIUS, Theme},
};

// Short notes stay fully mounted for accessibility and keyboard traversal. A phone lays out
// about a viewport of rows per commit either way, but a fully mounted note pays for every block
// on each open and scroll frame: a 240-block note opened in 840 ms and scrolled at 730 ms of
// script per 1.5 s at 6x CPU throttle, against 320 ms and 400 ms for a windowed one.
const WINDOW_MIN_BLOCKS: usize = 120;

pub(crate) struct ReaderDocument {
    blocks: Vec<Block>,
    estimated_row_height: Option<f32>,
}

impl ReaderDocument {
    pub(crate) fn new(source: &str) -> Self {
        let blocks = core_markdown::parse(source).blocks;
        let estimated_row_height = (blocks.len() >= WINDOW_MIN_BLOCKS).then(|| {
            // A sample keeps the estimate independent of the note's length: it only steers the
            // scroll extent until rows measure themselves.
            const SAMPLE: usize = 64;
            let stride = blocks.len().div_ceil(SAMPLE);
            let (mut height, mut rows) = (0.0, 0usize);
            for i in (0..blocks.len()).step_by(stride) {
                height += block_gap(i, &blocks[i]) + block_height(&blocks[i]);
                rows += 1;
            }
            (height / rows as f32).max(24.0)
        });
        Self {
            blocks,
            estimated_row_height,
        }
    }

    pub(crate) fn heading_target(&self, heading: &str) -> String {
        let slug = core_markdown::slugify(heading);
        let key = format!("note-md-heading-{slug}");
        if self.estimated_row_height.is_some()
            && let Some(row) = self.blocks.iter().find(|block| has_heading(block, &slug))
        {
            let row_key = reader_row_key("note-md", row);
            if row_key != key {
                return format!("{row_key}/{key}");
            }
        }
        key
    }
}

fn has_heading(block: &Block, slug: &str) -> bool {
    let contains = |blocks: &[Block]| blocks.iter().any(|child| has_heading(child, slug));
    match &block.kind {
        BlockKind::Heading(heading) => heading.id == slug,
        BlockKind::Quote(blocks) => contains(blocks),
        BlockKind::Callout(callout) => contains(&callout.blocks),
        BlockKind::List(list) => list.items.iter().any(|item| contains(&item.blocks)),
        BlockKind::FootnoteDefinition(note) => contains(&note.blocks),
        _ => false,
    }
}

/// The reading view. A long note windows its top-level blocks, so a commit measures only the
/// blocks near the viewport; the parse is shared across commits until the source changes.
pub(crate) fn markdown_reader(
    state: &WebAppState,
    t: Theme,
    path: &VaultPath,
    source: &str,
    key: &str,
) -> El {
    let document = state.note_markdown(path, source);
    let markdown = Markdown {
        state,
        t,
        path,
        key,
        size: 16.0,
    };
    match document.estimated_row_height {
        Some(estimate) => markdown.windowed(document, estimate),
        None => rune::memo(key, (path, state.vault.revision, t.light), || {
            markdown.blocks(&document.blocks)
        }),
    }
}

/// Markdown body text at `size` points, as a flashcard's larger type.
pub(crate) fn markdown_sized(
    state: &WebAppState,
    t: Theme,
    path: &VaultPath,
    source: &str,
    key: &str,
    size: f32,
) -> El {
    Markdown {
        state,
        t,
        path,
        key,
        size,
    }
    .blocks(&core_markdown::parse(source).blocks)
}

struct Markdown<'a> {
    state: &'a WebAppState,
    t: Theme,
    path: &'a VaultPath,
    key: &'a str,
    size: f32,
}

impl Markdown<'_> {
    fn blocks(&self, blocks: &[Block]) -> El {
        blocks
            .iter()
            .enumerate()
            .fold(col().w_full(), |body, (i, block)| {
                body.child(self.block(block).mt(block_gap(i, block)))
            })
    }

    /// Top-level blocks as virtual rows inside the note's scroll viewport.
    ///
    /// Each row carries its own top padding instead of a margin: only mounted rows take part in
    /// layout, and their measured height must include the gap. Heading rows use the heading's key
    /// so a `#heading` link can reveal one that is outside the mounted window. The region and its
    /// article rows keep the accessibility tree's set size and each block's place in it.
    fn windowed(&self, document: Rc<ReaderDocument>, estimate: f32) -> El {
        let count = document.blocks.len();
        let path = self.path.clone();
        let key = self.key.to_owned();
        let version = (self.state.vault.revision, path.clone());
        let row_version = (version.clone(), self.t.light);
        let keys = Rc::clone(&document);
        let key_name = key.clone();
        col()
            .key(key.clone())
            .w_full()
            .role("region")
            .growth(GrowthSpec::default())
            .virtual_rows(
                count,
                estimate,
                move |_: &WebAppState, i| Cow::Owned(reader_row_key(&key_name, &keys.blocks[i])),
                move |s: &WebAppState, i| {
                    let block = &document.blocks[i];
                    let markdown = Markdown {
                        state: s,
                        t: Theme::new(s.light),
                        path: &path,
                        key: &key,
                        size: 16.0,
                    };
                    // A row that stays mounted across commits keeps its built block: scrolling
                    // then only builds the rows entering the window, and a mounted code block is
                    // tokenized once instead of once per frame.
                    rune::memo(reader_row_key(&key, block), (&row_version, i), || {
                        col()
                            .w_full()
                            .role("article")
                            .position_in_set(i + 1, count)
                            .pt(block_gap(i, block))
                            .child(markdown.block(block))
                    })
                },
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.5, 0.25)
    }

    fn block(&self, block: &Block) -> El {
        let t = self.t;
        let key = format!("{}-{}", self.key, block.span.start);
        let body = TextStyle::new(self.size, 400.0).mono().lh(self.size * 1.6);
        match &block.kind {
            BlockKind::Heading(h) => {
                let level = usize::from(h.level.clamp(1, 6) - 1);
                let size = [30.0, 24.0, 20.0, 18.0, 16.5, 15.0][level];
                let weight = [700.0, 680.0, 650.0, 640.0, 620.0, 620.0][level];
                let tracking = [-0.4, -0.25, -0.15, -0.1, 0.0, 0.0][level];
                let style = TextStyle::new(size, weight)
                    .mono()
                    .tracking(tracking)
                    .lh(size * 1.28);
                let heading = self.flow(&h.inlines, style, &key).color(t.headings[level]);
                heading
                    .key(format!("{}-heading-{}", self.key, h.id))
                    .role("heading")
                    .level(u32::from(h.level))
            }
            BlockKind::Paragraph(xs) => {
                if let [
                    Inline::Math {
                        text: formula,
                        display: true,
                    },
                ] = xs.as_slice()
                {
                    text(format_math(formula))
                        .font(body.mono())
                        .color(t.ink)
                        .w_full()
                        .wrap()
                        .align(Align::Center)
                        .py(16.0)
                        .radius(RADIUS)
                        .fill(t.code_bg)
                        .border(1.0, t.line)
                } else if let [inline] = xs.as_slice()
                    && let Some(card) = self.media_embed_card(inline)
                {
                    card
                } else {
                    self.flow(xs, body, &key)
                }
            }
            BlockKind::Quote(blocks) => col()
                .w_full()
                .pl(16.0)
                .pr(14.0)
                .py(12.0)
                .corners([0.0, RADIUS, RADIUS, 0.0])
                .fill(t.quote)
                .border_sides([0.0, 0.0, 0.0, 3.0], t.accent)
                .child(self.blocks(blocks)),
            BlockKind::Callout(callout) => col()
                .w_full()
                .padding(16.0)
                .gap(8.0)
                .radius(RADIUS)
                .fill(t.quote)
                .border(1.0, t.line)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(icon(&icons::ALERT, 15.0).color(t.accent))
                        .child(
                            self.flow(&callout.title, TextStyle::new(15.0, 650.0), &key)
                                .w(0.0)
                                .grow(1.0),
                        ),
                )
                .child(self.blocks(&callout.blocks)),
            BlockKind::CodeBlock(code) => {
                let spans = highlight_code(code.lang.as_deref(), &code.text)
                    .into_iter()
                    .map(|token| {
                        let color = match token.kind {
                            TokenKind::Keyword | TokenKind::Macro | TokenKind::Tag => t.coral,
                            TokenKind::String => t.green,
                            TokenKind::Number => t.marker,
                            TokenKind::Type | TokenKind::Property | TokenKind::Function => t.blue,
                            TokenKind::Comment => t.faint,
                            _ => t.ink,
                        };
                        Span::new(token.range.start, token.range.end).color(color)
                    })
                    .collect::<Vec<_>>();
                let mut frame = col()
                    .w_full()
                    .fill(t.code_bg)
                    .border(1.0, t.line)
                    .radius(RADIUS)
                    .clip_rounded(RADIUS);
                if let Some(lang) = code.lang.as_deref().filter(|lang| !lang.is_empty()) {
                    let is_mermaid = lang.eq_ignore_ascii_case("mermaid");
                    frame =
                        frame
                            .child(
                                row()
                                    .w_full()
                                    .h(32.0)
                                    .px(14.0)
                                    .gap(8.0)
                                    .center_y()
                                    .fill(if is_mermaid { t.surface } else { t.code_head })
                                    .child(
                                        text(if is_mermaid {
                                            "Mermaid".to_owned()
                                        } else {
                                            lang.to_owned()
                                        })
                                        .font(TextStyle::new(12.0, 600.0).mono())
                                        .color(if is_mermaid { t.accent } else { t.faint }),
                                    ),
                            )
                            .child(t.line());
                }
                frame.child(
                    rich(code.text.trim_end().to_owned(), spans)
                        .font(TextStyle::new(13.5, 400.0).mono().lh(21.0))
                        .color(t.ink)
                        .w_full()
                        .padding(16.0)
                        .wrap_anywhere(),
                )
            }
            BlockKind::List(list) => {
                list.items
                    .iter()
                    .enumerate()
                    .fold(col().w_full().gap(8.0), |out, (i, item)| {
                        let marker = match item.task {
                            Some(state) => {
                                let done = state == TaskState::Checked;
                                let mut box_el =
                                    el().size(16.0, 16.0).border(1.0, t.checkbox).center();
                                if done {
                                    box_el = box_el
                                        .fill(t.bg)
                                        .child(el().size(10.0, 10.0).fill(t.checkbox));
                                }
                                el().w(22.0).h(26.0).center().child(box_el)
                            }
                            None if list.ordered => {
                                text(format!("{}.", list.start.saturating_add(i as u64)))
                                    .font(body.features(crate::theme::TNUM))
                                    .color(t.marker)
                                    .min_w(22.0)
                            }
                            None => el()
                                .w(22.0)
                                .h(26.0)
                                .center()
                                .child(el().w(5.0).h(5.0).radius(2.5).fill(t.marker)),
                        };
                        out.child(
                            row()
                                .w_full()
                                .gap(8.0)
                                .items_start()
                                .child(marker)
                                .child(self.blocks(&item.blocks).w(0.0).grow(1.0).shrink()),
                        )
                    })
            }
            BlockKind::Table(table) => std::iter::once(&table.header)
                .chain(&table.rows)
                .enumerate()
                .fold(
                    col().w_full().border(1.0, t.line).role("table"),
                    |out, (i, cells)| {
                        let fill = if i == 0 {
                            t.table_head
                        } else if i % 2 == 1 {
                            t.table_odd
                        } else {
                            t.table_even
                        };
                        let line = cells.iter().enumerate().fold(
                            row().w_full().role("row").fill(fill),
                            |out, (j, cell)| {
                                let align = match table.alignments.get(j) {
                                    Some(core_markdown::Alignment::Center) => Align::Center,
                                    Some(core_markdown::Alignment::Right) => Align::End,
                                    _ => Align::Start,
                                };
                                out.child(
                                    el().w(0.0)
                                        .grow(1.0)
                                        .px(12.0)
                                        .py(9.0)
                                        .border_sides(
                                            [
                                                0.0,
                                                if j + 1 < cells.len() { 1.0 } else { 0.0 },
                                                0.0,
                                                0.0,
                                            ],
                                            t.line,
                                        )
                                        .role(if i == 0 { "columnheader" } else { "cell" })
                                        .child(
                                            self.flow(
                                                cell,
                                                TextStyle::new(
                                                    14.0,
                                                    if i == 0 { 600.0 } else { 400.0 },
                                                )
                                                .mono(),
                                                &format!("{key}-{i}-{j}"),
                                            )
                                            .align(align),
                                        ),
                                )
                            },
                        );
                        if i == 0 {
                            out.child(line.border_sides([0.0, 0.0, 2.0, 0.0], t.line))
                        } else {
                            out.child(t.line()).child(line)
                        }
                    },
                ),
            BlockKind::ThematicBreak => t.line(),
            BlockKind::Html(raw) => text(raw.clone())
                .font(body.mono())
                .color(t.muted)
                .w_full()
                .wrap(),
            BlockKind::FootnoteDefinition(note) => col()
                .w_full()
                .gap(4.0)
                .child(t.caption(format!("[{}]", note.label)))
                .child(self.blocks(&note.blocks)),
        }
    }

    fn media_embed_card(&self, inline: &Inline) -> Option<El> {
        let (target, meta, is_pdf) = match inline {
            Inline::WikiLink {
                target,
                heading,
                alias,
                embed: true,
                ..
            } if !target.is_empty() => {
                let lower = target.to_ascii_lowercase();
                let is_pdf = lower.ends_with(".pdf");
                let is_img = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"]
                    .iter()
                    .any(|ext| lower.ends_with(ext));
                if !is_pdf && !is_img {
                    return None;
                }
                let detail = alias
                    .as_deref()
                    .or(heading.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                (target.as_str(), detail, is_pdf)
            }
            Inline::Image { src, alt } if !src.is_empty() => {
                let detail = (!alt.trim().is_empty()).then(|| alt.trim().to_owned());
                (
                    src.as_str(),
                    detail,
                    src.to_ascii_lowercase().ends_with(".pdf"),
                )
            }
            _ => return None,
        };
        let t = self.t;
        let name = target.rsplit('/').next().unwrap_or(target).to_owned();
        let badge = if is_pdf { "PDF" } else { "IMAGE" };
        let badge_ink = if is_pdf { t.bold } else { t.accent };
        let mut content = col().w(0.0).grow(1.0).gap(2.0).child(
            text(name)
                .font(TextStyle::new(14.0, 600.0).mono())
                .color(t.ink)
                .truncate(),
        );
        if let Some(detail) = meta {
            content = content.child(
                text(detail)
                    .font(TextStyle::new(12.5, 400.0).mono())
                    .color(t.muted)
                    .truncate(),
            );
        }
        Some(
            row()
                .w_full()
                .items_center()
                .gap(12.0)
                .px(14.0)
                .py(12.0)
                .radius(RADIUS)
                .fill(t.surface)
                .border(1.0, t.line)
                .child(
                    el().px(7.0)
                        .py(3.0)
                        .radius(4.0)
                        .fill(badge_ink.alpha(0.14))
                        .border(1.0, badge_ink.alpha(0.35))
                        .child(
                            text(badge)
                                .font(TextStyle::new(10.5, 700.0).mono())
                                .color(badge_ink)
                                .nowrap(),
                        ),
                )
                .child(content),
        )
    }

    fn flow(&self, inlines: &[Inline], style: TextStyle, key: &str) -> El {
        let mut flow = Flow::default();
        self.inline(&mut flow, inlines);
        let mut element = rich(flow.value, flow.spans)
            .font(style)
            .color(self.t.ink)
            .w_full()
            .wrap_anywhere()
            .strikes(flow.strikes);
        if !flow.links.is_empty() {
            let mut targets = Vec::with_capacity(flow.links.len());
            for (i, (range, path, heading)) in flow.links.into_iter().enumerate() {
                let id = format!("{key}-link-{i}");
                element = element.link(
                    Link::new(range, id.clone())
                        .hover(LinkPaint::new().underline(self.t.accent))
                        .pressed(LinkPaint::new().bg(self.t.accent_soft)),
                );
                targets.push((id, path, heading));
            }
            element = element.on_link(move |state: &mut WebAppState, id, tx: &mut Tx| {
                if let Some((_, path, heading)) = targets.iter().find(|(key, _, _)| key == id) {
                    state.open_at(path.clone(), heading.as_deref(), tx);
                }
            });
        }
        element
    }

    fn inline(&self, flow: &mut Flow, items: &[Inline]) {
        for item in items {
            let start = flow.value.len();
            match item {
                Inline::Text(s) | Inline::Html(s) => flow.value.push_str(s),
                Inline::LineBreak => flow.value.push('\n'),
                Inline::SoftBreak => flow.value.push(' '),
                Inline::Code(s) => {
                    flow.value.push_str(s);
                    flow.spans.push(
                        Span::new(start, flow.value.len())
                            .mono()
                            .size(14.5)
                            .color(self.t.code_ink)
                            .bg(self.t.code_bg, 3.0),
                    );
                }
                Inline::Math { text, .. } => {
                    flow.value.push_str(&format_math(text));
                    flow.spans.push(Span::new(start, flow.value.len()).mono());
                }
                Inline::Highlight(xs) => {
                    self.inline(flow, xs);
                    let end = flow.value.len();
                    flow.spans.insert(
                        0,
                        Span::new(start, end)
                            .color(self.t.highlight_fg)
                            .bg(self.t.highlight_bg, 2.0),
                    );
                }
                Inline::Underline(xs) => {
                    self.inline(flow, xs);
                    let end = flow.value.len();
                    flow.spans.push(
                        Span::new(start, end)
                            .color(self.t.bold)
                            .underline(self.t.bold),
                    );
                }
                Inline::Emphasis(xs) | Inline::Strong(xs) | Inline::Strike(xs) => {
                    let at = flow.spans.len();
                    self.inline(flow, xs);
                    let end = flow.value.len();
                    let span = Span::new(start, end);
                    match item {
                        Inline::Emphasis(_) => {
                            flow.spans.insert(at, span.italic().color(self.t.italic))
                        }
                        Inline::Strong(_) => {
                            flow.spans.insert(at, span.weight(600.0).color(self.t.bold))
                        }
                        _ => {
                            flow.spans.insert(at, span.color(self.t.muted));
                            flow.strikes.push((start, end, Some(self.t.muted)));
                        }
                    }
                }
                Inline::WikiLink {
                    target,
                    heading,
                    alias,
                    ..
                } => {
                    let name = alias.as_deref().unwrap_or(if target.is_empty() {
                        heading.as_deref().unwrap_or_default()
                    } else {
                        target
                    });
                    flow.value.push_str(name);
                    let path = if target.is_empty() {
                        Some(self.path)
                    } else {
                        self.state.vault.index.resolve(self.path, target)
                    };
                    if let Some(path) = path.filter(|path| self.state.vault.note(path).is_some()) {
                        flow.spans
                            .push(Span::new(start, flow.value.len()).color(self.t.link));
                        flow.links
                            .push((start..flow.value.len(), path.clone(), heading.clone()));
                    } else {
                        flow.spans
                            .push(Span::new(start, flow.value.len()).color(self.t.muted));
                    }
                }
                Inline::Link { children, .. } => {
                    let at = flow.spans.len();
                    self.inline(flow, children);
                    flow.spans.insert(
                        at,
                        Span::new(start, flow.value.len()).color(self.t.link_external),
                    );
                }
                Inline::Image { alt, .. } => flow.value.push_str(alt),
                Inline::Tag { name } => {
                    flow.value.push('#');
                    flow.value.push_str(name);
                    flow.spans.push(
                        Span::new(start, flow.value.len())
                            .color(self.t.tag_ink)
                            .bg(self.t.tag_bg, 5.0),
                    );
                }
                Inline::FootnoteReference { label } => {
                    flow.value.push('[');
                    flow.value.push_str(label);
                    flow.value.push(']');
                }
            }
        }
    }
}

#[derive(Default)]
struct Flow {
    value: String,
    spans: Vec<Span>,
    strikes: Vec<(usize, usize, Option<rune::Color>)>,
    links: Vec<(std::ops::Range<usize>, VaultPath, Option<String>)>,
}

/// The space above a top-level block; headings take extra room so sections read as groups.
fn block_gap(i: usize, block: &Block) -> f32 {
    match &block.kind {
        _ if i == 0 => 0.0,
        BlockKind::Heading(h) if h.level <= 2 => 30.0,
        BlockKind::Heading(_) => 22.0,
        _ => 16.0,
    }
}

/// A virtual row's key: a heading's anchor, so `[[note#heading]]` can reveal an unmounted row.
fn reader_row_key(key: &str, block: &Block) -> String {
    match &block.kind {
        BlockKind::Heading(h) => format!("{key}-heading-{}", h.id),
        _ => format!("{key}-{}", block.span.start),
    }
}

/// Rough row heights for the rows a scroll has not measured yet. They only steer the scroll
/// extent; mounted rows replace them with their measured height.
fn block_height(block: &Block) -> f32 {
    match &block.kind {
        BlockKind::Heading(h) => {
            let level = usize::from(h.level.clamp(1, 6) - 1);
            [30.0, 23.0, 19.0, 17.0, 16.0, 14.0][level] * 1.28
        }
        BlockKind::Paragraph(inlines) => {
            let lines = (inline_len(inlines) as f32 / 62.0).ceil().max(1.0);
            lines * 25.6
        }
        BlockKind::Quote(blocks) => {
            24.0 + blocks.iter().map(block_height).sum::<f32>() + blocks.len() as f32 * 16.0
        }
        BlockKind::Callout(callout) => {
            48.0 + callout.blocks.iter().map(block_height).sum::<f32>()
                + callout.blocks.len() as f32 * 16.0
        }
        BlockKind::CodeBlock(code) => {
            let head = if code.lang.as_deref().is_some_and(|lang| !lang.is_empty()) {
                34.0
            } else {
                0.0
            };
            code.text.lines().count().max(1) as f32 * 21.0 + 32.0 + head
        }
        BlockKind::List(list) => {
            list.items
                .iter()
                .map(|item| item.blocks.iter().map(block_height).sum::<f32>() + 8.0)
                .sum::<f32>()
                + 16.0
        }
        BlockKind::Table(table) => (table.rows.len() + 1) as f32 * 40.0,
        BlockKind::ThematicBreak => 2.0,
        BlockKind::Html(raw) => raw.lines().count().max(1) as f32 * 24.0,
        BlockKind::FootnoteDefinition(note) => {
            20.0 + note.blocks.iter().map(block_height).sum::<f32>()
        }
    }
}

fn inline_len(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => text.chars().count(),
            Inline::LineBreak | Inline::SoftBreak => 1,
            Inline::Emphasis(nested)
            | Inline::Strong(nested)
            | Inline::Strike(nested)
            | Inline::Highlight(nested)
            | Inline::Underline(nested) => inline_len(nested),
            Inline::Link { children, .. } => inline_len(children),
            Inline::WikiLink {
                target,
                heading,
                alias,
                ..
            } => alias
                .as_deref()
                .unwrap_or(if target.is_empty() {
                    heading.as_deref().unwrap_or_default()
                } else {
                    target
                })
                .chars()
                .count(),
            Inline::Image { alt, .. } => alt.chars().count(),
            Inline::Math { text, .. } => text.chars().count(),
            Inline::Tag { name } => name.chars().count() + 1,
            Inline::FootnoteReference { label } => label.chars().count() + 2,
        })
        .sum()
}
