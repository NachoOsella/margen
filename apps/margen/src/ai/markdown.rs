//! Markdown for AI chat replies, drawn for a 300–420 px right sidebar.
//!
//! Replies stream in a few characters at a time and the panel redraws every frame, so the
//! parsed document is cached by source: a frame that draws the same reply again reuses its AST
//! instead of parsing it. The renderer reuses the reading view's code highlighting, callout
//! tones and table layout, at the sidebar's compact interface sizes, and never touches disk.
//!
//! Wikilinks cannot be resolved here (the renderer has no vault access), so every `[[link]]`
//! draws in the accent and hands its target to [`MarkdownActions::on_open_wikilink`], which
//! decides whether to open, preview or offer to create the note.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use core_markdown::{
    Alignment, Block, BlockKind, Callout, CodeBlock, Document, Inline, List, Table, TaskState,
    inlines_text,
};
use rune::{Align, Color, El, Link, Span, SpanBox, TextStyle, Tx, col, el, icon, rich, row, text};

use crate::State;
use crate::icons;
use crate::theme::Theme;
use crate::widgets::{self, Tier};

/// How many parsed replies the cache keeps. A chat shows a few dozen messages at most, and a
/// streaming reply replaces its own entry's slot as older partial sources age out.
pub const CACHE_CAPACITY: usize = 64;

/// Lists and quotes indent up to this depth; deeper levels share the last indent so text keeps
/// room in a narrow sidebar.
const MAX_INDENT_DEPTH: u32 = 4;
/// Nothing deeper is drawn, so a hostile reply cannot exhaust the stack.
const MAX_DEPTH: u32 = 32;
/// A table narrower than this many points per column scrolls sideways instead of squeezing.
const TABLE_COLUMN_MIN: f32 = 96.0;
/// Separates a link kind, its occurrence and its payload inside a link id.
const ID_SEP: char = '\u{1f}';

/// Parsed chat replies keyed by their source, so redrawing a message never re-parses it.
///
/// The cache is interior-mutable because views only get `&State`. It is not `Sync`: it lives
/// on the UI thread with the rest of the panel's state.
#[derive(Default)]
pub struct MarkdownCache {
    entries: RefCell<VecDeque<CacheEntry>>,
    hits: Cell<u64>,
    misses: Cell<u64>,
}

struct CacheEntry {
    len: usize,
    hash: u64,
    /// The exact source, so a hash collision can never draw another reply's document.
    source: Box<str>,
    document: Arc<Document>,
}

impl MarkdownCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The parsed document for `source`, from the cache when this exact text was parsed
    /// recently. Keeps the [`CACHE_CAPACITY`] most recently used entries.
    pub fn parse(&self, source: &str) -> Arc<Document> {
        let len = source.len();
        let hash = source_hash(source);
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries
            .iter()
            .position(|entry| entry.len == len && entry.hash == hash && &*entry.source == source)
        {
            self.hits.set(self.hits.get() + 1);
            let entry = entries.remove(index).expect("index came from position");
            let document = Arc::clone(&entry.document);
            entries.push_back(entry);
            return document;
        }
        self.misses.set(self.misses.get() + 1);
        let document = Arc::new(core_markdown::parse(source));
        while entries.len() >= CACHE_CAPACITY {
            entries.pop_front();
        }
        entries.push_back(CacheEntry {
            len,
            hash,
            source: source.into(),
            document: Arc::clone(&document),
        });
        document
    }

    /// How many documents the cache holds.
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.borrow().is_empty()
    }

    /// Cache hits and misses since the cache was made, for tests and the perf overlay.
    pub fn stats(&self) -> (u64, u64) {
        (self.hits.get(), self.misses.get())
    }

    /// Drops every cached document, such as when a chat session is cleared.
    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
    }
}

