//! The reading view: a Markdown document drawn as Rune elements.

use std::cell::Cell;
use std::cmp::Reverse;
use std::ops::Range;
use std::rc::Rc;

use core_markdown::{
    Alignment, Block, BlockKind, Callout, Document, Heading, Inline, List, ListItem, PropertyValue,
    Table, TaskState, inlines_text,
};
use rune::{Align, Color, El, Link, Span, SpanBox, Tx, col, el, icon, rich, row, text};

use crate::icons;
use crate::properties;
use crate::table;
use crate::theme::Theme;
use crate::vault::{self, LoadedNote};
use crate::{State, pane_key};

pub(crate) type LinkSeq = Rc<Cell<usize>>;

pub(crate) fn new_links() -> LinkSeq {
    Rc::new(Cell::new(0))
}

/// The pane namespace the hover preview draws in: no real pane uses it, so a preview's keys
/// never collide with the note under it.
pub(crate) const PREVIEW_PANE: usize = usize::MAX - 1;
/// How many blocks the hover preview draws. A preview scrolls, but past this it stops paying
/// to lay out a very long note nobody will read in a flyout.
const PREVIEW_BLOCKS: usize = 60;

/// Deepest nesting the reveal path walks. Notes nest quotes without a limit, and a search match
/// below the cap lands on the nearest element above it instead of recursing further.
const MAX_TARGET_DEPTH: u32 = 64;
/// Keep room for text in a narrow pane even when Markdown containers nest deeply.
const MAX_INDENT_DEPTH: u32 = 4;
/// The corner radius of a callout card, shared by its body and its header band.
const CALLOUT_RADIUS: f32 = 10.0;

thread_local! {
    static SCOPE: Cell<Scope> = const { Cell::new(Scope::ROOT) };
    static EMBEDS: Cell<u32> = const { Cell::new(0) };
}

#[derive(Clone, Copy)]
struct Scope {
    namespace: u32,
    depth: u32,
    indent: u32,
    /// The hover preview draws links as text that cannot be followed: a preview never changes
    /// the pane under it, nor opens a preview of its own.
    preview: bool,
    /// Inside a quote or a callout, whose wash would swallow the plain code surface.
    quote: bool,
}

impl Scope {
    const ROOT: Self = Self {
        namespace: 0,
        depth: 0,
        indent: 0,
        preview: false,
        quote: false,
    };

    fn nested(self, indent: bool) -> Self {
        Self {
            depth: self.depth + 1,
            indent: self.indent + u32::from(indent),
            ..self
        }
    }
}

/// Restores the previous key scope when an embed or a nested block finishes drawing.
pub(crate) struct ScopeGuard(Scope);

impl ScopeGuard {
    /// Draw an embedded note: its source lines get a namespace of their own, so they never share
    /// a key with the host's lines.
    pub(crate) fn embed() -> Self {
        let previous = SCOPE.with(Cell::get);
        let namespace = EMBEDS.with(|count| {
            count.set(count.get() + 1);
            count.get()
        });
        SCOPE.with(|scope| {
            scope.set(Scope {
                namespace,
                preview: previous.preview,
                ..Scope::ROOT
            })
        });
        Self(previous)
    }

    /// Draw the hover preview: reading-view typography with inert links.
    fn preview() -> Self {
        let previous = scope();
        SCOPE.with(|scope| {
            scope.set(Scope {
                preview: true,
                ..previous
            })
        });
        Self(previous)
    }

    fn nested(indent: bool) -> Self {
        let previous = scope();
        SCOPE.with(|scope| scope.set(previous.nested(indent)));
        Self(previous)
    }

    /// Draw a quote's or a callout's blocks.
    fn quote() -> Self {
        let previous = scope();
        SCOPE.with(|scope| {
            scope.set(Scope {
                quote: true,
                ..previous
            })
        });
        Self(previous)
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SCOPE.with(|scope| scope.set(self.0));
    }
}

fn scope() -> Scope {
    SCOPE.with(Cell::get)
}

pub fn content(theme: &Theme, state: &State, pane: usize, note: &LoadedNote) -> El {
    let links: LinkSeq = Rc::new(Cell::new(0));
    let lines = Lines::new(&note.source);
    EMBEDS.with(|count| count.set(0));
    // One selection across the note, as a web page's paragraphs are: a drag runs from the
    // title through headings, lists, tables and code, and Mod+A takes the whole note.
    let mut content = col()
        .key(pane_key(pane, "note-content"))
        .w_full()
        .pb(96.0)
        .gap(12.0)
        .selection_group(true)
        // Vim's reader motions, while a link or other control in the note has focus. With the
        // viewport itself focused, the window's key handler routes them.
        .on_key(
            move |state: &mut State, event: &rune::KeyEvent, tx: &mut rune::Tx| {
                crate::vim::reading_key(state, pane, event, tx)
            },
        );
    if theme.readable_line_length {
        content = content.max_w(theme.readable_width);
    }
    content = content.child(title(theme, pane, note));
    if let Some(block) = properties::block(theme, state, pane, note, &links) {
        content = content.child(block);
    }
    for (index, block) in note.document.blocks.iter().enumerate() {
        content = content.child(
            el().key(source_key(pane, &lines, &block.span, 0))
                .w_full()
                .child(block_view(
                    theme,
                    state,
                    pane,
                    &note.path,
                    block,
                    &lines,
                    &format!("pane:{pane}:block-{index}"),
                    &links,
                )),
        );
    }
    content
}

