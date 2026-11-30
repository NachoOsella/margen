//! The reading view: a Markdown document drawn as Rune elements.

use std::ops::Range;

use core_markdown::{
    Alignment, Block, BlockKind, Callout, Heading, Inline, List, PropertyValue, Table, TaskState,
    inlines_text,
};
use rune::{Align, Color, El, Link, Span, SpanBox, Tx, col, el, icon, rich, row, text};

use crate::State;
use crate::icons;
use crate::table;
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};

pub fn content(theme: &Theme, state: &State) -> El {
    let mut content = col()
        .key("note-content")
        .w_full()
        .max_w(theme::READABLE_WIDTH)
        .pb(96.0)
        .gap(12.0);

    if let Some(note) = &state.open {
        content = content.child(title(theme, note));
        if !note.document.properties.is_empty() {
            content = content.child(properties(theme, note));
        }
        for (index, block) in note.document.blocks.iter().enumerate() {
            content = content.child(block_view(
                theme,
                state,
                &note.path,
                block,
                &format!("block-{index}"),
            ));
        }
    } else {
        let message = if state.loading {
            "Loading vault..."
        } else {
            "Select a note"
        };
        content = content.child(
            text(message)
                .font(theme::ui(400.0))
                .color(theme.text_faint)
                .mt(8.0),
        );
    }

    if let Some(error) = &state.error {
        content = content.child(error_block(theme, error));
    }

    content
}

fn title(theme: &Theme, note: &LoadedNote) -> El {
    text(vault::note_title(&note.path))
        .key("note-title")
        .font(theme::h1())
        .color(theme.text_normal)
        .w_full()
        .mb(4.0)
}

fn error_block(theme: &Theme, error: &str) -> El {
    el().key("vault-error")
        .w_full()
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.text_faint)
        .pl(12.0)
        .py(4.0)
        .child(
            text(error)
                .font(theme::ui(400.0))
                .color(theme.text_muted)
                .w_full()
                .wrap(),
        )
}