fn source_hash(source: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// What the renderer's controls do. Plain function pointers keep the struct `Copy`, so a view
/// passes one value down every nested block.
#[derive(Clone, Copy)]
pub struct MarkdownActions {
    /// A `[[wikilink]]` was pressed. The payload is the target, with `#heading` appended when
    /// the link names one (`Note#Heading`), or just `#Heading` for a same-note link.
    pub on_open_wikilink: fn(&mut State, &mut Tx, String),
    /// Insert a fenced block's code (without fences) into the active note.
    pub on_insert_code: fn(&mut State, &mut Tx, String),
    /// Accessible name and text of a code block's Copy button.
    pub copy_label: &'static str,
    /// Accessible name and text of a code block's Insert button.
    pub insert_label: &'static str,
}

/// Draws a parsed chat reply. `source` is the text `doc` was parsed from; `key_prefix` must be
/// unique per message (for example `ai:msg:12`) so every block and link key stays unique.
pub fn render_markdown(
    theme: &Theme,
    key_prefix: &str,
    doc: &Document,
    source: &str,
    actions: MarkdownActions,
) -> El {
    let _ = source; // Spans index the source; the renderer itself only needs the AST.
    let cx = Cx {
        theme,
        actions,
        key_prefix,
        links: Cell::new(0),
    };
    let root = col().key(format!("{key_prefix}:md")).w_full().gap(8.0);
    if doc.blocks.is_empty() {
        return root;
    }
    blocks(&cx, root, &doc.blocks, key_prefix, 0)
}

struct Cx<'a> {
    theme: &'a Theme,
    actions: MarkdownActions,
    key_prefix: &'a str,
    /// Link occurrences in document order, so two links to one note get distinct ids.
    links: Cell<usize>,
}

impl Cx<'_> {
    fn scale(&self) -> f32 {
        self.theme.ui_scale()
    }

    fn body(&self) -> TextStyle {
        let s = self.scale();
        self.theme.ui_at(13.0 * s, 400.0).lh((19.5 * s).round())
    }

    fn small(&self) -> TextStyle {
        let s = self.scale();
        self.theme.ui_at(11.5 * s, 500.0).lh((15.0 * s).round())
    }

    fn code(&self) -> TextStyle {
        let s = self.scale();
        self.theme.mono_at(12.0 * s).lh((17.5 * s).round())
    }

    fn code_size(&self) -> f32 {
        12.0 * self.scale()
    }

    fn heading(&self, level: u8) -> TextStyle {
        let size = match level {
            1 => 16.5,
            2 => 15.5,
            3 => 14.5,
            _ => 13.5,
        } * self.scale();
        self.theme
            .ui_at(size, if level <= 3 { 650.0 } else { 600.0 })
            .lh((size * 1.35).round())
    }

    fn next_link(&self) -> usize {
        let index = self.links.get();
        self.links.set(index + 1);
        index
    }
}

fn blocks(cx: &Cx, container: El, list: &[Block], key: &str, depth: u32) -> El {
    if depth > MAX_DEPTH {
        return container;
    }
    container.children(
        list.iter()
            .enumerate()
            .map(|(index, block)| block_view(cx, block, &format!("{key}:{index}"), depth)),
    )
}

fn block_view(cx: &Cx, block: &Block, key: &str, depth: u32) -> El {
    let theme = cx.theme;
    match &block.kind {
        BlockKind::Heading(heading) => {
            let level = heading.level.clamp(1, 6);
            let margin = if level <= 2 { 6.0 } else { 3.0 };
            inline_flow(cx, &heading.inlines)
                .into_el(
                    cx,
                    cx.heading(level),
                    theme.md.headings[usize::from(level) - 1],
                )
                .key(format!("{key}:h"))
                .role("heading")
                .mt(margin)
        }
        BlockKind::Paragraph(inlines) => paragraph(cx, inlines, key),
        BlockKind::List(list) => list_view(cx, list, key, depth),
        BlockKind::Quote(inner) => {
            let mut quote = col().key(format!("{key}:quote")).w_full().gap(6.0);
            if depth < MAX_INDENT_DEPTH {
                quote = quote
                    .border_sides([0.0, 0.0, 0.0, 3.0], theme.md.quote)
                    .fill(theme.md.quote_bg)
                    .corners([0.0, 4.0, 4.0, 0.0])
                    .pl(10.0)
                    .pr(6.0)
                    .py(4.0);
            }
            blocks(cx, quote, inner, key, depth + 1)
        }
        BlockKind::Callout(callout) => callout_view(cx, callout, key, depth),
        BlockKind::CodeBlock(code) => code_block(cx, code, key),
        BlockKind::Table(table) => table_view(cx, table, key),
        BlockKind::ThematicBreak => el()
            .key(format!("{key}:hr"))
            .w_full()
            .h(1.0)
            .fill(theme.border)
            .mt(4.0)
            .mb(4.0),
        BlockKind::Html(html) => text(html.clone())
            .key(format!("{key}:html"))
            .font(cx.code())
            .color(theme.text_faint)
            .w_full()
            .wrap()
            .selectable(true),
        BlockKind::FootnoteDefinition(footnote) => {
            let container = col().key(format!("{key}:fn")).w_full().gap(4.0).child(
                text(format!("[{}]", footnote.label))
                    .font(cx.small())
                    .color(theme.text_faint),
            );
            blocks(cx, container, &footnote.blocks, key, depth + 1)
        }
    }
}