/// The body of the hover preview: the note's blocks with reading-view typography, without its
/// properties or its title, and with links that draw but never navigate.
pub(crate) fn preview_body(
    theme: &Theme,
    state: &State,
    path: &str,
    source: &str,
    document: &Document,
) -> El {
    let _preview = ScopeGuard::preview();
    let links = new_links();
    let lines = Lines::new(source);
    let mut content = col().w_full().gap(10.0);
    if document.blocks.is_empty() {
        return content.child(
            text("Empty note")
                .font(theme.ui(400.0))
                .color(theme.text_faint),
        );
    }
    for (index, block) in document.blocks.iter().take(PREVIEW_BLOCKS).enumerate() {
        content = content.child(
            el().key(source_key(PREVIEW_PANE, &lines, &block.span, 0))
                .w_full()
                .child(block_view(
                    theme,
                    state,
                    PREVIEW_PANE,
                    path,
                    block,
                    &lines,
                    &format!("preview:block-{index}"),
                    &links,
                )),
        );
    }
    content
}

pub(crate) fn title(theme: &Theme, pane: usize, note: &LoadedNote) -> El {
    text(vault::note_title(&note.path))
        .key(pane_key(pane, "note-title"))
        .font(theme.note_title())
        .color(theme.md.title)
        .w_full()
        .wrap()
        .mb(8.0)
        .selectable(true)
        .selection_color(theme.selection_bg)
        .copy_breaks(2, 2)
}

/// Note text people can select and copy: drag, double- and triple-click, Mod+A and Mod+C, with
/// the I-beam over it (links keep the hand). The hover preview stays inert, so a press on it
/// never starts a selection in a card that closes when the pointer leaves.
fn readable(element: El, theme: &Theme) -> El {
    if scope().preview {
        return element;
    }
    element.selectable(true).selection_color(theme.selection_bg)
}

/// A block-level text copies with a blank line around it, as Markdown separates blocks; texts
/// inside a list item or a table keep the single newline or tab between them.
fn block_text(element: El, theme: &Theme) -> El {
    readable(element, theme).copy_breaks(2, 2)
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
        .child(properties::heading(theme, state, pane, note));

    for (index, (name, value)) in note.document.properties.iter().enumerate() {
        block = block.child(
            row()
                .key(format!("pane:{pane}:property-{index}"))
                .w_full()
                .items_start()
                .gap(8.0)
                .px(4.0)
                .py(5.0)
                .radius(crate::theme::CONTROL_RADIUS)
                .hover_fill(theme.item_hover.alpha(0.5))
                .child(
                    el().w(20.0)
                        .h(theme.ui(400.0).line_height)
                        .center()
                        .child(icon(property_icon(value), 15.0).color(theme.text_faint)),
                )
                .child(
                    text(name)
                        .font(theme.ui(400.0))
                        .color(theme.text_muted)
                        .w(crate::theme::property_key_width(state.pane_width(pane)))
                        .truncate()
                        .help_when_truncated(name.clone()),
                )
                .child(el().grow(1.0).min_w(0.0).child(property_value(
                    theme,
                    state,
                    pane,
                    &note.path,
                    value,
                    name.eq_ignore_ascii_case("tags"),
                    links,
                ))),
        );
    }
    block.child(
        crate::properties::add_button(
            theme,
            pane_key(pane, "properties-add"),
            crate::i18n::t(crate::i18n::Msg::AddProperty),
        )
        .mt(2.0)
        .on_press_tx(move |state: &mut State, tx: &mut rune::Tx| state.add_property(pane, tx)),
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
    tags: bool,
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
        PropertyValue::List(items) if tags => row().w_full().flex_wrap().gap(4.0).children(
            items
                .iter()
                .map(|item| tag_pill(theme, item.trim().trim_start_matches('#'))),
        ),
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
            .children(items.iter().map(|item| property_pill(theme, pane, item)));
    }
    col().w_full().gap(4.0).children(items.iter().map(|item| {
        let item = item.trim();
        if whole_wikilink(item).is_some() || !item.contains("[[") {
            property_pill(theme, pane, item)
        } else {
            property_flow(theme, state, pane, source, item, links)
        }
    }))
}