fn properties(theme: &Theme, note: &LoadedNote) -> El {
    if note.document.properties.is_empty() {
        return col();
    }

    let mut block = col().key("properties").w_full().mb(2.0).child(
        text("Properties")
            .font(theme::property_heading())
            .color(theme.text_normal)
            .mb(2.0),
    );

    let count = note.document.properties.len();
    for (index, (name, value)) in note.document.properties.iter().enumerate() {
        let (label, empty) = property_text(value);
        let value_color = if empty {
            theme.text_faint
        } else {
            theme.text_normal
        };
        block = block.child(
            row()
                .key(format!("property-{index}"))
                .w_full()
                .items_start()
                .gap(8.0)
                .py(5.0)
                .mt(2.0)
                .border_sides(
                    [0.0, 0.0, if index + 1 < count { 1.0 } else { 0.0 }, 0.0],
                    theme.border,
                )
                .child(
                    el().w(20.0)
                        .center()
                        .child(icon(property_icon(value), 15.0).color(theme.text_faint)),
                )
                .child(
                    text(name)
                        .font(theme::ui(400.0))
                        .color(theme.text_muted)
                        .w(150.0)
                        .truncate(),
                )
                .child(
                    text(label)
                        .font(theme::ui(400.0))
                        .color(value_color)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    block
}

fn property_icon(value: &PropertyValue) -> &'static rune::Icon {
    match value {
        PropertyValue::List(_) => &icons::PROP_LIST,
        PropertyValue::Date(_) => &icons::CALENDAR,
        PropertyValue::Text(_) => &icons::PROP_TEXT,
        PropertyValue::Number(_) => &icons::PROP_NUMBER,
        PropertyValue::Bool(_) => &icons::PROP_BOOL,
        PropertyValue::Empty => &icons::PROP_EMPTY,
    }
}

fn property_text(value: &PropertyValue) -> (String, bool) {
    match value {
        PropertyValue::Empty => ("Empty".to_owned(), true),
        PropertyValue::List(items) => (
            items
                .iter()
                .map(|item| strip_wikilink(item))
                .collect::<Vec<_>>()
                .join(", "),
            false,
        ),
        _ => (strip_wikilink(&value.text()), false),
    }
}

fn strip_wikilink(value: &str) -> String {
    let value = value.trim();
    if let Some(inner) = value.strip_prefix("[[").and_then(|v| v.strip_suffix("]]")) {
        return inner
            .rsplit_once('|')
            .map_or(inner, |(_, alias)| alias)
            .to_owned();
    }
    value.to_owned()
}

fn block_view(theme: &Theme, state: &State, path: &str, block: &Block, key: &str) -> El {
    match &block.kind {
        BlockKind::Heading(heading) => heading_view(theme, state, heading, block.span.start),
        BlockKind::Paragraph(inlines) => paragraph(theme, state, inlines, block.span.start),
        BlockKind::List(list) => list_view(theme, state, path, list, block.span.start),
        BlockKind::Quote(blocks) => quote_view(theme, state, path, blocks, key),
        BlockKind::Callout(callout) => {
            callout_view(theme, state, path, callout, block.span.start, key)
        }
        BlockKind::CodeBlock(code) => {
            code_block(theme, code.text.trim_end_matches('\n'), block.span.start)
        }
        BlockKind::Table(table) => table_block(theme, state, table, block.span.start),
        BlockKind::ThematicBreak => el().w_full().h(1.0).fill(theme.border).mt(8.0).mb(8.0),
        BlockKind::Html(html) => text(html.clone())
            .font(theme::mono(13.0))
            .color(theme.text_faint)
            .w_full()
            .wrap(),
        BlockKind::FootnoteDefinition(footnote) => col()
            .key(key)
            .w_full()
            .gap(4.0)
            .mt(4.0)
            .child(
                text(format!("[{}]", footnote.label))
                    .font(theme::ui(400.0))
                    .color(theme.text_faint),
            )
            .child(blocks_view(
                theme,
                state,
                path,
                &footnote.blocks,
                &format!("{key}-body"),
            )),
    }
}

fn heading_view(theme: &Theme, state: &State, heading: &Heading, start: usize) -> El {
    let (font, margin) = match heading.level {
        1 => (theme::h1(), 2.0),
        2 => (theme::h2(), 16.0),
        3 => (theme::h3(), 14.0),
        4 => (theme::h4(), 12.0),
        5 => (theme::h5(), 10.0),
        _ => (theme::h6(), 8.0),
    };
    let size = font.size;
    flow(theme, state, &heading.inlines, size * 0.85)
        .into_el(theme, font, theme.text_normal)
        .key(format!("heading-{start}"))
        .w_full()
        .mt(margin)
        .mb(2.0)
}

fn paragraph(theme: &Theme, state: &State, inlines: &[Inline], start: usize) -> El {
    if let [
        Inline::Math {
            text,
            display: true,
        },
    ] = inlines
    {
        return math_block(theme, text, start);
    }
    if let [inline] = inlines {
        match inline {
            Inline::WikiLink {
                target,
                embed: true,
                ..
            } if !target.is_empty() => return embed(theme, target),
            Inline::Image { src, alt } => {
                return embed(theme, if alt.is_empty() { src } else { alt });
            }
            _ => {}
        }
    }
    flow(theme, state, inlines, 14.0)
        .into_el(theme, theme::note(400.0), theme.text_normal)
        .w_full()
        .key(format!("paragraph-{start}"))
}

fn quote_view(theme: &Theme, state: &State, path: &str, blocks: &[Block], key: &str) -> El {
    row()
        .key(key)
        .w_full()
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.accent)
        .pl(14.0)
        .py(2.0)
        .child(blocks_view(
            theme,
            state,
            path,
            blocks,
            &format!("{key}-quote"),
        ))
}

fn callout_view(
    theme: &Theme,
    state: &State,
    path: &str,
    callout: &Callout,
    start: usize,
    key: &str,
) -> El {
    let (tint, glyph) = callout_style(theme, &callout.kind);
    let default_folded = callout.folded.unwrap_or(false);
    let fold_key = format!("{path}:{start}");
    let folded = default_folded ^ state.toggled_callouts.contains(&fold_key);
    let title = callout.title_text();

    let mut header = row()
        .key(format!("callout-header-{start}"))
        .w_full()
        .items_center()
        .gap(8.0)
        .px(12.0)
        .py(8.0);
    if callout.folded.is_some() {
        header = header
            .role("button")
            .label(title.clone())
            .focusable(true)
            .hover_fill(tint.alpha(0.06))
            .on_press(move |s: &mut State| s.toggle_callout(fold_key.clone()));
    }
    header = header.child(icon(glyph, 16.0).color(tint)).child(
        text(title)
            .font(theme::h4())
            .color(theme.text_normal)
            .grow(1.0)
            .truncate(),
    );
    if callout.folded.is_some() {
        header = header.child(
            icon(
                if folded {
                    &icons::CHEVRON_RIGHT
                } else {
                    &icons::CHEVRON_DOWN
                },
                14.0,
            )
            .color(theme.text_faint),
        );
    }

    let mut container = col()
        .key(key)
        .w_full()
        .fill(tint.alpha(0.10))
        .border_sides([0.0, 0.0, 0.0, 3.0], tint)
        .radius(4.0)
        .child(header);
    if !folded {
        container = container.child(col().w_full().px(12.0).pt(2.0).pb(10.0).gap(6.0).child(
            blocks_view(theme, state, path, &callout.blocks, &format!("{key}-body")),
        ));
    }
    container
}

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

fn list_view(theme: &Theme, state: &State, path: &str, list: &List, start: usize) -> El {
    let mut block = col().key(format!("list-{start}")).w_full().gap(4.0);
    for (index, item) in list.items.iter().enumerate() {
        let marker = match item.task {
            Some(task) => task_marker(theme, task, format!("task-{start}-{index}")),
            None if list.ordered => text(format!("{}.", list.start + index as u64))
                .font(theme::note(400.0))
                .color(theme.text_muted)
                .nowrap(),
            None => text("•")
                .font(theme::note(400.0))
                .color(theme.text_muted)
                .nowrap(),
        };
        let content = col().grow(1.0).min_w(0.0).gap(4.0).mt(2.0).children(
            item.blocks.iter().enumerate().map(|(block_index, block)| {
                block_view(
                    theme,
                    state,
                    path,
                    block,
                    &format!("item-{start}-{index}-{block_index}"),
                )
            }),
        );
        block = block.child(
            row()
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
        .label("Task")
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

fn code_block(theme: &Theme, source: &str, start: usize) -> El {
    el().key(format!("code-{start}"))
        .w_full()
        .fill(theme.bg_secondary)
        .radius(4.0)
        .px(12.0)
        .py(10.0)
        .child(
            text(source.to_owned())
                .font(theme::mono(14.0))
                .color(theme.text_normal)
                .w_full()
                .wrap(),
        )
}

fn math_block(theme: &Theme, source: &str, start: usize) -> El {
    row()
        .key(format!("math-{start}"))
        .w_full()
        .fill(theme.bg_secondary)
        .radius(4.0)
        .px(12.0)
        .py(10.0)
        .justify_center()
        .child(
            text(source.to_owned())
                .font(theme::mono(14.0))
                .color(theme.text_muted)
                .wrap(),
        )
}

fn embed(theme: &Theme, target: &str) -> El {
    el().key(format!("embed-{target}"))
        .w_full()
        .h(110.0)
        .fill(theme.bg_secondary)
        .radius(4.0)
        .border(1.0, theme.border)
        .center()
        .child(
            text(target.to_owned())
                .font(theme::mono(13.0))
                .color(theme.text_faint),
        )
}

fn table_block(theme: &Theme, state: &State, table: &Table, start: usize) -> El {
    let columns = table.header.len();
    let weights = table_weights(table);
    let mut headers = Vec::with_capacity(columns);
    for (index, cell) in table.header.iter().enumerate() {
        headers.push(
            cell_text(theme, state, cell, theme::table(500.0), theme.text_muted)
                .align(alignment(table.alignments.get(index).copied())),
        );
    }
    let mut rows = Vec::with_capacity(table.rows.len());
    for row in &table.rows {
        let mut cells = Vec::with_capacity(columns);
        for (index, cell) in row.iter().enumerate() {
            let color = if index == 0 || index + 1 == columns {
                theme.text_normal
            } else {
                theme.text_muted
            };
            cells.push(
                cell_text(theme, state, cell, theme::table(400.0), color)
                    .align(alignment(table.alignments.get(index).copied())),
            );
        }
        rows.push(cells);
    }
    table::view(theme, format!("table-{start}"), headers, rows, &weights)
}

fn cell_text(
    theme: &Theme,
    state: &State,
    inlines: &[Inline],
    font: rune::TextStyle,
    color: Color,
) -> El {
    flow(theme, state, inlines, 11.5)
        .into_el(theme, font, color)
        .w_full()
        .wrap()
}

fn alignment(value: Option<Alignment>) -> Align {
    match value {
        Some(Alignment::Center) => Align::Center,
        Some(Alignment::Right) => Align::End,
        _ => Align::Start,
    }
}

fn table_weights(table: &Table) -> Vec<f32> {
    let columns = table.header.len();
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

fn blocks_view(theme: &Theme, state: &State, path: &str, blocks: &[Block], key: &str) -> El {
    col().key(key).w_full().gap(8.0).children(
        blocks
            .iter()
            .enumerate()
            .map(|(index, block)| block_view(theme, state, path, block, &format!("{key}-{index}"))),
    )
}

/// A run of inline content: text, style spans, strike ranges, tag pills and pressable
/// wikilinks, all indexed by byte offset into the generated text.
struct Flow {
    text: String,
    spans: Vec<Span>,
    links: Vec<(Range<usize>, String)>,
    strikes: Vec<(usize, usize)>,
    boxes: Vec<(Range<usize>, SpanBox)>,
}

impl Flow {
    fn new() -> Self {
        Self {
            text: String::new(),
            spans: Vec::new(),
            links: Vec::new(),
            strikes: Vec::new(),
            boxes: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        self.text.len()
    }

    fn push_inlines(&mut self, theme: &Theme, state: &State, inlines: &[Inline], code_size: f32) {
        for inline in inlines {
            match inline {
                Inline::Text(value) => self.text.push_str(value),
                Inline::Code(value) => {
                    let start = self.len();
                    self.text.push_str(value);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(code_size)
                            .color(theme.text_normal)
                            .bg(theme.code_bg, code_size * 0.1),
                    );
                }
                Inline::Emphasis(children) => {
                    let start = self.len();
                    self.push_inlines(theme, state, children, code_size);
                    self.spans.push(Span::new(start, self.len()).italic());
                }
                Inline::Strong(children) => {
                    let start = self.len();
                    self.push_inlines(theme, state, children, code_size);
                    self.spans.push(Span::new(start, self.len()).weight(600.0));
                }
                Inline::Strike(children) => {
                    let start = self.len();
                    self.push_inlines(theme, state, children, code_size);
                    self.strikes.push((start, self.len()));
                }
                Inline::Link { url, children } => {
                    let start = self.len();
                    if children.is_empty() {
                        self.text.push_str(url);
                    } else {
                        self.push_inlines(theme, state, children, code_size);
                    }
                    self.spans.push(
                        Span::new(start, self.len())
                            .color(theme.link)
                            .underline(theme.link),
                    );
                }
                Inline::WikiLink {
                    target,
                    heading,
                    alias,
                    embed,
                    ..
                } => self.push_wikilink(
                    theme,
                    state,
                    target,
                    heading.as_deref(),
                    alias.as_deref(),
                    *embed,
                ),
                Inline::Tag { name } => {
                    let start = self.len();
                    self.text.push('#');
                    self.text.push_str(name);
                    let range = start..self.len();
                    self.spans.push(
                        Span::new(range.start, range.end)
                            .color(theme.accent)
                            .size(11.5),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new()
                            .bg(theme.accent.alpha(0.10))
                            .radius(999.0)
                            .pad(5.0),
                    ));
                }
                Inline::LineBreak => self.text.push('\n'),
                Inline::SoftBreak => self.text.push('\n'),
                Inline::Image { src, alt } => {
                    let start = self.len();
                    self.text.push_str(if alt.is_empty() { src } else { alt });
                    self.spans
                        .push(Span::new(start, self.len()).color(theme.text_faint));
                }
                Inline::Math { text, .. } => {
                    let start = self.len();
                    self.text.push_str(text);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(code_size)
                            .color(theme.text_muted),
                    );
                }
                Inline::FootnoteReference { label } => {
                    let start = self.len();
                    self.text.push('[');
                    self.text.push_str(label);
                    self.text.push(']');
                    self.spans.push(
                        Span::new(start, self.len())
                            .color(theme.text_faint)
                            .size(12.0),
                    );
                }
                Inline::Html(value) => {
                    let start = self.len();
                    self.text.push_str(value);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(code_size)
                            .color(theme.text_faint),
                    );
                }
            }
        }
    }

    fn push_wikilink(
        &mut self,
        theme: &Theme,
        state: &State,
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
        if embed {
            self.spans
                .push(Span::new(start, end).color(theme.text_muted).italic());
            return;
        }
        let same_note = target.is_empty();
        let resolved = same_note || state.resolve_link(target).is_some();
        if resolved {
            self.spans.push(
                Span::new(start, end)
                    .color(theme.link)
                    .underline(theme.link),
            );
            if !same_note {
                self.links.push((start..end, target.to_owned()));
            }
        } else {
            self.spans.push(
                Span::new(start, end)
                    .color(theme.text_muted)
                    .underline(theme.text_muted),
            );
        }
    }

    fn into_el(self, theme: &Theme, font: rune::TextStyle, color: Color) -> El {
        let Flow {
            text: value,
            spans,
            links,
            strikes,
            boxes,
        } = self;
        let mut element = rich(value, spans)
            .font(font)
            .color(color)
            .w_full()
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
        if !links.is_empty() {
            for (range, target) in links {
                element = element.link(Link::new(range, format!("vault:{target}")));
            }
            element = element.on_link(|state: &mut State, id: &str, _: &mut Tx| {
                if let Some(target) = id.strip_prefix("vault:") {
                    state.open_wikilink(target);
                }
            });
        }
        element
    }
}

fn flow(theme: &Theme, state: &State, inlines: &[Inline], code_size: f32) -> Flow {
    let mut flow = Flow::new();
    flow.push_inlines(theme, state, inlines, code_size);
    flow
}