fn paragraph(cx: &Cx, inlines: &[Inline], key: &str) -> El {
    if let [
        Inline::Math {
            text: math,
            display: true,
        },
    ] = inlines
    {
        return math_block(cx, math, key);
    }
    inline_flow(cx, inlines)
        .into_el(cx, cx.body(), cx.theme.text_normal)
        .key(format!("{key}:p"))
}

fn math_block(cx: &Cx, source: &str, key: &str) -> El {
    let theme = cx.theme;
    row()
        .key(format!("{key}:math"))
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(7.0)
        .px(10.0)
        .py(8.0)
        .justify_center()
        .child(
            text(core_markdown::format_math(source))
                .font(cx.body())
                .color(theme.text_normal)
                .wrap()
                .selectable(true),
        )
}

fn list_view(cx: &Cx, list: &List, key: &str, depth: u32) -> El {
    let theme = cx.theme;
    let mut container = col().key(format!("{key}:list")).w_full().gap(3.0);
    if depth > MAX_DEPTH {
        return container;
    }
    let indent = depth < MAX_INDENT_DEPTH;
    let line = cx.body().line_height;
    let marker_w = if list.ordered {
        let last = list.start + list.items.len().saturating_sub(1) as u64;
        ((last.to_string().len() + 1) as f32 * 7.5 * cx.scale() + 2.0).ceil()
    } else {
        (12.0 * cx.scale()).ceil()
    };
    for (index, item) in list.items.iter().enumerate() {
        let item_key = format!("{key}:item{index}");
        let marker = match item.task {
            Some(task) => task_marker(cx, task, &item_key),
            None if list.ordered => text(format!("{}.", list.start + index as u64))
                .font(cx.body())
                .color(theme.md.list_marker)
                .nowrap(),
            None => {
                let dot = (5.0 * cx.scale()).round();
                el().size(dot, dot)
                    .radius(dot / 2.0)
                    .fill(theme.md.list_marker)
            }
        };
        let content = blocks(
            cx,
            col().grow(1.0).min_w(0.0).gap(3.0),
            &item.blocks,
            &item_key,
            depth + 1,
        );
        let slot = row().w(marker_w).h(line).items_center();
        let slot = if list.ordered && item.task.is_none() {
            slot.justify_end().pr(2.0)
        } else {
            slot.justify_center()
        };
        let mut item_row = row()
            .key(item_key)
            .w_full()
            .items_start()
            .gap(if item.task.is_some() { 6.0 } else { 4.0 })
            .child(slot.child(marker))
            .child(content);
        if !indent {
            // Past the indent cap a nested list stops stepping right; the marker still shows.
            item_row = item_row.gap(2.0);
        }
        container = container.child(item_row);
    }
    container
}