/// One value of the `tags` property, drawn as the body draws a `#tag`.
fn tag_pill(theme: &Theme, name: &str) -> El {
    el().fill(theme.md.tag_bg)
        .radius(theme.md.tag_radius.min(10.0))
        .px(8.0)
        .py(2.0)
        .child(
            text(name.to_owned())
                .font(theme.ui(400.0))
                .color(theme.md.tag)
                .nowrap(),
        )
}

/// One list value as a pill. A `[[link]]` pill is a link: Return or a click opens the note, as
/// the same link in the note body would.
fn property_pill(theme: &Theme, pane: usize, value: &str) -> El {
    let value = value.trim();
    let (label, is_link) = match whole_wikilink(value) {
        Some((target, _, alias)) => (alias.unwrap_or(target).to_owned(), !target.is_empty()),
        None => (value.to_owned(), false),
    };
    let mut pill = el();
    if is_link && let Some((target, heading, _)) = whole_wikilink(value) {
        let (target, heading) = (target.to_owned(), heading.map(str::to_owned));
        pill = pill
            .role("link")
            .label(label.clone())
            .focusable(true)
            .press_on_return()
            .hover_fill(theme.accent.alpha(0.22))
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                state.activate_wikilink(pane, &target, heading.as_deref(), tx);
            });
    }
    pill.fill(if is_link {
        theme.accent_soft
    } else {
        theme.tint
    })
    .radius(10.0)
    .px(8.0)
    .py(1.0)
    .child({
        let label = text(label)
            .font(theme.ui(400.0))
            .color(if is_link {
                theme.link
            } else {
                theme.text_normal
            })
            .nowrap();
        // A link pill is a button and keeps the hand; a plain value selects like the body.
        if is_link {
            label
        } else {
            readable(label, theme)
        }
    })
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn block_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    block: &Block,
    lines: &Lines,
    key: &str,
    links: &LinkSeq,
) -> El {
    match &block.kind {
        BlockKind::Heading(heading) => heading_view(theme, state, pane, path, heading, links),
        BlockKind::Paragraph(inlines) => {
            paragraph(theme, state, pane, path, inlines, block.span.start, links)
        }
        BlockKind::List(list) => list_view(
            theme,
            state,
            pane,
            path,
            list,
            lines,
            block.span.start,
            links,
        ),
        BlockKind::Quote(blocks) => quote_view(theme, state, pane, path, blocks, lines, key, links),
        BlockKind::Callout(callout) => callout_view(
            theme,
            state,
            pane,
            path,
            callout,
            lines,
            block.span.start,
            links,
        ),
        BlockKind::CodeBlock(code) => {
            if let Some(diagram) =
                crate::mermaid::view(theme, state, pane, path, code, block.span.start)
            {
                diagram
            } else {
                code_block(
                    theme,
                    pane,
                    code.lang.as_deref(),
                    code.text.trim_end_matches('\n'),
                    block.span.start,
                )
            }
        }
        BlockKind::Table(table) => table_block(
            theme,
            state,
            pane,
            path,
            table,
            lines,
            block.span.start,
            links,
        ),
        BlockKind::ThematicBreak => el().w_full().h(1.0).fill(theme.border).mt(8.0).mb(8.0),
        BlockKind::Html(html) => block_text(
            text(html.clone())
                .font(theme.note_code())
                .color(theme.text_faint)
                .w_full()
                .wrap(),
            theme,
        ),
        BlockKind::FootnoteDefinition(footnote) => col()
            .key(key)
            .w_full()
            .gap(4.0)
            .mt(4.0)
            .child(readable(
                text(format!("[{}]", footnote.label))
                    .font(theme.ui(400.0))
                    .color(theme.text_faint),
                theme,
            ))
            .child(blocks_view(
                theme,
                state,
                pane,
                path,
                &footnote.blocks,
                lines,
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
    let font = theme.heading(heading.level);
    let margin = match heading.level {
        1 => 2.0,
        2 => 16.0,
        3 => 14.0,
        4 => 12.0,
        5 => 10.0,
        _ => 8.0,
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
    .into_el(
        theme,
        font,
        theme.md.headings[usize::from(heading.level.clamp(1, 6)) - 1],
    )
    .copy_breaks(2, 2)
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
                let size = (!alt.trim().is_empty()).then_some(alt.as_str());
                return crate::embeds::view(
                    theme,
                    state,
                    pane,
                    path,
                    &crate::embeds::Target {
                        name: &percent_decode(target),
                        heading: None,
                        size,
                        loose: false,
                    },
                )
                .label(alt.clone());
            }
            _ => {}
        }
    }
    flow(
        theme,
        state,
        path,
        pane,
        inlines,
        theme.note_code().size,
        links,
    )
    .into_el(theme, theme.note(400.0), theme.text_normal)
    .copy_breaks(2, 2)
    .w_full()
    .key(format!("pane:{pane}:paragraph-{start}"))
}

#[allow(clippy::too_many_arguments)]
fn quote_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    blocks: &[Block],
    lines: &Lines,
    key: &str,
    links: &LinkSeq,
) -> El {
    let mut quote = col().key(key).w_full();
    if scope().indent < MAX_INDENT_DEPTH {
        quote = quote
            .border_sides([0.0, 0.0, 0.0, 3.0], theme.md.quote)
            .fill(theme.md.quote_bg)
            .corners([0.0, 4.0, 4.0, 0.0])
            .pl(16.0)
            .py(4.0);
    }
    let _quote = ScopeGuard::quote();
    quote.child(blocks_view(
        theme,
        state,
        pane,
        path,
        blocks,
        lines,
        &format!("{key}-quote"),
        links,
    ))
}

