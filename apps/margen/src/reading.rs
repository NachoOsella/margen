//! The reading view: a Markdown document drawn as Rune elements.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use core_markdown::{
    Alignment, Block, BlockKind, Callout, Heading, Inline, List, PropertyValue, Table, TaskState,
    inlines_text,
};
use rune::{Align, Color, El, Link, Span, SpanBox, Tx, col, el, icon, rich, row, text};

use crate::icons;
use crate::table;
use crate::theme::{self, Theme};
use crate::vault::{self, LoadedNote};
use crate::{State, pane_key};

pub(crate) type LinkSeq = Rc<Cell<usize>>;

pub(crate) fn new_links() -> LinkSeq {
    Rc::new(Cell::new(0))
}

pub fn content(theme: &Theme, state: &State, pane: usize, note: &LoadedNote) -> El {
    let links: LinkSeq = Rc::new(Cell::new(0));
    let mut content = col()
        .key(pane_key(pane, "note-content"))
        .w_full()
        .pb(96.0)
        .gap(12.0);
    if theme.readable_line_length {
        content = content.max_w(theme.readable_width);
    }
    content = content.child(title(theme, pane, note));
    if !note.document.properties.is_empty() {
        content = content.child(properties(theme, state, pane, note, &links));
    }
    for (index, block) in note.document.blocks.iter().enumerate() {
        content = content.child(block_view(
            theme,
            state,
            pane,
            &note.path,
            block,
            &format!("pane:{pane}:block-{index}"),
            &links,
        ));
    }
    content
}

pub(crate) fn title(theme: &Theme, pane: usize, note: &LoadedNote) -> El {
    text(vault::note_title(&note.path))
        .key(pane_key(pane, "note-title"))
        .font(theme::inline_title())
        .color(theme.text_normal)
        .w_full()
        .wrap()
        .mb(8.0)
}