fn task_marker(cx: &Cx, task: TaskState, key: &str) -> El {
    let theme = cx.theme;
    let checked = task == TaskState::Checked;
    let side = (13.0 * cx.scale()).round();
    el().key(format!("{key}:task"))
        .role("checkbox")
        .label(crate::i18n::t(crate::i18n::Msg::Task))
        .checked(checked)
        .disabled(true)
        .size(side, side)
        .radius((side * 0.27).round())
        .fill(if checked {
            theme.accent
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.5,
            if checked {
                theme.accent
            } else {
                theme.text_faint
            },
        )
        .center()
        .child(if checked {
            icon(&icons::CHECK, (side * 0.72).round()).color(theme.on_accent)
        } else {
            el()
        })
}

fn callout_view(cx: &Cx, callout: &Callout, key: &str, depth: u32) -> El {
    let theme = cx.theme;
    let (tint, glyph) = crate::reading::callout_style(theme, &callout.kind);
    let header = row()
        .key(format!("{key}:callout-head"))
        .w_full()
        .items_center()
        .gap(7.0)
        .px(10.0)
        .py(6.0)
        .fill(crate::reading::callout_wash(theme, tint))
        .corners([8.0, 8.0, 0.0, 0.0])
        .child(icon(glyph, 14.0).color(tint).a11y_hidden())
        .child(
            el().grow(1.0).min_w(0.0).child(
                inline_flow(cx, &callout.title).into_el(
                    cx,
                    cx.theme
                        .ui_at(13.0 * cx.scale(), 600.0)
                        .lh((18.0 * cx.scale()).round()),
                    tint,
                ),
            ),
        );
    let mut container = col()
        .key(format!("{key}:callout"))
        .role("note")
        .label(callout.title_text())
        .w_full()
        .fill(tint.alpha(if theme.dark { 0.055 } else { 0.045 }))
        .border(1.0, tint.alpha(0.18))
        .radius(8.0)
        .clip_rounded(8.0)
        .child(header);
    if !callout.blocks.is_empty() {
        // Chat replies never fold a callout: there is no reader state to remember it in.
        container = container.child(blocks(
            cx,
            col().w_full().px(10.0).pt(6.0).pb(8.0).gap(6.0),
            &callout.blocks,
            key,
            depth + 1,
        ));
    }
    container
}

fn code_block(cx: &Cx, code: &CodeBlock, key: &str) -> El {
    let theme = cx.theme;
    let source = code.text.trim_end_matches('\n').to_owned();
    let lang = code.lang.as_deref().filter(|lang| !lang.is_empty());
    let mermaid = lang.is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"));
    let block_key = format!("{key}:code");

    let mut header = row()
        .key(format!("{block_key}:head"))
        .w_full()
        .h(28.0 * cx.scale())
        .pl(8.0)
        .pr(4.0)
        .gap(4.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.7));
    if mermaid {
        header = header.child(icon(&icons::GRAPH, 13.0).color(theme.accent).a11y_hidden());
    }
    if let Some(lang) = lang {
        header = header.child(
            el().px(6.0)
                .h(17.0)
                .center()
                .radius(4.0)
                .fill(theme.tint)
                .child(
                    text(lang.to_owned())
                        .font(theme.mono_at(10.5 * cx.scale()).tracking(0.3))
                        .color(theme.text_muted)
                        .nowrap(),
                ),
        );
    }
    let copy_text = source.clone();
    let insert_text = source.clone();
    let on_insert = cx.actions.on_insert_code;
    header = header
        .child(rune::spacer())
        .child(
            compact_button(theme, &format!("{block_key}:copy"), cx.actions.copy_label).on_press_tx(
                move |_state: &mut State, tx: &mut Tx| {
                    tx.copy_then(copy_text.clone(), |_state: &mut State, _result, _| {});
                },
            ),
        )
        .child(
            compact_button(
                theme,
                &format!("{block_key}:insert"),
                cx.actions.insert_label,
            )
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                on_insert(state, tx, insert_text.clone());
            }),
        );

    // Code keeps its lines: a long line scrolls sideways instead of wrapping mid-token.
    let body = el()
        .key(format!("{block_key}:body"))
        .w_full()
        .scroll_x()
        .child(
            el().px(10.0).py(8.0).child(
                rich(
                    source.clone(),
                    if mermaid {
                        Vec::new()
                    } else {
                        crate::reading::code_spans(theme, lang, &source, 0)
                    },
                )
                .font(cx.code())
                .color(theme.text_normal)
                .nowrap()
                .selectable(true),
            ),
        );

    col()
        .key(block_key)
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(7.0)
        .clip_rounded(7.0)
        .child(header)
        .child(body)
}