#[allow(clippy::too_many_arguments)]
fn callout_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    callout: &Callout,
    lines: &Lines,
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
        .gap(10.0)
        .px(14.0)
        .py(10.0)
        .fill(callout_wash(theme, tint))
        .corners([CALLOUT_RADIUS, CALLOUT_RADIUS, 0.0, 0.0]);
    if callout.folded.is_some() {
        header = header
            .role("button")
            .label(title.clone())
            .focusable(true)
            .hover_fill(tint.alpha(if theme.dark { 0.11 } else { 0.09 }))
            .on_press(move |s: &mut State| s.toggle_callout(fold_key.clone()));
    }
    // The title takes the callout's tone, as Live Preview draws it; the tone reads at AA on
    // the header's wash in both appearances.
    let title_font = theme.heading(4);
    let title_view = flow(
        theme,
        state,
        path,
        pane,
        &callout.title,
        title_font.size * 0.85,
        links,
    )
    .into_el(theme, title_font, tint);
    // A foldable header is a button: its title keeps the hand and a click folds, rather than
    // starting a selection. A fixed header's title selects like the body.
    let title_view = if callout.folded.is_some() {
        title_view.selectable(false)
    } else {
        title_view.copy_breaks(2, 2)
    };
    header = header
        .child(
            el().size(24.0, 24.0)
                .radius(6.0)
                .center()
                .fill(tint.alpha(if theme.dark { 0.15 } else { 0.12 }))
                .child(icon(glyph, 15.0).color(tint)),
        )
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
        .fill(tint.alpha(if theme.dark { 0.055 } else { 0.045 }))
        .border(1.0, tint.alpha(0.18))
        .radius(CALLOUT_RADIUS)
        .clip_rounded(CALLOUT_RADIUS)
        .child(header);
    if !folded {
        let _quote = ScopeGuard::quote();
        container = container.child(col().w_full().px(16.0).pt(8.0).pb(13.0).gap(6.0).child(
            blocks_view(
                theme,
                state,
                pane,
                path,
                &callout.blocks,
                lines,
                &format!("{key}-body"),
                links,
            ),
        ));
    }
    container
}

/// A callout's tone and icon. Each appearance has its own set of tones, and every tone is
/// lifted to AA on the callout's own wash, so its title and badge read in a light theme and on
/// a custom surface as well as on the dark default.
pub(crate) fn callout_style(theme: &Theme, kind: &str) -> (Color, &'static rune::Icon) {
    let pick = |dark: &str, light: &str| tone(if theme.dark { dark } else { light });
    let (color, glyph) = match kind {
        "warning" | "caution" | "attention" => {
            (pick("#d8a657", "#9a5b00"), &icons::CALLOUT_WARNING)
        }
        "danger" | "error" | "failure" | "fail" | "bug" | "missing" => {
            (pick("#f28b82", "#c62828"), &icons::CALLOUT_DANGER)
        }
        "success" | "check" | "done" => (pick("#a9b665", "#15803d"), &icons::CALLOUT_SUCCESS),
        "tip" | "hint" | "important" => (pick("#89b482", "#0f766e"), &icons::CALLOUT_TIP),
        "quote" | "cite" => (theme.text_muted, &icons::CALLOUT_QUOTE),
        "example" => (theme.accent, &icons::CALLOUT_INFO),
        "abstract" | "summary" | "tldr" => (pick("#7dc4c4", "#0e7490"), &icons::CALLOUT_INFO),
        _ => (pick("#8ab4f8", "#2563eb"), &icons::CALLOUT_INFO),
    };
    (callout_ink(theme, color), glyph)
}

/// The header wash a callout of `tone` sits on.
pub(crate) fn callout_wash(theme: &Theme, tone: Color) -> Color {
    tone.alpha(if theme.dark { 0.06 } else { 0.05 })
}