pub(crate) fn properties(
    theme: &Theme,
    state: &State,
    pane: usize,
    note: &LoadedNote,
    links: &LinkSeq,
) -> El {
    if note.document.properties.is_empty() {
        return col();
    }

    let mut block = col()
        .key(pane_key(pane, "properties"))
        .w_full()
        .mb(20.0)
        .child(
            text(crate::i18n::t(crate::i18n::Msg::Properties))
                .font(theme::property_heading())
                .color(theme.text_normal)
                .mb(4.0),
        );

    for (index, (name, value)) in note.document.properties.iter().enumerate() {
        block = block.child(
            row()
                .key(format!("pane:{pane}:property-{index}"))
                .w_full()
                .items_start()
                .gap(8.0)
                .py(5.0)
                .child(
                    el().w(20.0)
                        .center()
                        .child(icon(property_icon(value), 15.0).color(theme.text_faint)),
                )
                .child(
                    text(name)
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .w(150.0)
                        .truncate(),
                )
                .child(
                    el().grow(1.0)
                        .min_w(0.0)
                        .child(property_value(theme, state, pane, &note.path, value, links)),
                ),
        );
    }
    block.child(
        text(crate::i18n::t(crate::i18n::Msg::AddProperty))
            .font(theme.ui(400.0))
            .color(theme.text_faint)
            .py(6.0),
    )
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

fn property_value(
    theme: &Theme,
    state: &State,
    pane: usize,
    source: &str,
    value: &PropertyValue,
    links: &LinkSeq,
) -> El {
    match value {
        PropertyValue::Empty => text(crate::i18n::t(crate::i18n::Msg::Empty))
            .font(theme.ui(400.0))
            .color(theme.text_faint),
        PropertyValue::List(items) if items.is_empty() => {
            text(crate::i18n::t(crate::i18n::Msg::Empty))
                .font(theme.ui(400.0))
                .color(theme.text_faint)
        }
        PropertyValue::List(items) => property_list(theme, state, pane, source, items, links),
        _ => property_flow(theme, state, pane, source, &value.text(), links),
    }
}

fn property_list(
    theme: &Theme,
    state: &State,
    pane: usize,
    source: &str,
    items: &[String],
    links: &LinkSeq,
) -> El {
    let mixed = items.iter().any(|item| {
        let item = item.trim();
        whole_wikilink(item).is_none() && item.contains("[[")
    });
    if !mixed {
        return row()
            .w_full()
            .flex_wrap()
            .gap(4.0)
            .children(items.iter().map(|item| property_pill(theme, item)));
    }
    col().w_full().gap(4.0).children(items.iter().map(|item| {
        let item = item.trim();
        if whole_wikilink(item).is_some() || !item.contains("[[") {
            property_pill(theme, item)
        } else {
            property_flow(theme, state, pane, source, item, links)
        }
    }))
}

fn property_pill(theme: &Theme, value: &str) -> El {
    let value = value.trim();
    let (label, is_link) = match whole_wikilink(value) {
        Some((target, _, alias)) => (alias.unwrap_or(target).to_owned(), !target.is_empty()),
        None => (value.to_owned(), false),
    };
    el().fill(Color::WHITE.alpha(0.06))
        .radius(4.0)
        .px(6.0)
        .py(1.0)
        .child(
            text(label)
                .font(theme.ui(400.0))
                .color(if is_link {
                    theme.link
                } else {
                    theme.text_normal
                })
                .nowrap(),
        )
}

fn property_flow(
    theme: &Theme,
    state: &State,
    pane: usize,
    source: &str,
    value: &str,
    links: &LinkSeq,
) -> El {
    let mut flow = Flow::new(pane, links.clone());
    let mut rest = value;
    while let Some(start) = rest.find("[[") {
        flow.text.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            flow.text.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = &after[..end];
        let (target, heading, alias) = split_wikilink(inner);
        let cx = InlineCtx {
            theme,
            state,
            source,
        };
        flow.push_wikilink(&cx, target, heading, alias, false);
        rest = &after[end + 2..];
    }
    flow.text.push_str(rest);
    flow.into_el(theme, theme.ui(400.0), theme.text_normal)
        .wrap()
}

fn whole_wikilink(value: &str) -> Option<(&str, Option<&str>, Option<&str>)> {
    let inner = value.strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.contains("[[") || inner.contains("]]") {
        return None;
    }
    Some(split_wikilink(inner))
}

fn split_wikilink(inner: &str) -> (&str, Option<&str>, Option<&str>) {
    let (before_alias, alias) = inner
        .split_once('|')
        .map_or((inner, None), |(before, alias)| {
            (before, Some(alias.trim()))
        });
    let (target, heading) = before_alias
        .split_once('#')
        .map_or((before_alias, None), |(target, heading)| {
            (target.trim(), Some(heading.trim()))
        });
    (target, heading, alias)
}

pub(crate) fn block_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    block: &Block,
    key: &str,
    links: &LinkSeq,
) -> El {
    match &block.kind {
        BlockKind::Heading(heading) => heading_view(theme, state, pane, path, heading, links),
        BlockKind::Paragraph(inlines) => {
            paragraph(theme, state, pane, path, inlines, block.span.start, links)
        }
        BlockKind::List(list) => list_view(theme, state, pane, path, list, block.span.start, links),
        BlockKind::Quote(blocks) => quote_view(theme, state, pane, path, blocks, key, links),
        BlockKind::Callout(callout) => {
            callout_view(theme, state, pane, path, callout, block.span.start, links)
        }
        BlockKind::CodeBlock(code) => code_block(
            theme,
            pane,
            code.text.trim_end_matches('\n'),
            block.span.start,
        ),
        BlockKind::Table(table) => {
            table_block(theme, state, pane, path, table, block.span.start, links)
        }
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
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
            )
            .child(blocks_view(
                theme,
                state,
                pane,
                path,
                &footnote.blocks,
                &format!("{key}-body"),
                links,
            )),
    }
}

fn heading_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    heading: &Heading,
    links: &LinkSeq,
) -> El {
    let (font, margin) = match heading.level {
        1 => (theme::h1(), 2.0),
        2 => (theme::h2(), 16.0),
        3 => (theme::h3(), 14.0),
        4 => (theme::h4(), 12.0),
        5 => (theme::h5(), 10.0),
        _ => (theme::h6(), 8.0),
    };
    let size = font.size;
    flow(
        theme,
        state,
        path,
        pane,
        &heading.inlines,
        size * 0.85,
        links,
    )
    .into_el(theme, font, theme.text_normal)
    .key(pane_key(pane, &format!("heading-{}", heading.id)))
    .w_full()
    .mt(margin)
    .mb(2.0)
}