/// A small ghost text button for code block headers.
fn compact_button(theme: &Theme, key: &str, label: &str) -> El {
    widgets::button_at(theme, key, label, Tier::Ghost, 22.0)
}

fn table_view(cx: &Cx, table: &Table, key: &str) -> El {
    let theme = cx.theme;
    let columns = table
        .header
        .len()
        .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
    let cell = |inlines: &[Inline], weight: f32, index: usize| {
        let s = cx.scale();
        inline_flow(cx, inlines)
            .into_el(
                cx,
                theme.ui_at(12.5 * s, weight).lh((17.5 * s).round()),
                theme.text_normal,
            )
            .align(alignment(table.alignments.get(index).copied()))
    };
    let headers = table
        .header
        .iter()
        .enumerate()
        .map(|(index, inlines)| cell(inlines, 600.0, index))
        .collect();
    let rows = table
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .map(|(index, inlines)| cell(inlines, 400.0, index))
                .collect()
        })
        .collect();
    let weights = table_weights(table, columns);
    let row_keys: Vec<String> = (0..table.rows.len())
        .map(|index| format!("{key}:row{index}"))
        .collect();
    let grid = crate::table::view(
        theme,
        format!("{key}:table"),
        headers,
        rows,
        &weights,
        &row_keys,
        true,
    );
    el().key(format!("{key}:table-scroll"))
        .w_full()
        .scroll_x()
        .child(
            el().w_full()
                .min_w(columns as f32 * TABLE_COLUMN_MIN * cx.scale())
                .child(grid),
        )
}

fn alignment(value: Option<Alignment>) -> Align {
    match value {
        Some(Alignment::Center) => Align::Center,
        Some(Alignment::Right) => Align::End,
        _ => Align::Start,
    }
}

fn table_weights(table: &Table, columns: usize) -> Vec<f32> {
    let mut lengths = vec![0usize; columns];
    let rows = std::iter::once(&table.header).chain(table.rows.iter());
    for row in rows {
        for (index, cell) in row.iter().enumerate().take(columns) {
            lengths[index] = lengths[index].max(inlines_text(cell).chars().count());
        }
    }
    lengths
        .into_iter()
        .map(|length| (length as f32).clamp(6.0, 28.0))
        .collect()
}

/// A run of inline content with its style spans and pressable links, indexed by byte offset
/// into the generated text.
struct Flow {
    text: String,
    spans: Vec<Span>,
    links: Vec<(Range<usize>, String)>,
    strikes: Vec<(usize, usize)>,
    boxes: Vec<(Range<usize>, SpanBox)>,
}

fn inline_flow(cx: &Cx, inlines: &[Inline]) -> Flow {
    let mut flow = Flow {
        text: String::new(),
        spans: Vec::new(),
        links: Vec::new(),
        strikes: Vec::new(),
        boxes: Vec::new(),
    };
    flow.push(cx, inlines, 0);
    flow
}

impl Flow {
    fn len(&self) -> usize {
        self.text.len()
    }