/// `color` lifted toward the body text until it reads at AA on its callout's header wash.
fn callout_ink(theme: &Theme, color: Color) -> Color {
    let wash = theme
        .bg_primary
        .mix(color, if theme.dark { 0.06 } else { 0.05 });
    crate::theme::legible(color, wash, theme.text_normal, 4.5)
}

fn tone(value: &str) -> Color {
    rune::color::hex(value).expect("callout tones are valid sRGB hex")
}

#[allow(clippy::too_many_arguments)]
fn list_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    list: &List,
    lines: &Lines,
    start: usize,
    links: &LinkSeq,
) -> El {
    let mut block = col()
        .key(format!("pane:{pane}:list-{start}"))
        .w_full()
        .gap(4.0);
    let _nest = ScopeGuard::nested(true);
    let item_scope = scope();
    if item_scope.indent > MAX_TARGET_DEPTH {
        return block;
    }
    // The marker column fits the widest number in the list, so `9.` and `10.` share an edge,
    // and is one line tall, so the marker centres on its item's first line.
    let digits = if list.ordered {
        (list.start + list.items.len().saturating_sub(1) as u64)
            .to_string()
            .len()
    } else {
        0
    };
    let marker_w = if list.ordered {
        ((digits + 1) as f32 * theme.note_size * 0.6 + 4.0).ceil()
    } else {
        (theme.note_size * 1.1).ceil()
    };
    for (index, item) in list.items.iter().enumerate() {
        let marker = match item.task {
            Some(task) => task_marker(theme, task, format!("pane:{pane}:task-{start}-{index}")),
            None if list.ordered => text(format!("{}.", list.start + index as u64))
                .font(theme.note(400.0))
                .color(theme.md.list_marker)
                .nowrap(),
            None => {
                let dot = theme.bullet_dot();
                el().size(dot, dot)
                    .radius(dot / 2.0)
                    .fill(theme.md.list_marker)
            }
        };
        let mut content = col().gap(4.0);
        let container = if item_scope.indent <= MAX_INDENT_DEPTH {
            content = content.grow(1.0).min_w(0.0);
            let slot = row().w(marker_w).h(theme.note_line).items_center();
            let slot = if list.ordered && item.task.is_none() {
                slot.justify_end().pr(4.0)
            } else {
                slot.justify_center()
            };
            row()
                .items_start()
                .gap(if item.task.is_some() { 8.0 } else { 4.0 })
                .child(slot.child(marker))
        } else {
            content = content.w_full();
            col().items_start().child(marker)
        };
        // An item's blocks have their own anchors but share the item's indentation.
        let _anchors = ScopeGuard::nested(false);
        let content = blocks_within(
            content,
            theme,
            state,
            pane,
            path,
            &item.blocks,
            lines,
            &format!("pane:{pane}:item-{start}-{index}"),
            links,
        );
        let mut container = container.child(content).w_full();
        if let Some(span) = item_span(item) {
            container = container.key(source_key(pane, lines, &span, item_scope.depth));
        }
        block = block.child(container);
    }
    block
}

fn task_marker(theme: &Theme, task: TaskState, key: String) -> El {
    let checked = task == TaskState::Checked;
    let side = theme.task_marker();
    if theme.md.square_checkbox {
        let mut box_el = el()
            .key(key)
            .role("checkbox")
            .label(crate::i18n::t(crate::i18n::Msg::Task))
            .checked(checked)
            .disabled(true)
            .size(side, side)
            .border(1.0, theme.md.checkbox_color)
            .center();
        if checked {
            let inner = (side - 6.0).max(4.0);
            box_el = box_el
                .fill(theme.bg_primary)
                .child(el().size(inner, inner).fill(theme.md.checkbox_color));
        }
        return box_el;
    }
    el().key(key)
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

/// A fenced code block; a fence that names its language shows it in a quiet header strip.
fn code_block(theme: &Theme, pane: usize, lang: Option<&str>, source: &str, start: usize) -> El {
    let mut block = col()
        .key(format!("pane:{pane}:code-{start}"))
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(8.0)
        .clip_rounded(8.0);
    if let Some(lang) = lang.filter(|lang| !lang.is_empty()) {
        block = block.child(
            row()
                .w_full()
                .h(28.0)
                .px(14.0)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], theme.border.alpha(0.7))
                .child(
                    text(lang.to_owned())
                        .font(theme.mono_at(theme.note_code().size - 2.0).tracking(0.3))
                        .color(theme.text_faint)
                        .nowrap(),
                ),
        );
    }
    block.child(
        el().w_full().px(16.0).py(12.0).child(block_text(
            rich(source.to_owned(), code_spans(theme, lang, source, 0))
                .font(theme.note_code())
                .color(theme.text_normal)
                .w_full()
                .wrap(),
            theme,
        )),
    )
}

