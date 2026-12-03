use core_markdown::{Block, BlockKind, Inline, TaskState, TokenKind, format_math, highlight_code};
use core_vault::VaultPath;
use rune::{Align, El, Link, LinkPaint, Span, TextStyle, Tx, col, el, icon, rich, row, text};

use crate::{
    WebAppState, icons,
    theme::{RADIUS, Theme},
};

pub(crate) fn markdown(
    state: &WebAppState,
    t: Theme,
    path: &VaultPath,
    source: &str,
    key: &str,
) -> El {
    markdown_sized(state, t, path, source, key, 16.0)
}

/// [`markdown`] with body text at `size` points, as a flashcard's larger type.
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
                // Headings take extra room above so sections read as groups.
                let gap = match &block.kind {
                    _ if i == 0 => 0.0,
                    BlockKind::Heading(h) if h.level <= 2 => 30.0,
                    BlockKind::Heading(_) => 22.0,
                    _ => 16.0,
                };
                body.child(self.block(block).mt(gap))
            })
    }

    fn block(&self, block: &Block) -> El {
        let t = self.t;
        let key = format!("{}-{}", self.key, block.span.start);
        let body = TextStyle::new(self.size, 400.0).lh(self.size * 1.6);
        match &block.kind {
            BlockKind::Heading(h) => {
                let level = usize::from(h.level.clamp(1, 6) - 1);
                let size = [30.0, 23.0, 19.0, 17.0, 16.0, 14.0][level];
                let weight = [720.0, 680.0, 650.0, 640.0, 620.0, 620.0][level];
                let tracking = [-0.6, -0.35, -0.2, -0.1, 0.0, 0.0][level];
                let style = TextStyle::new(size, weight)
                    .tracking(tracking)
                    .lh(size * 1.28);
                let heading = self.flow(&h.inlines, style, &key);
                let heading = if level == 5 {
                    heading.color(t.muted)
                } else {
                    heading
                };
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
                            TokenKind::Keyword | TokenKind::Macro | TokenKind::Tag => t.accent,
                            TokenKind::String => t.green,
                            TokenKind::Number
                            | TokenKind::Type
                            | TokenKind::Property
                            | TokenKind::Function => t.blue,
                            TokenKind::Comment => t.muted,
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
                    frame = frame
                        .child(
                            row()
                                .w_full()
                                .h(34.0)
                                .px(16.0)
                                .center_y()
                                .fill(t.code_head)
                                .child(
                                    text(lang.to_owned())
                                        .font(TextStyle::new(12.0, 500.0).mono())
                                        .color(t.faint),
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
                                el().w(22.0).h(26.0).center().child(
                                    icon(
                                        if done {
                                            &icons::CHECK_SQUARE
                                        } else {
                                            &icons::SQUARE
                                        },
                                        18.0,
                                    )
                                    .color(if done {
                                        t.accent
                                    } else {
                                        t.faint
                                    }),
                                )
                            }
                            None if list.ordered => {
                                text(format!("{}.", list.start.saturating_add(i as u64)))
                                    .font(body.features(crate::theme::TNUM))
                                    .color(t.muted)
                                    .min_w(22.0)
                            }
                            None => el()
                                .w(22.0)
                                .h(26.0)
                                .center()
                                .child(el().w(5.0).h(5.0).radius(2.5).fill(t.faint)),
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
                    col()
                        .w_full()
                        .border(1.0, t.line)
                        .radius(RADIUS)
                        .clip_rounded(RADIUS)
                        .role("table"),
                    |out, (i, cells)| {
                        let line = cells.iter().enumerate().fold(
                            row().w_full().role("row").fill(if i == 0 {
                                t.code_head
                            } else {
                                t.bg
                            }),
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
                                        .role(if i == 0 { "columnheader" } else { "cell" })
                                        .child(
                                            self.flow(
                                                cell,
                                                TextStyle::new(
                                                    14.0,
                                                    if i == 0 { 600.0 } else { 400.0 },
                                                ),
                                                &format!("{key}-{i}-{j}"),
                                            )
                                            .align(align),
                                        ),
                                )
                            },
                        );
                        if i == 0 {
                            out.child(line)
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
                    state.open(path.clone(), tx);
                    if let Some(heading) = heading {
                        tx.scroll_into_view_in(
                            "note-body",
                            format!("note-md-heading-{}", core_markdown::slugify(heading)),
                        );
                    }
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
                            .size(14.0)
                            .color(self.t.ink)
                            .bg(self.t.code_head, 3.0),
                    );
                }
                Inline::Math { text, .. } => {
                    flow.value.push_str(&format_math(text));
                    flow.spans.push(Span::new(start, flow.value.len()).mono());
                }
                Inline::Emphasis(xs) | Inline::Strong(xs) | Inline::Strike(xs) => {
                    self.inline(flow, xs);
                    let end = flow.value.len();
                    let span = Span::new(start, end);
                    match item {
                        Inline::Emphasis(_) => flow.spans.push(span.italic()),
                        Inline::Strong(_) => flow.spans.push(span.weight(600.0)),
                        _ => flow.strikes.push((start, end, Some(self.t.muted))),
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
                        flow.spans.push(
                            Span::new(start, flow.value.len())
                                .color(self.t.accent)
                                .weight(550.0),
                        );
                        flow.links
                            .push((start..flow.value.len(), path.clone(), heading.clone()));
                    } else {
                        flow.spans
                            .push(Span::new(start, flow.value.len()).color(self.t.muted));
                    }
                }
                Inline::Link { children, .. } => self.inline(flow, children),
                Inline::Image { alt, .. } => flow.value.push_str(alt),
                Inline::Tag { name } => {
                    flow.value.push('#');
                    flow.value.push_str(name);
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