fn paragraph(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    inlines: &[Inline],
    start: usize,
    links: &LinkSeq,
) -> El {
    if let [
        Inline::Math {
            text,
            display: true,
        },
    ] = inlines
    {
        return math_block(theme, pane, text, start);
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
                return crate::embeds::view(
                    theme,
                    state,
                    pane,
                    path,
                    &crate::embeds::Target {
                        name: target,
                        heading: heading.as_deref(),
                        size: alias.as_deref(),
                        loose: true,
                    },
                );
            }
            Inline::Image { src, alt } => {
                let (target, _) = src.split_once('#').unwrap_or((src, ""));
                return crate::embeds::view(
                    theme,
                    state,
                    pane,
                    path,
                    &crate::embeds::Target {
                        name: &percent_decode(target),
                        heading: None,
                        size: None,
                        loose: false,
                    },
                )
                .label(alt.clone());
            }
            _ => {}
        }
    }
    flow(theme, state, path, pane, inlines, 14.0, links)
        .into_el(theme, theme.note(400.0), theme.text_normal)
        .w_full()
        .key(format!("pane:{pane}:paragraph-{start}"))
}

fn quote_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    blocks: &[Block],
    key: &str,
    links: &LinkSeq,
) -> El {
    row()
        .key(key)
        .w_full()
        .border_sides([0.0, 0.0, 0.0, 2.0], theme.accent)
        .pl(14.0)
        .py(2.0)
        .child(blocks_view(
            theme,
            state,
            pane,
            path,
            blocks,
            &format!("{key}-quote"),
            links,
        ))
}