/// The color a highlighted code token draws in. Two hue families from the palette, the accent
/// and the warning amber, plus the text greys, mixed toward the body text so every ink keeps AA
/// contrast on `code_bg` in both palettes without reading as neon.
pub(crate) fn code_ink(theme: &Theme, kind: core_markdown::TokenKind) -> Color {
    use core_markdown::TokenKind;
    // Keywords, strings and numbers take separate hues, so a highlighted block reads as code
    // instead of one wash of the accent. A neutral preset keeps the accent-and-amber pairing.
    match kind {
        TokenKind::Plain => theme.text_normal,
        TokenKind::Keyword | TokenKind::Macro | TokenKind::Tag => theme.syntax.keyword,
        TokenKind::Type | TokenKind::Function => theme.syntax.function,
        TokenKind::String => theme.syntax.string,
        TokenKind::Number => theme.syntax.number,
        TokenKind::Comment => theme.text_muted.mix(theme.text_faint, 0.5),
        TokenKind::Operator | TokenKind::Punctuation => theme.text_muted,
        TokenKind::Property => theme.syntax.property,
    }
}

/// Color spans for highlighted `source`, offset by `base` bytes into the text they style.
pub(crate) fn code_spans(
    theme: &Theme,
    lang: Option<&str>,
    source: &str,
    base: usize,
) -> Vec<Span> {
    use core_markdown::TokenKind;
    core_markdown::highlight_code(lang, source)
        .into_iter()
        .filter(|token| token.kind != TokenKind::Plain && !token.range.is_empty())
        .map(|token| {
            let span = Span::new(base + token.range.start, base + token.range.end)
                .color(code_ink(theme, token.kind));
            if token.kind == TokenKind::Comment {
                span.italic()
            } else {
                span
            }
        })
        .collect()
}

fn math_block(theme: &Theme, pane: usize, source: &str, start: usize) -> El {
    row()
        .key(format!("pane:{pane}:math-{start}"))
        .w_full()
        .fill(theme.code_bg)
        .border(1.0, theme.border)
        .radius(8.0)
        .px(16.0)
        .py(12.0)
        .justify_center()
        .child(block_text(
            text(core_markdown::format_math(source))
                .font(theme.note(400.0))
                .color(theme.text_normal)
                .wrap(),
            theme,
        ))
}

#[allow(clippy::too_many_arguments)]
fn table_block(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    table: &Table,
    lines: &Lines,
    start: usize,
    links: &LinkSeq,
) -> El {
    let columns = table.header.len();
    let weights = table_weights(table);
    let render_cell = |inlines: &[Inline], font: rune::TextStyle, color: Color| {
        let code = font.size * 0.9;
        flow(theme, state, path, pane, inlines, code, links)
            .into_el(theme, font, color)
            .w_full()
            .wrap()
    };
    let mut headers = Vec::with_capacity(columns);
    for (index, cell) in table.header.iter().enumerate() {
        headers.push(
            render_cell(cell, theme.table_text(600.0), theme.text_normal)
                .align(alignment(table.alignments.get(index).copied())),
        );
    }
    let mut rows = Vec::with_capacity(table.rows.len());
    for row in &table.rows {
        let mut cells = Vec::with_capacity(columns);
        for (index, cell) in row.iter().enumerate() {
            // Every column is data: none fades to muted ink.
            cells.push(
                render_cell(cell, theme.table_text(400.0), theme.text_normal)
                    .align(alignment(table.alignments.get(index).copied())),
            );
        }
        rows.push(cells);
    }
    // A GFM table puts its header and delimiter on the first two lines of the block.
    let first_row = lines.line(start) + 2;
    let row_keys: Vec<String> = (0..table.rows.len())
        .map(|index| {
            line_key(
                pane,
                scope().namespace,
                first_row + index,
                first_row + index,
                scope().depth + 1,
            )
        })
        .collect();
    table::view(
        theme,
        format!("pane:{pane}:table-{start}"),
        headers,
        rows,
        &weights,
        &row_keys,
        (1.0..NARROW_TABLE_PANE).contains(&state.pane_width(pane)),
    )
}

/// Below this pane width a table's cells pad less, so its columns keep their words.
const NARROW_TABLE_PANE: f32 = 480.0;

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

#[allow(clippy::too_many_arguments)]
fn blocks_view(
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    blocks: &[Block],
    lines: &Lines,
    key: &str,
    links: &LinkSeq,
) -> El {
    let _nest = ScopeGuard::nested(true);
    blocks_within(
        col().key(key).w_full().gap(8.0),
        theme,
        state,
        pane,
        path,
        blocks,
        lines,
        key,
        links,
    )
}