    fn push(&mut self, cx: &Cx, inlines: &[Inline], depth: u32) {
        if depth > MAX_DEPTH {
            return;
        }
        let theme = cx.theme;
        let code_size = cx.code_size();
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
                            .color(theme.md.code)
                            .bg(
                                crate::editor_view::inline_code_bg(theme, false),
                                code_size * 0.1,
                            ),
                    );
                }
                // A role's color goes on before its children, so nested roles keep their ink.
                Inline::Emphasis(children) => {
                    let (start, at) = (self.len(), self.spans.len());
                    self.push(cx, children, depth + 1);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len()).italic().color(theme.md.italic),
                    );
                }
                Inline::Strong(children) => {
                    let (start, at) = (self.len(), self.spans.len());
                    self.push(cx, children, depth + 1);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len())
                            .weight(600.0)
                            .color(theme.md.bold),
                    );
                }
                Inline::Strike(children) => {
                    let (start, at) = (self.len(), self.spans.len());
                    self.push(cx, children, depth + 1);
                    self.spans
                        .insert(at, Span::new(start, self.len()).color(theme.md.strike));
                    self.strikes.push((start, self.len()));
                }
                Inline::Highlight(children) => {
                    let start = self.len();
                    self.push(cx, children, depth + 1);
                    self.spans.insert(
                        0,
                        Span::new(start, self.len())
                            .color(theme.md.highlight_fg)
                            .bg(theme.md.highlight_bg, 2.0),
                    );
                }
                Inline::Underline(children) => {
                    let (start, at) = (self.len(), self.spans.len());
                    self.push(cx, children, depth + 1);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len())
                            .color(theme.md.underline)
                            .underline(theme.md.underline),
                    );
                }
                Inline::Link { url, children } => {
                    let start = self.len();
                    if children.is_empty() {
                        self.text.push_str(url);
                    } else {
                        self.push(cx, children, depth + 1);
                    }
                    let end = self.len();
                    let external = is_external_url(url);
                    let color = if external {
                        theme.md.external_link
                    } else {
                        theme.link
                    };
                    let mut span = Span::new(start, end).color(color);
                    if theme.md.link_underline.a > 0.0 {
                        span = span.underline(theme.md.link_underline);
                    }
                    self.spans.push(span);
                    if external && start < end {
                        let id = link_id(cx, "url", url.trim());
                        self.links.push((start..end, id));
                    }
                }
                Inline::WikiLink {
                    target,
                    heading,
                    alias,
                    ..
                } => {
                    let display = alias
                        .clone()
                        .or_else(|| {
                            if target.is_empty() {
                                heading.clone()
                            } else {
                                Some(target.clone())
                            }
                        })
                        .unwrap_or_default();
                    let start = self.len();
                    self.text.push_str(&display);
                    let end = self.len();
                    let mut span = Span::new(start, end).color(theme.accent).weight(500.0);
                    if theme.md.link_underline.a > 0.0 {
                        span = span.underline(theme.md.link_underline);
                    }
                    self.spans.push(span);
                    let payload = match heading {
                        Some(heading) => format!("{target}#{heading}"),
                        None => target.clone(),
                    };
                    if start < end && !payload.is_empty() {
                        let id = link_id(cx, "wiki", &payload);
                        self.links.push((start..end, id));
                    }
                }
                Inline::Tag { name } => {
                    let start = self.len();
                    self.text.push('#');
                    self.text.push_str(name);
                    let range = start..self.len();
                    self.spans.push(
                        Span::new(range.start, range.end)
                            .color(theme.md.tag)
                            .size(11.5 * cx.scale()),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new()
                            .bg(theme.md.tag_bg)
                            .radius(theme.md.tag_radius.min(8.0))
                            .pad(4.0),
                    ));
                }
                Inline::LineBreak | Inline::SoftBreak => self.text.push('\n'),
                Inline::Image { src, alt } => {
                    let start = self.len();
                    self.text.push_str(if alt.is_empty() { src } else { alt });
                    self.spans.push(
                        Span::new(start, self.len())
                            .color(theme.text_faint)
                            .italic(),
                    );
                }
                Inline::Math { text, .. } => {
                    let start = self.len();
                    self.text.push_str(&core_markdown::format_math(text));
                    self.spans.push(
                        Span::new(start, self.len())
                            .italic()
                            .color(theme.text_normal),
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
                            .size(10.5 * cx.scale()),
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

    fn into_el(self, cx: &Cx, font: TextStyle, color: Color) -> El {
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
            .wrap()
            .selectable(true)
            .span_radius(4.0);
        if !strikes.is_empty() {
            let ink = cx.theme.text_muted;
            element = element.strikes(
                strikes
                    .into_iter()
                    .map(move |(start, end)| (start, end, Some(ink))),
            );
        }
        if !boxes.is_empty() {
            element = element.span_boxes(boxes);
        }
        if links.is_empty() {
            return element;
        }
        for (range, id) in links {
            let link = match parse_link_id(&id) {
                Some(("url", payload)) => Link::new(range, id.clone()).href(payload),
                _ => Link::new(range, id.clone()),
            };
            element = element.link(link);
        }
        let on_open = cx.actions.on_open_wikilink;
        element.on_link(
            move |state: &mut State, id: &str, tx: &mut Tx| match parse_link_id(id) {
                Some(("url", url)) => {
                    let _ = tx.open_url(url);
                }
                Some(("wiki", target)) => on_open(state, tx, target.to_owned()),
                _ => {}
            },
        )
    }
}

/// `{prefix}{SEP}{kind}{SEP}{occurrence}{SEP}{payload}`: unique per message and per link.
fn link_id(cx: &Cx, kind: &str, payload: &str) -> String {
    let occurrence = cx.next_link();
    format!(
        "{}{ID_SEP}{kind}{ID_SEP}{occurrence}{ID_SEP}{payload}",
        cx.key_prefix
    )
}

fn parse_link_id(id: &str) -> Option<(&str, &str)> {
    let mut parts = id.splitn(4, ID_SEP);
    let _prefix = parts.next()?;
    let kind = parts.next()?;
    let _occurrence = parts.next()?;
    let payload = parts.next()?;
    Some((kind, payload))
}

fn is_external_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_hits_on_identical_source() {
        let cache = MarkdownCache::new();
        let first = cache.parse("# Title\n\nSome **bold** text.");
        let second = cache.parse("# Title\n\nSome **bold** text.");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.stats(), (1, 1));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn cache_misses_on_streamed_growth() {
        let cache = MarkdownCache::new();
        let a = cache.parse("Hello");
        let b = cache.parse("Hello wor");
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!(cache.stats(), (0, 2));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn cache_evicts_least_recently_used() {
        let cache = MarkdownCache::new();
        let keep = cache.parse("entry 0");
        for index in 1..CACHE_CAPACITY {
            cache.parse(&format!("entry {index}"));
        }
        assert_eq!(cache.len(), CACHE_CAPACITY);
        // Touch entry 0 so entry 1 is now the oldest.
        assert!(Arc::ptr_eq(&keep, &cache.parse("entry 0")));
        cache.parse("one more");
        assert_eq!(cache.len(), CACHE_CAPACITY);
        let (hits, misses) = cache.stats();
        assert!(Arc::ptr_eq(&keep, &cache.parse("entry 0")));
        assert_eq!(cache.stats(), (hits + 1, misses));
        cache.parse("entry 1");
        assert_eq!(cache.stats(), (hits + 1, misses + 1), "entry 1 was evicted");
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn parses_every_block_kind_without_panicking() {
        let source = "# H1\n## H2\n###### H6\n\n\
            Text with **bold**, *em*, ~~strike~~, ==mark==, `code`, $x^2$, \
            [link](https://example.com), [[Note#Part|alias]], #tag and [^1].\n\n\
            - one\n  - two\n    - three\n      - four\n        - five\n\n\
            1. first\n2. second\n\n\
            - [ ] todo\n- [x] done\n\n\
            > quote\n> > nested\n\n\
            > [!question] Why?\n> Because.\n\n\
            > [!warning]- Folded\n> body\n\n\
            | a | b |\n| :-- | --: |\n| 1 | 2 |\n\n\
            $$\n\\int_0^1 x\\,dx\n$$\n\n\
            ---\n\n\
            ```rust\nfn main() {}\n```\n\n\
            ```mermaid\ngraph TD; A-->B\n```\n\n\
            <div>html</div>\n\n\
            [^1]: footnote\n";
        let cache = MarkdownCache::new();
        let doc = cache.parse(source);
        assert!(doc.blocks.len() > 10);
        // Hostile nesting and unterminated syntax still parse.
        let deep = format!("{}deep", "> ".repeat(200));
        let _ = cache.parse(&deep);
        let _ = cache.parse("```\nunterminated\n[[open\n**bold");
        let _ = cache.parse("");
    }

    #[test]
    fn link_ids_round_trip() {
        let id = format!("ai:msg:3{ID_SEP}wiki{ID_SEP}0{ID_SEP}Folder/Note#A:B");
        assert_eq!(parse_link_id(&id), Some(("wiki", "Folder/Note#A:B")));
        assert_eq!(parse_link_id("garbage"), None);
    }
}