fn callout_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    callout: &Callout,
    start: usize,
    links: &LinkSeq,
) -> El {
    let (tint, glyph) = callout_style(theme, &callout.kind);
    let default_folded = callout.folded.unwrap_or(false);
    let key = format!("pane:{pane}:callout-{start}");
    let fold_key = format!("{path}:{start}");
    let folded = default_folded ^ state.toggled_callouts.contains(&fold_key);
    let title = callout.title_text();

    let mut header = row()
        .key(format!("pane:{pane}:callout-header-{start}"))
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
    let title_view = flow(theme, state, path, pane, &callout.title, 13.0, links).into_el(
        theme,
        theme::h4(),
        theme.text_normal,
    );
    header = header
        .child(icon(glyph, 16.0).color(tint))
        .child(el().grow(1.0).min_w(0.0).child(title_view));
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
        .key(&key)
        .w_full()
        .fill(tint.alpha(0.10))
        .border_sides([0.0, 0.0, 0.0, 3.0], tint)
        .radius(4.0)
        .child(header);
    if !folded {
        container = container.child(col().w_full().px(12.0).pt(2.0).pb(10.0).gap(6.0).child(
            blocks_view(
                theme,
                state,
                pane,
                path,
                &callout.blocks,
                &format!("{key}-body"),
                links,
            ),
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

fn list_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    list: &List,
    start: usize,
    links: &LinkSeq,
) -> El {
    let mut block = col()
        .key(format!("pane:{pane}:list-{start}"))
        .w_full()
        .gap(4.0);
    for (index, item) in list.items.iter().enumerate() {
        let marker = match item.task {
            Some(task) => task_marker(theme, task, format!("pane:{pane}:task-{start}-{index}")),
            None if list.ordered => text(format!("{}.", list.start + index as u64))
                .font(theme.note(400.0))
                .color(theme.text_muted)
                .nowrap(),
            None => text("•")
                .font(theme.note(400.0))
                .color(theme.text_muted)
                .nowrap(),
        };
        let content = col().grow(1.0).min_w(0.0).gap(4.0).mt(2.0).children(
            item.blocks.iter().enumerate().map(|(block_index, block)| {
                block_view(
                    theme,
                    state,
                    pane,
                    path,
                    block,
                    &format!("pane:{pane}:item-{start}-{index}-{block_index}"),
                    links,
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
        .label(crate::i18n::t(crate::i18n::Msg::Task))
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

fn code_block(theme: &Theme, pane: usize, source: &str, start: usize) -> El {
    el().key(format!("pane:{pane}:code-{start}"))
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

fn math_block(theme: &Theme, pane: usize, source: &str, start: usize) -> El {
    row()
        .key(format!("pane:{pane}:math-{start}"))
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

fn table_block(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    table: &Table,
    start: usize,
    links: &LinkSeq,
) -> El {
    let columns = table.header.len();
    let weights = table_weights(table);
    let render_cell = |inlines: &[Inline], font: rune::TextStyle, color: Color| {
        flow(theme, state, path, pane, inlines, 11.5, links)
            .into_el(theme, font, color)
            .w_full()
            .wrap()
    };
    let mut headers = Vec::with_capacity(columns);
    for (index, cell) in table.header.iter().enumerate() {
        headers.push(
            render_cell(cell, theme::table(500.0), theme.text_muted)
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
                render_cell(cell, theme::table(400.0), color)
                    .align(alignment(table.alignments.get(index).copied())),
            );
        }
        rows.push(cells);
    }
    table::view(
        theme,
        format!("pane:{pane}:table-{start}"),
        headers,
        rows,
        &weights,
    )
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

fn blocks_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    blocks: &[Block],
    key: &str,
    links: &LinkSeq,
) -> El {
    col()
        .key(key)
        .w_full()
        .gap(8.0)
        .children(blocks.iter().enumerate().map(|(index, block)| {
            block_view(
                theme,
                state,
                pane,
                path,
                block,
                &format!("{key}-{index}"),
                links,
            )
        }))
}

/// What pressing a Markdown link should do: open an external URL, open a vault note at its
/// exact normalized path, or report an unresolved local destination.
enum MarkdownDestination {
    External(String),
    Vault {
        target: String,
        heading: Option<String>,
    },
    Missing(String),
}

fn markdown_destination(state: &State, source: &str, url: &str) -> Option<MarkdownDestination> {
    let raw = url.trim();
    if raw.is_empty() {
        return None;
    }
    if is_external_url(raw) {
        return Some(MarkdownDestination::External(raw.to_owned()));
    }
    // Split the raw destination first so an encoded `?` or `#` stays in the file name.
    let (before_fragment, raw_heading) = raw
        .split_once('#')
        .map_or((raw, None), |(path, heading)| (path, Some(heading)));
    let raw_path = before_fragment
        .split_once('?')
        .map_or(before_fragment, |(path, _)| path);
    let path = percent_decode(raw_path);
    let heading = raw_heading.map(percent_decode);
    if path.is_empty() {
        return heading.map(|heading| MarkdownDestination::Vault {
            target: String::new(),
            heading: Some(heading),
        });
    }
    let Some(normalized) = vault_relative(source, &path) else {
        return Some(MarkdownDestination::Missing(raw.to_owned()));
    };
    match state.exact_note(&normalized) {
        Some(target) => Some(MarkdownDestination::Vault { target, heading }),
        None => Some(MarkdownDestination::Missing(raw.to_owned())),
    }
}

fn is_external_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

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

fn vault_relative(source: &str, path: &str) -> Option<String> {
    let absolute = path.starts_with('/');
    let mut segments: Vec<&str> = if absolute {
        Vec::new()
    } else {
        source
            .rsplit_once('/')
            .map(|(folder, _)| folder.split('/').collect())
            .unwrap_or_default()
    };
    for segment in path.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}

/// A run of inline content: text, style spans, strike ranges, tag pills and pressable
/// wikilinks, all indexed by byte offset into the generated text.
struct Flow {
    pane: usize,
    occurrences: LinkSeq,
    text: String,
    spans: Vec<Span>,
    links: Vec<(Range<usize>, String)>,
    strikes: Vec<(usize, usize)>,
    boxes: Vec<(Range<usize>, SpanBox)>,
}

struct InlineCtx<'a> {
    theme: &'a Theme,
    state: &'a State,
    source: &'a str,
}

impl Flow {
    fn new(pane: usize, links: LinkSeq) -> Self {
        Self {
            pane,
            occurrences: links,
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

    /// A pressable link id unique within the window: pane, document-order occurrence, kind and
    /// payload. The occurrence is shared by every flow in one note, so two links to the same
    /// target in different paragraphs still have distinct ids.
    fn link_id(&self, kind: &str, payload: &str, heading: Option<&str>) -> String {
        let occurrence = self.occurrences.get();
        self.occurrences.set(occurrence + 1);
        let mut id = format!("{kind}:{}:{occurrence}:{payload}", self.pane);
        if let Some(heading) = heading {
            id.push('\u{1f}');
            id.push_str(heading);
        }
        id
    }

    fn push_inlines(&mut self, cx: &InlineCtx, inlines: &[Inline], code_size: f32) {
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
                            .color(cx.theme.text_normal)
                            .bg(cx.theme.code_bg, code_size * 0.1),
                    );
                }
                Inline::Emphasis(children) => {
                    let start = self.len();
                    self.push_inlines(cx, children, code_size);
                    self.spans.push(Span::new(start, self.len()).italic());
                }
                Inline::Strong(children) => {
                    let start = self.len();
                    self.push_inlines(cx, children, code_size);
                    self.spans.push(Span::new(start, self.len()).weight(600.0));
                }
                Inline::Strike(children) => {
                    let start = self.len();
                    self.push_inlines(cx, children, code_size);
                    self.strikes.push((start, self.len()));
                }
                Inline::Link { url, children } => {
                    let start = self.len();
                    if children.is_empty() {
                        self.text.push_str(url);
                    } else {
                        self.push_inlines(cx, children, code_size);
                    }
                    let end = self.len();
                    let destination = markdown_destination(cx.state, cx.source, url);
                    let missing = matches!(destination, Some(MarkdownDestination::Missing(_)));
                    let color = if missing {
                        cx.theme.text_muted
                    } else {
                        cx.theme.link
                    };
                    self.spans
                        .push(Span::new(start, end).color(color).underline(color));
                    if let Some(destination) = destination {
                        let id = match destination {
                            MarkdownDestination::External(url) => self.link_id("url", &url, None),
                            MarkdownDestination::Missing(url) => {
                                self.link_id("missing", &url, None)
                            }
                            MarkdownDestination::Vault { target, heading } => {
                                self.link_id("exact", &target, heading.as_deref())
                            }
                        };
                        self.links.push((start..end, id));
                    }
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
                            .size(11.5),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new()
                            .bg(cx.theme.accent.alpha(0.10))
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
                        .push(Span::new(start, self.len()).color(cx.theme.text_faint));
                }
                Inline::Math { text, .. } => {
                    let start = self.len();
                    self.text.push_str(text);
                    self.spans.push(
                        Span::new(start, self.len())
                            .mono()
                            .size(code_size)
                            .color(cx.theme.text_muted),
                    );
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
                            .size(code_size)
                            .color(cx.theme.text_faint),
                    );
                }
            }
        }
    }

    fn push_wikilink(
        &mut self,
        cx: &InlineCtx,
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
                .push(Span::new(start, end).color(cx.theme.text_muted).italic());
            return;
        }
        let same_note = target.is_empty();
        let resolved = same_note || cx.state.resolve_link(cx.source, target).is_some();
        if resolved {
            self.spans.push(
                Span::new(start, end)
                    .color(cx.theme.link)
                    .underline(cx.theme.link),
            );
            if !same_note || heading.is_some() {
                let id = self.link_id("vault", target, heading);
                self.links.push((start..end, id));
            }
        } else {
            // A link to a note that does not exist: dimmed, and clickable to offer creating it.
            self.spans.push(
                Span::new(start, end)
                    .color(cx.theme.text_muted)
                    .underline(cx.theme.text_muted)
                    .italic(),
            );
            let id = self.link_id("vault", target, heading);
            self.links.push((start..end, id));
        }
    }

    fn into_el(self, theme: &Theme, font: rune::TextStyle, color: Color) -> El {
        let Flow {
            pane,
            occurrences: _,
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
            for (range, id) in links {
                let kind = id.split(':').next().unwrap_or("");
                let payload = id.splitn(4, ':').nth(3).unwrap_or("");
                let link = if kind == "url" {
                    Link::new(range, id.clone()).href(payload)
                } else {
                    Link::new(range, id)
                };
                element = element.link(link);
            }
            element = element.on_link(move |state: &mut State, id: &str, tx: &mut Tx| {
                let mut parts = id.splitn(4, ':');
                let kind = parts.next().unwrap_or("");
                let _pane = parts.next();
                let _occurrence = parts.next();
                let rest = parts.next().unwrap_or("");
                match kind {
                    "url" => {
                        let _ = tx.open_url(rest);
                    }
                    "missing" => {
                        state.show_notice(crate::i18n::fill(
                            crate::i18n::Msg::CouldNotOpenTarget,
                            rest,
                        ));
                    }
                    "exact" => {
                        let (target, heading) = rest
                            .split_once('\u{1f}')
                            .map_or((rest, None), |(target, heading)| (target, Some(heading)));
                        state.open_exact_path(
                            pane,
                            target,
                            heading,
                            tx,
                            tx.mods().cmd || tx.mods().ctrl,
                        );
                    }
                    "vault" => {
                        let (target, heading) = rest
                            .split_once('\u{1f}')
                            .map_or((rest, None), |(target, heading)| (target, Some(heading)));
                        state.activate_wikilink(pane, target, heading, tx);
                    }
                    _ => {}
                }
            });
            element = element.on_link_hover(
                |state: &mut State, id: Option<&str>, rect: Option<[f32; 4]>, tx: &mut Tx| {
                    state.link_hover(id, rect, tx);
                },
            );
        }
        element
    }
}

fn flow(
    theme: &Theme,
    state: &State,
    source: &str,
    pane: usize,
    inlines: &[Inline],
    code_size: f32,
    links: &LinkSeq,
) -> Flow {
    let mut flow = Flow::new(pane, links.clone());
    let cx = InlineCtx {
        theme,
        state,
        source,
    };
    flow.push_inlines(&cx, inlines, code_size);
    flow
}