#[allow(clippy::too_many_arguments)]
fn blocks_within(
    container: El,
    theme: &Theme,
    state: &State,
    pane: usize,
    path: &str,
    blocks: &[Block],
    lines: &Lines,
    key: &str,
    links: &LinkSeq,
) -> El {
    let scope = scope();
    if scope.indent > MAX_TARGET_DEPTH {
        // Nothing deeper is drawn, so the draw cannot exhaust the stack on a hostile note.
        return container;
    }
    container.children(blocks.iter().enumerate().map(|(index, block)| {
        el().key(source_key(pane, lines, &block.span, scope.depth))
            .w_full()
            .child(block_view(
                theme,
                state,
                pane,
                path,
                block,
                lines,
                &format!("{key}-{index}"),
                links,
            ))
    }))
}

/// Line numbers of a note's source, for the keys that name the lines an element shows.
pub struct Lines {
    starts: Vec<usize>,
}

impl Lines {
    pub fn new(source: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(source.match_indices('\n').map(|(index, _)| index + 1));
        Self { starts }
    }

    /// How many lines the source has.
    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// The byte offset where 1-based `line` starts.
    pub fn start(&self, line: usize) -> Option<usize> {
        self.starts.get(line.checked_sub(1)?).copied()
    }

    /// The 1-based line that holds byte `offset`.
    pub fn line(&self, offset: usize) -> usize {
        self.starts.partition_point(|start| *start <= offset)
    }
}

/// The reading-view key of an element that shows `span` of `pane`'s note.
///
/// Keys carry the 1-based source line range they show, so a search match can name the
/// deepest element around its line.
pub fn source_key(pane: usize, lines: &Lines, span: &Range<usize>, depth: u32) -> String {
    let first = lines.line(span.start);
    let last = lines.line(span.end.saturating_sub(1).max(span.start));
    line_key(pane, scope().namespace, first, last, depth)
}

/// The nesting depth is part of the key: a quote and the paragraph inside it show the same
/// lines, and the reveal must reach the inner one. An embedded note has its own namespace.
fn line_key(pane: usize, namespace: u32, first: usize, last: usize, depth: u32) -> String {
    if namespace == 0 {
        format!("pane:{pane}:lines-{first}-{last}-{depth}")
    } else {
        format!("pane:{pane}:e{namespace}:lines-{first}-{last}-{depth}")
    }
}

/// The span a list item covers: its first block to its last. Empty items have none.
fn item_span(item: &ListItem) -> Option<Range<usize>> {
    let first = item.blocks.first()?.span.start;
    let last = item.blocks.last()?.span.end;
    (first < last).then_some(first..last)
}

/// Whether a callout draws folded for `path`'s note: its marker, flipped by the reader.
fn callout_folded(state: &State, path: &str, start: usize, callout: &Callout) -> bool {
    let fold_key = format!("{path}:{start}");
    callout.folded.unwrap_or(false) ^ state.toggled_callouts.contains(&fold_key)
}

/// One keyed source range the reading view draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTarget {
    /// 1-based source lines the element shows.
    pub lines: Range<usize>,
    /// The element's key.
    pub key: String,
    /// Nesting depth, higher for an element drawn inside another.
    pub depth: u32,
}

/// Every element the reading view keys with a source line range, in document order.
///
/// This mirrors what `content`, `blocks_view`, `list_view` and `table_block` key: top-level
/// blocks, blocks inside quotes, callouts and footnotes, list items and table rows.
pub fn source_targets(
    pane: usize,
    state: &State,
    path: &str,
    lines: &Lines,
    document: &Document,
) -> Vec<SourceTarget> {
    let mut targets = Vec::new();
    collect_targets(
        &document.blocks,
        pane,
        state,
        path,
        lines,
        Scope::ROOT,
        &mut targets,
    );
    targets
}

#[allow(clippy::too_many_arguments)]
fn collect_targets(
    blocks: &[Block],
    pane: usize,
    state: &State,
    path: &str,
    lines: &Lines,
    scope: Scope,
    targets: &mut Vec<SourceTarget>,
) {
    if scope.indent > MAX_TARGET_DEPTH {
        return;
    }
    let nested = scope.nested(true);
    for block in blocks {
        targets.push(target(pane, lines, &block.span, scope.depth));
        match &block.kind {
            BlockKind::Quote(inner) => {
                collect_targets(inner, pane, state, path, lines, nested, targets);
            }
            BlockKind::Callout(callout) => {
                // A folded callout draws no body, so nothing in it can be scrolled to.
                if !callout_folded(state, path, block.span.start, callout) {
                    collect_targets(&callout.blocks, pane, state, path, lines, nested, targets);
                }
            }
            BlockKind::FootnoteDefinition(footnote) => {
                collect_targets(&footnote.blocks, pane, state, path, lines, nested, targets);
            }
            BlockKind::List(list) if nested.indent <= MAX_TARGET_DEPTH => {
                for item in &list.items {
                    if let Some(span) = item_span(item) {
                        targets.push(target(pane, lines, &span, nested.depth));
                    }
                    collect_targets(
                        &item.blocks,
                        pane,
                        state,
                        path,
                        lines,
                        nested.nested(false),
                        targets,
                    );
                }
            }
            BlockKind::Table(table) => {
                let first_row = lines.line(block.span.start) + 2;
                for index in 0..table.rows.len() {
                    let line = first_row + index;
                    targets.push(SourceTarget {
                        lines: line..line,
                        key: line_key(pane, 0, line, line, nested.depth),
                        depth: nested.depth,
                    });
                }
            }
            _ => {}
        }
    }
}

