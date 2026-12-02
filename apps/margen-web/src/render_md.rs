use core_markdown::{Block, BlockKind, Inline, TaskState, TokenKind, format_math, highlight_code};
use core_vault::VaultPath;
use rune::{Align, El, Link, Span, TextStyle, Tx, col, el, rich, row, text};

use crate::{WebAppState, theme::Theme};

pub(crate) fn markdown(
    state: &WebAppState,
    t: Theme,
    path: &VaultPath,
    source: &str,
    key: &str,
) -> El {
    Markdown {
        state,
        t,
        path,
        key,
    }
    .blocks(&core_markdown::parse(source).blocks)
}

struct Markdown<'a> {
    state: &'a WebAppState,
    t: Theme,
    path: &'a VaultPath,
    key: &'a str,
}

impl Markdown<'_> {
    fn blocks(&self, blocks: &[Block]) -> El {
        blocks.iter().fold(col().w_full().gap(15.0), |body, block| {
            body.child(self.block(block))
        })
    }

    fn block(&self, block: &Block) -> El {
        let t = self.t;
        let key = format!("{}-{}", self.key, block.span.start);
        let body = TextStyle::new(16.0, 400.0);
        match &block.kind {
            BlockKind::Heading(h) => {
                let size =
                    [32.0, 25.0, 21.0, 18.0, 16.0, 14.0][usize::from(h.level.clamp(1, 6) - 1)];
                self.flow(&h.inlines, TextStyle::new(size, 600.0), &key)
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
                        .py(12.0)
                        .fill(t.surface)
                } else {
                    self.flow(xs, body, &key)
                }
            }
            BlockKind::Quote(blocks) => col()
                .w_full()
                .pl(12.0)
                .border_sides([0.0, 0.0, 0.0, 2.0], t.line)
                .child(self.blocks(blocks)),
            BlockKind::Callout(callout) => col()
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .fill(t.surface)
                .child(self.flow(&callout.title, TextStyle::new(16.0, 600.0), &key))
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
                    .fill(t.surface)
                    .border(1.0, t.line)
                    .radius(4.0)
                    .padding(13.0)
                    .gap(8.0);
                if let Some(lang) = &code.lang {
                    frame = frame.child(t.caption(lang));
                }
                frame.child(
                    rich(code.text.trim_end().to_owned(), spans)
                        .font(TextStyle::new(14.0, 400.0).mono())
                        .color(t.ink)
                        .w_full()
                        .wrap_anywhere(),
                )
            }
            BlockKind::List(list) => {
                list.items
                    .iter()
                    .enumerate()
                    .fold(col().w_full().gap(8.0), |out, (i, item)| {
                        let marker = match item.task {
                            Some(TaskState::Checked) => "[x]".into(),
                            Some(TaskState::Unchecked) => "[ ]".into(),
                            None if list.ordered => {
                                format!("{}.", list.start.saturating_add(i as u64))
                            }
                            None => "•".into(),
                        };
                        out.child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .items_start()
                                .child(text(marker).font(body).color(t.muted).min_w(20.0))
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
                        let line = cells.iter().enumerate().fold(
                            row()
                                .w_full()
                                .role("row")
                                .fill(if i == 0 { t.surface } else { t.bg }),
                            |out, (j, cell)| {
                                let align = match table.alignments.get(j) {
                                    Some(core_markdown::Alignment::Center) => Align::Center,
                                    Some(core_markdown::Alignment::Right) => Align::End,
                                    _ => Align::Start,
                                };
                                out.child(
                                    el().w(0.0)
                                        .grow(1.0)
                                        .padding(8.0)
                                        .role(if i == 0 { "columnheader" } else { "cell" })
                                        .child(
                                            self.flow(
                                                cell,
                                                TextStyle::new(
                                                    13.0,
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
                element = element.link(Link::new(range, id.clone()));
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
                            .color(self.t.accent),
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
                        flow.spans
                            .push(Span::new(start, flow.value.len()).color(self.t.accent));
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