fn target(pane: usize, lines: &Lines, span: &Range<usize>, depth: u32) -> SourceTarget {
    let first = lines.line(span.start);
    let last = lines.line(span.end.saturating_sub(1).max(span.start));
    SourceTarget {
        lines: first..last,
        key: line_key(pane, 0, first, last, depth),
        depth,
    }
}

/// The key of the deepest element that shows source `line`, or of the nearest element that
/// starts before it. `None` when the note draws nothing at or before the line.
pub fn source_key_at(
    pane: usize,
    state: &State,
    path: &str,
    lines: &Lines,
    document: &Document,
    line: usize,
) -> Option<String> {
    let targets = source_targets(pane, state, path, lines, document);
    if let Some(deepest) = targets
        .iter()
        .filter(|target| target.lines.start <= line && line <= target.lines.end)
        .min_by_key(|target| {
            let span = target.lines.end - target.lines.start;
            (span, Reverse(target.depth))
        })
    {
        return Some(deepest.key.clone());
    }
    targets
        .into_iter()
        .filter(|target| target.lines.start <= line)
        .max_by_key(|target| (target.lines.start, target.depth))
        .map(|target| target.key)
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
                            .color(cx.theme.md.code)
                            .bg(
                                crate::editor_view::inline_code_bg(cx.theme, scope().quote),
                                code_size * 0.1,
                            ),
                    );
                }
                // A role's color goes on before its children, so a nested role (a link or
                // code inside bold text) keeps its own ink.
                Inline::Emphasis(children) => {
                    let start = self.len();
                    let at = self.spans.len();
                    self.push_inlines(cx, children, code_size);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len())
                            .italic()
                            .color(cx.theme.md.italic),
                    );
                }
                Inline::Strong(children) => {
                    let start = self.len();
                    let at = self.spans.len();
                    self.push_inlines(cx, children, code_size);
                    self.spans.insert(
                        at,
                        Span::new(start, self.len())
                            .weight(600.0)
                            .color(cx.theme.md.bold),
                    );
                }
                Inline::Strike(children) => {
                    let start = self.len();
                    let at = self.spans.len();
                    self.push_inlines(cx, children, code_size);
                    self.spans
                        .insert(at, Span::new(start, self.len()).color(cx.theme.md.strike));
                    self.strikes.push((start, self.len()));
                }
                Inline::Highlight(children) => {
                    let start = self.len();
                    self.push_inlines(cx, children, code_size);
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
                    self.push_inlines(cx, children, code_size);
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
                        self.push_inlines(cx, children, code_size);
                    }
                    let end = self.len();
                    let destination = markdown_destination(cx.state, cx.source, url);
                    let missing = matches!(destination, Some(MarkdownDestination::Missing(_)));
                    let external = matches!(destination, Some(MarkdownDestination::External(_)));
                    let color = if missing {
                        cx.theme.text_muted
                    } else if external {
                        cx.theme.md.external_link
                    } else {
                        cx.theme.link
                    };
                    let mut span = Span::new(start, end).color(color);
                    if missing {
                        span = span.underline(color);
                    } else if cx.theme.md.link_underline.a > 0.0 {
                        span = span.underline(cx.theme.md.link_underline);
                    }
                    self.spans.push(span);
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
                            .color(cx.theme.md.tag)
                            .size(cx.theme.tag_size()),
                    );
                    self.boxes.push((
                        range,
                        SpanBox::new()
                            .bg(cx.theme.md.tag_bg)
                            .radius(cx.theme.md.tag_radius)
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
                    // Formatted math reads as prose in the note font, like rendered TeX.
                    self.text.push_str(&core_markdown::format_math(text));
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
            let mut span = Span::new(start, end).color(cx.theme.link);
            if cx.theme.md.link_underline.a > 0.0 {
                span = span.underline(cx.theme.md.link_underline);
            }
            self.spans.push(span);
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
        let mut element = readable(
            rich(value, spans)
                .font(font)
                .color(color)
                .w_full()
                .span_radius(4.0),
            theme,
        );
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
        if !links.is_empty() && !scope().preview {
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
