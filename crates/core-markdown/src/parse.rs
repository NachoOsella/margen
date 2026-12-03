//! Turn Markdown source into the document model.
//!
//! One pass over `pulldown-cmark`'s event stream builds the block tree. The CommonMark parser
//! handles syntax and escapes; this module groups events into blocks, adds Obsidian callouts, and
//! lifts tags out of text runs. Wikilinks arrive as links from the parser itself: `[[target]]`,
//! `[[target#heading]]`, `[[target|alias]]` and `![[target]]` are recognised by
//! `Options::ENABLE_WIKILINKS`.

use std::ops::Range;

use pulldown_cmark::{
    Alignment as GfmAlignment, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag,
    TagEnd,
};

use crate::model::{
    Alignment, Block, BlockKind, Callout, CodeBlock, Document, FootnoteDefinition, Heading, Inline,
    List, ListItem, Table, TaskState,
};

/// Parse a note. Frontmatter is split first; block spans are byte ranges into `source`.
pub(crate) fn document(source: &str) -> Document {
    let frontmatter = crate::frontmatter::split(source);
    let (properties, frontmatter_span, frontmatter_links) = match frontmatter {
        Some(frontmatter) => (
            frontmatter.properties,
            Some(frontmatter.span),
            frontmatter.links,
        ),
        None => (Vec::new(), None, Vec::new()),
    };
    let body_start = frontmatter_span.as_ref().map_or(0, |span| span.end);
    let body = source.get(body_start..).unwrap_or_default();
    let events = collect_events(body, body_start);

    let mut builder = Builder {
        events: &events,
        source,
        position: 0,
        slugs: Vec::new(),
        verbatim: Vec::new(),
    };
    let prose = prose_ranges(&events, source);
    let blocks = builder.blocks(None);

    Document {
        properties,
        blocks,
        frontmatter: frontmatter_span,
        frontmatter_links,
        verbatim: builder.verbatim,
        prose,
    }
}

/// Literal text runs that sit in prose: not inside a link, image, code block, HTML block or an
/// inline HTML element such as `<span>..</span>`.
fn prose_ranges(events: &[(Event<'static>, Range<usize>)], source: &str) -> Vec<Range<usize>> {
    let mut prose = Vec::new();
    let mut hidden = 0usize;
    // Open inline HTML elements in the current block. A block end closes whatever is left, so
    // an unbalanced tag cannot hide the rest of the note.
    let mut html = 0usize;
    for (event, range) in events {
        match event {
            Event::Start(
                Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock,
            ) => {
                hidden += 1;
            }
            Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock | TagEnd::HtmlBlock) => {
                hidden = hidden.saturating_sub(1);
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::TableCell | TagEnd::Item,
            ) => html = 0,
            Event::InlineHtml(tag) => html = inline_html_depth(html, tag),
            Event::Text(text)
                if hidden == 0 && html == 0 && source.get(range.clone()) == Some(&**text) =>
            {
                prose.push(range.clone());
            }
            _ => {}
        }
    }
    prose
}

/// The inline HTML nesting after `tag`: an opening tag goes one deeper, a closing tag one
/// shallower, and comments, declarations, self-closing and void tags leave it unchanged.
fn inline_html_depth(depth: usize, tag: &str) -> usize {
    const VOID: [&str; 8] = ["br", "hr", "img", "input", "wbr", "meta", "link", "source"];
    let tag = tag.trim();
    if tag.starts_with("</") {
        return depth.saturating_sub(1);
    }
    let Some(rest) = tag.strip_prefix('<') else {
        return depth;
    };
    if rest.starts_with(['!', '?']) || tag.ends_with("/>") {
        return depth;
    }
    let name: String = rest
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    if name.is_empty() || VOID.contains(&name.as_str()) {
        depth
    } else {
        depth + 1
    }
}

fn options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_WIKILINKS);
    options.insert(Options::ENABLE_MATH);
    options
}

/// The parser splits text at brackets, escapes and entities. Adjacent literal runs are merged so
/// tag scanning sees whole words, while decoded runs stay on their own: their source slice differs
/// from their text, which is how the builder knows not to read a tag out of `&#35;` or `\#`.
/// Every event is owned so the document outlives the source slice.
fn collect_events(body: &str, offset: usize) -> Vec<(Event<'static>, Range<usize>)> {
    let mut events: Vec<(Event<'static>, Range<usize>)> = Vec::new();
    let mut previous_literal = false;
    for (event, raw_range) in Parser::new_ext(body, options()).into_offset_iter() {
        let literal = match &event {
            Event::Text(text) => body.get(raw_range.clone()) == Some(&**text),
            _ => false,
        };
        let range = raw_range.start + offset..raw_range.end + offset;
        match (&event, events.last_mut()) {
            (Event::Text(text), Some((Event::Text(previous), previous_range)))
                if literal && previous_literal && previous_range.end == range.start =>
            {
                let mut merged = String::with_capacity(previous.len() + text.len());
                merged.push_str(previous);
                merged.push_str(text);
                *previous = merged.into();
                previous_range.end = range.end;
            }
            _ => events.push((event.into_static(), range)),
        }
        previous_literal = literal;
    }
    events
}

struct Builder<'a> {
    events: &'a [(Event<'static>, Range<usize>)],
    /// The full source the caller parsed; event ranges index into it.
    source: &'a str,
    position: usize,
    /// Heading slugs already used in this note, so repeated headings get distinct ids.
    slugs: Vec<String>,
    /// Ranges of inline code and formulas, in document order.
    verbatim: Vec<Range<usize>>,
}

impl<'a> Builder<'a> {
    fn peek(&self) -> Option<(&'a Event<'static>, &'a Range<usize>)> {
        self.events
            .get(self.position)
            .map(|(event, range)| (event, range))
    }

    /// The source range of the event at the cursor.
    fn range(&self) -> Range<usize> {
        self.events[self.position].1.clone()
    }

    fn peek_event(&self) -> Option<&'a Event<'static>> {
        self.events.get(self.position).map(|(event, _)| event)
    }

    /// The end offset of the last consumed event, used to close a block's span.
    fn last_end(&self) -> usize {
        self.events
            .get(self.position.saturating_sub(1))
            .map_or(0, |(_, range)| range.end)
    }

    fn blocks(&mut self, end: Option<&TagEnd>) -> Vec<Block> {
        let mut blocks = Vec::new();
        while let Some((event, range)) = self.peek() {
            let start = range.start;
            match event {
                Event::End(tag_end) => {
                    if end.is_some_and(|expected| same_tag(tag_end, expected)) {
                        self.position += 1;
                        break;
                    }
                    if is_block_end(tag_end) {
                        // The caller's container closes here; leave the event for it.
                        break;
                    }
                    self.position += 1;
                }
                Event::Start(tag) => match tag {
                    Tag::Paragraph => {
                        self.position += 1;
                        let inlines = self.inlines(TagEnd::Paragraph);
                        blocks.push(self.block(start, BlockKind::Paragraph(inlines)));
                    }
                    Tag::Heading { level, .. } => {
                        let level = *level;
                        self.position += 1;
                        let inlines = self.inlines(TagEnd::Heading(level));
                        let kind = heading(level, inlines, &mut self.slugs);
                        blocks.push(self.block(start, kind));
                    }
                    Tag::BlockQuote(_) => {
                        self.position += 1;
                        let inner = self.blocks(Some(&TagEnd::BlockQuote(None)));
                        let kind = self.callout(inner);
                        blocks.push(self.block(start, kind));
                    }
                    Tag::List(start_number) => {
                        let start_number = *start_number;
                        self.position += 1;
                        let list = self.list(start_number);
                        blocks.push(self.block(start, BlockKind::List(list)));
                    }
                    Tag::CodeBlock(kind) => {
                        let lang = code_lang(kind);
                        self.position += 1;
                        let text = self.block_text(TagEnd::CodeBlock);
                        blocks.push(
                            self.block(start, BlockKind::CodeBlock(CodeBlock { lang, text })),
                        );
                    }
                    Tag::Table(alignments) => {
                        let alignments = alignments.iter().map(alignment).collect();
                        self.position += 1;
                        let table = self.table(alignments);
                        blocks.push(self.block(start, BlockKind::Table(table)));
                    }
                    Tag::FootnoteDefinition(label) => {
                        let label = label.to_string();
                        self.position += 1;
                        let inner = self.blocks(Some(&TagEnd::FootnoteDefinition));
                        blocks.push(self.block(
                            start,
                            BlockKind::FootnoteDefinition(FootnoteDefinition {
                                label,
                                blocks: inner,
                            }),
                        ));
                    }
                    Tag::HtmlBlock => {
                        self.position += 1;
                        let raw = self.block_text(TagEnd::HtmlBlock);
                        blocks.push(self.block(start, BlockKind::Html(raw)));
                    }
                    other if is_block_start(other) => {
                        // An extension this crate does not model: skip the opener, keep the content.
                        self.position += 1;
                    }
                    // A tight list item has no paragraph wrapper, so a run can start with any
                    // inline opener: `- [[note]]`, `- ![[image]]`, `- **bold**`.
                    _ => {
                        let inlines = self.inline_run();
                        blocks.push(self.block(start, BlockKind::Paragraph(inlines)));
                    }
                },
                Event::Rule => {
                    let span = range.clone();
                    self.position += 1;
                    blocks.push(Block {
                        span,
                        kind: BlockKind::ThematicBreak,
                    });
                }
                // Tight list items have no paragraph wrapper; collect the run as one paragraph.
                Event::Text(_)
                | Event::Code(_)
                | Event::InlineHtml(_)
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::FootnoteReference(_)
                | Event::TaskListMarker(_) => {
                    let inlines = self.inline_run();
                    blocks.push(self.block(start, BlockKind::Paragraph(inlines)));
                }
                _ => self.position += 1,
            }
        }
        blocks
    }

    fn block(&self, start: usize, kind: BlockKind) -> Block {
        Block {
            span: start..self.last_end(),
            kind,
        }
    }

    fn list(&mut self, start_number: Option<u64>) -> List {
        let mut items = Vec::new();
        while let Some(event) = self.peek_event() {
            match event {
                Event::Start(Tag::Item) => {
                    self.position += 1;
                    items.push(self.item());
                }
                Event::End(TagEnd::List(_)) => {
                    self.position += 1;
                    break;
                }
                _ => self.position += 1,
            }
        }
        List {
            ordered: start_number.is_some(),
            start: start_number.unwrap_or(1),
            items,
        }
    }

    fn item(&mut self) -> ListItem {
        let mut blocks = Vec::new();
        let task = self.item_task(&mut blocks);
        blocks.extend(self.blocks(Some(&TagEnd::Item)));
        ListItem { task, blocks }
    }

    /// Take a GFM task marker that opens an item. A tight item emits the marker directly, a loose
    /// item emits it inside the item's first paragraph; in the loose case the paragraph is parsed
    /// here so the marker does not stay in its inlines.
    fn item_task(&mut self, blocks: &mut Vec<Block>) -> Option<TaskState> {
        if let Some((Event::TaskListMarker(checked), _)) = self.peek() {
            let state = task_state(*checked);
            self.position += 1;
            return Some(state);
        }
        let Some((Event::Start(Tag::Paragraph), paragraph)) = self.peek() else {
            return None;
        };
        let Some((Event::TaskListMarker(checked), _)) = self.events.get(self.position + 1) else {
            return None;
        };
        let state = task_state(*checked);
        let start = paragraph.start;
        self.position += 2;
        let inlines = self.inlines(TagEnd::Paragraph);
        blocks.push(self.block(start, BlockKind::Paragraph(inlines)));
        Some(state)
    }

    fn table(&mut self, alignments: Vec<Alignment>) -> Table {
        let mut header = Vec::new();
        let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
        let mut row: Option<Vec<Vec<Inline>>> = None;
        while let Some(event) = self.peek_event() {
            match event {
                // The header row arrives as cells directly inside `TableHead`, without the
                // `TableRow` wrapper body rows have.
                Event::Start(Tag::TableHead) => {
                    row = Some(Vec::new());
                    self.position += 1;
                }
                Event::End(TagEnd::TableHead) => {
                    if let Some(cells) = row.take() {
                        header = cells;
                    }
                    self.position += 1;
                }
                Event::Start(Tag::TableRow) => {
                    row = Some(Vec::new());
                    self.position += 1;
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(cells) = row.take() {
                        rows.push(cells);
                    }
                    self.position += 1;
                }
                Event::Start(Tag::TableCell) => {
                    self.position += 1;
                    let cell = self.inlines(TagEnd::TableCell);
                    if let Some(row) = row.as_mut() {
                        row.push(cell);
                    }
                }
                Event::End(TagEnd::Table) => {
                    self.position += 1;
                    break;
                }
                _ => self.position += 1,
            }
        }
        Table {
            alignments,
            header,
            rows,
        }
    }

    /// The raw text of a code or HTML block, up to `end`. Only the line ending that closes the
    /// last line is dropped; blank lines inside the block stay.
    fn block_text(&mut self, end: TagEnd) -> String {
        let mut text = String::new();
        while let Some(event) = self.peek_event() {
            match event {
                Event::End(tag_end) if same_tag(tag_end, &end) => {
                    self.position += 1;
                    break;
                }
                Event::Text(chunk) | Event::Html(chunk) => {
                    text.push_str(chunk);
                    self.position += 1;
                }
                _ => self.position += 1,
            }
        }
        trim_one_line_ending(text)
    }

    /// Inline events until `end`, which is consumed. A block boundary stops the run without
    /// consuming it, so malformed nesting cannot swallow the rest of the note.
    fn inlines(&mut self, end: TagEnd) -> Vec<Inline> {
        let mut inlines = Vec::new();
        while let Some((event, _)) = self.peek() {
            match event {
                Event::End(tag_end) if same_tag(tag_end, &end) => {
                    self.position += 1;
                    return pair_highlights(inlines);
                }
                Event::End(tag_end) if is_block_end(tag_end) => return pair_highlights(inlines),
                Event::Start(tag) if is_block_start(tag) => return pair_highlights(inlines),
                _ => self.inline_event(&mut inlines),
            }
        }
        pair_highlights(inlines)
    }

    fn inline_run(&mut self) -> Vec<Inline> {
        let mut inlines = Vec::new();
        while let Some(event) = self.peek_event() {
            match event {
                Event::Start(tag) if is_block_start(tag) => break,
                Event::End(tag_end) if is_block_end(tag_end) => break,
                _ => self.inline_event(&mut inlines),
            }
        }
        pair_highlights(inlines)
    }

    /// The closing tag of a nonempty, non-nested underline in the same inline container.
    fn underline_close(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (index, (event, _)) in self.events.iter().enumerate().skip(open + 1) {
            match event {
                Event::InlineHtml(html) if html.eq_ignore_ascii_case("<u>") => return None,
                Event::InlineHtml(html) if depth == 0 && html.eq_ignore_ascii_case("</u>") => {
                    return (index > open + 1).then_some(index);
                }
                Event::Start(tag) if is_block_start(tag) => return None,
                Event::End(tag_end) if is_block_end(tag_end) => return None,
                Event::Start(_) => depth += 1,
                Event::End(_) => depth = depth.checked_sub(1)?,
                _ => {}
            }
        }
        None
    }

    fn inline_event(&mut self, out: &mut Vec<Inline>) {
        let Some((event, range)) = self.peek() else {
            return;
        };
        match event {
            Event::Text(text) => {
                let span = range.clone();
                self.position += 1;
                if self.source.get(span.clone()) == Some(&**text) {
                    push_marked_text(out, text, escaped(self.source, span.start));
                } else {
                    // An entity or a decoded escape: never a tag, whatever it decodes to.
                    crate::tags::push_decoded(out, text);
                }
            }
            Event::Code(code) => {
                self.verbatim.push(self.range());
                out.push(Inline::Code(code.to_string()));
                self.position += 1;
            }
            Event::InlineHtml(html) => {
                let open = self.position;
                match html
                    .eq_ignore_ascii_case("<u>")
                    .then(|| self.underline_close(open))
                    .flatten()
                {
                    Some(close) => {
                        self.position += 1;
                        let mut children = Vec::new();
                        while self.position < close {
                            self.inline_event(&mut children);
                        }
                        self.position = close + 1;
                        out.push(Inline::Underline(pair_highlights(children)));
                    }
                    None => {
                        out.push(Inline::Html(html.to_string()));
                        self.position += 1;
                    }
                }
            }
            Event::InlineMath(math) => {
                self.verbatim.push(self.range());
                out.push(Inline::Math {
                    text: math.to_string(),
                    display: false,
                });
                self.position += 1;
            }
            Event::DisplayMath(math) => {
                self.verbatim.push(self.range());
                out.push(Inline::Math {
                    text: math_block(math),
                    display: true,
                });
                self.position += 1;
            }
            Event::FootnoteReference(label) => {
                out.push(Inline::FootnoteReference {
                    label: label.to_string(),
                });
                self.position += 1;
            }
            Event::SoftBreak => {
                out.push(Inline::SoftBreak);
                self.position += 1;
            }
            Event::HardBreak => {
                out.push(Inline::LineBreak);
                self.position += 1;
            }
            Event::Start(Tag::Emphasis) => {
                self.position += 1;
                out.push(Inline::Emphasis(self.inlines(TagEnd::Emphasis)));
            }
            Event::Start(Tag::Strong) => {
                self.position += 1;
                out.push(Inline::Strong(self.inlines(TagEnd::Strong)));
            }
            Event::Start(Tag::Strikethrough) => {
                self.position += 1;
                out.push(Inline::Strike(self.inlines(TagEnd::Strikethrough)));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                let wiki = wikilink_alias(link_type);
                let destination = dest_url.to_string();
                let span = range.clone();
                self.position += 1;
                let children = self.inlines(TagEnd::Link);
                out.push(match wiki {
                    Some(has_alias) => wikilink(destination, has_alias, false, span, children),
                    None => Inline::Link {
                        url: destination,
                        children,
                    },
                });
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) => {
                let wiki = wikilink_alias(link_type);
                let destination = dest_url.to_string();
                let span = range.clone();
                self.position += 1;
                let children = self.inlines(TagEnd::Image);
                out.push(match wiki {
                    Some(has_alias) => wikilink(destination, has_alias, true, span, children),
                    None => Inline::Image {
                        src: destination,
                        alt: crate::text::inlines_text(&children),
                    },
                });
            }
            // Task markers are read by the list item. Other extension containers keep their text
            // and lose the wrapper.
            _ => self.position += 1,
        }
    }
}

fn heading(level: HeadingLevel, inlines: Vec<Inline>, slugs: &mut Vec<String>) -> BlockKind {
    let text = crate::text::inlines_text(&inlines);
    let mut slug = crate::text::slugify(&text);
    if slug.is_empty() {
        // Punctuation-only headings still need a key; repeats get a numeric suffix like any
        // other. Real slugs never contain `_`, so the fallback cannot collide with one.
        slug = "_".to_owned();
    }
    let mut id = slug.clone();
    let mut suffix = 1;
    while slugs.contains(&id) {
        id = format!("{slug}-{suffix}");
        suffix += 1;
    }
    slugs.push(id.clone());
    BlockKind::Heading(Heading {
        level: level as u8,
        inlines,
        id,
    })
}

fn task_state(checked: bool) -> TaskState {
    if checked {
        TaskState::Checked
    } else {
        TaskState::Unchecked
    }
}

/// Build an [`Inline::WikiLink`] from a parsed wikilink. The parser gives the destination and the
/// display text; the target, heading and alias split happens here.
fn wikilink(
    destination: String,
    has_alias: bool,
    embed: bool,
    span: Range<usize>,
    children: Vec<Inline>,
) -> Inline {
    let (target, heading) = crate::wikilink::split_destination(&destination);
    let alias = if has_alias {
        let text = crate::text::inlines_text(&children);
        (!text.is_empty()).then_some(text)
    } else {
        None
    };
    Inline::WikiLink {
        target,
        heading,
        alias,
        embed,
        span,
    }
}

/// `Some(true)` when the wikilink had a display text after `|`.
fn wikilink_alias(link_type: &LinkType) -> Option<bool> {
    match link_type {
        LinkType::WikiLink { has_pothole } => Some(*has_pothole),
        _ => None,
    }
}

impl Builder<'_> {
    /// Turn a blockquote into a callout when its first paragraph opens with `[!type]`.
    fn callout(&self, mut blocks: Vec<Block>) -> BlockKind {
        let Some(header) = blocks.first().and_then(|block| match &block.kind {
            BlockKind::Paragraph(inlines) => {
                // `> \[!note]` is an escaped bracket, not a callout. The paragraph span points at
                // the content of the line, backslash included.
                let line = self.source.get(block.span.clone()).unwrap_or_default();
                if line.trim_start().starts_with("[!") {
                    callout_header(inlines)
                } else {
                    None
                }
            }
            _ => None,
        }) else {
            return BlockKind::Quote(blocks);
        };
        let paragraph = blocks.remove(0);
        if !header.body.is_empty() {
            blocks.insert(
                0,
                Block {
                    span: paragraph.span,
                    kind: BlockKind::Paragraph(header.body),
                },
            );
        }
        let title = if crate::text::inlines_text(&header.title).trim().is_empty() {
            vec![Inline::Text(capitalize(&header.kind))]
        } else {
            header.title
        };
        BlockKind::Callout(Callout {
            kind: header.kind,
            title,
            folded: header.folded,
            blocks,
        })
    }
}

struct CalloutHeader {
    kind: String,
    folded: Option<bool>,
    title: Vec<Inline>,
    body: Vec<Inline>,
}

/// Read `[!type]`, an optional `+`/`-` fold marker and the optional title from the first line of a
/// blockquote. Anything that does not match Obsidian's syntax leaves the quote alone.
fn callout_header(inlines: &[Inline]) -> Option<CalloutHeader> {
    let Inline::Text(first) = inlines.first()? else {
        return None;
    };
    let rest = first.strip_prefix("[!")?;
    let (kind, rest) = rest.split_once(']')?;
    let kind = kind.trim().to_lowercase();
    let valid_kind = !kind.is_empty()
        && kind
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '-' | '_'));
    if !valid_kind {
        return None;
    }
    let (folded, rest) = match (rest.strip_prefix('-'), rest.strip_prefix('+')) {
        (Some(rest), _) => (Some(true), rest),
        (None, Some(rest)) => (Some(false), rest),
        (None, None) => (None, rest),
    };
    // A title line can end with a hard break: two trailing spaces put the callout body on the next
    // line, and the title stops at the break.
    let line_end = inlines
        .iter()
        .position(|inline| matches!(inline, Inline::SoftBreak | Inline::LineBreak))
        .unwrap_or(inlines.len());
    // Keep the space before a trailing link or emphasis; trim it when the line ends here.
    let rest = if line_end == 1 {
        rest.trim()
    } else {
        rest.trim_start()
    };
    // `rest` is already decoded text from the inline pass: re-scanning it would turn the `#` of
    // `\#escaped` or `&#35;entity` back into a tag.
    let mut title = Vec::new();
    if !rest.is_empty() {
        title.push(Inline::Text(rest.to_string()));
    }
    title.extend(inlines[1..line_end].iter().cloned());
    let body = if line_end < inlines.len() {
        inlines[line_end + 1..].to_vec()
    } else {
        Vec::new()
    };
    Some(CalloutHeader {
        kind,
        folded,
        title,
        body,
    })
}

fn capitalize(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

fn code_lang(kind: &CodeBlockKind<'_>) -> Option<String> {
    let info = match kind {
        CodeBlockKind::Fenced(info) => info,
        CodeBlockKind::Indented => return None,
    };
    info.split_whitespace()
        .next()
        .map(|word| word.to_lowercase())
        .filter(|word| !word.is_empty())
}

fn alignment(alignment: &GfmAlignment) -> Alignment {
    match alignment {
        GfmAlignment::None => Alignment::None,
        GfmAlignment::Left => Alignment::Left,
        GfmAlignment::Center => Alignment::Center,
        GfmAlignment::Right => Alignment::Right,
    }
}

/// End tags compare loosely: a heading or list closes with the level or kind it opened with, and
/// this crate never enables the extensions that would add more detail to an end tag.
fn same_tag(left: &TagEnd, right: &TagEnd) -> bool {
    matches!(
        (left, right),
        (TagEnd::Paragraph, TagEnd::Paragraph)
            | (TagEnd::Heading(_), TagEnd::Heading(_))
            | (TagEnd::BlockQuote(_), TagEnd::BlockQuote(_))
            | (TagEnd::CodeBlock, TagEnd::CodeBlock)
            | (TagEnd::HtmlBlock, TagEnd::HtmlBlock)
            | (TagEnd::List(_), TagEnd::List(_))
            | (TagEnd::Item, TagEnd::Item)
            | (TagEnd::FootnoteDefinition, TagEnd::FootnoteDefinition)
            | (TagEnd::DefinitionList, TagEnd::DefinitionList)
            | (TagEnd::DefinitionListTitle, TagEnd::DefinitionListTitle)
            | (
                TagEnd::DefinitionListDefinition,
                TagEnd::DefinitionListDefinition
            )
            | (TagEnd::Table, TagEnd::Table)
            | (TagEnd::TableHead, TagEnd::TableHead)
            | (TagEnd::TableRow, TagEnd::TableRow)
            | (TagEnd::TableCell, TagEnd::TableCell)
            | (TagEnd::Emphasis, TagEnd::Emphasis)
            | (TagEnd::Strong, TagEnd::Strong)
            | (TagEnd::Strikethrough, TagEnd::Strikethrough)
            | (TagEnd::Superscript, TagEnd::Superscript)
            | (TagEnd::Subscript, TagEnd::Subscript)
            | (TagEnd::Link, TagEnd::Link)
            | (TagEnd::Image, TagEnd::Image)
            | (TagEnd::MetadataBlock(_), TagEnd::MetadataBlock(_))
    )
}

fn is_block_start(tag: &Tag<'_>) -> bool {
    matches!(
        tag,
        Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::BlockQuote(_)
            | Tag::CodeBlock(_)
            | Tag::HtmlBlock
            | Tag::List(_)
            | Tag::Item
            | Tag::FootnoteDefinition(_)
            | Tag::Table(_)
            | Tag::TableHead
            | Tag::TableRow
            | Tag::TableCell
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
    )
}

fn is_block_end(tag_end: &TagEnd) -> bool {
    matches!(
        tag_end,
        TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::CodeBlock
            | TagEnd::HtmlBlock
            | TagEnd::List(_)
            | TagEnd::Item
            | TagEnd::FootnoteDefinition
            | TagEnd::Table
            | TagEnd::TableHead
            | TagEnd::TableRow
            | TagEnd::TableCell
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
    )
}

/// Stands for one `==` delimiter between parsing a run and pairing its delimiters. It never
/// leaves the parser: [`pair_highlights`] turns every one into a highlight or back into text.
const HIGHLIGHT_MARK: &str = "\u{0}==";

fn is_mark(inline: &Inline) -> bool {
    matches!(inline, Inline::Html(html) if html == HIGHLIGHT_MARK)
}

/// Push a literal text run, keeping every `==` (exactly two equals signs) as a delimiter mark.
/// An escaped first character cannot open one, as a `\=` arrives as its own decoded run.
fn push_marked_text(out: &mut Vec<Inline>, text: &str, escaped_first: bool) {
    let bytes = text.as_bytes();
    let mut rest = 0;
    let mut index = 0;
    let mut first = escaped_first;
    while index < bytes.len() {
        if bytes[index] != b'=' {
            index += 1;
            continue;
        }
        let run_start = index;
        while index < bytes.len() && bytes[index] == b'=' {
            index += 1;
        }
        let after_escape = run_start == 0 && escaped_first;
        if index - run_start == 2 && !after_escape {
            crate::tags::push_text(out, &text[rest..run_start], first);
            first = false;
            out.push(Inline::Html(HIGHLIGHT_MARK.to_owned()));
            rest = index;
        }
    }
    crate::tags::push_text(out, &text[rest..], first && rest == 0);
}

/// Pairs the `==` marks of one inline container into highlights. An opening mark needs text
/// right after it and a closing one text right before it, as in Obsidian; any mark left over
/// is the text `==` again.
fn pair_highlights(inlines: Vec<Inline>) -> Vec<Inline> {
    if !inlines.iter().any(is_mark) {
        return inlines;
    }
    let opens = |next: Option<&Inline>| match next {
        Some(Inline::Text(text)) => text.chars().next().is_some_and(|c| !c.is_whitespace()),
        Some(inline) => !is_mark(inline),
        None => false,
    };
    let closes = |previous: Option<&Inline>| match previous {
        Some(Inline::Text(text)) => text.chars().next_back().is_some_and(|c| !c.is_whitespace()),
        Some(inline) => !is_mark(inline),
        None => false,
    };
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    // Where the open highlight's content starts in `out`.
    let mut open: Option<usize> = None;
    let mut items = inlines.into_iter().peekable();
    while let Some(inline) = items.next() {
        if !is_mark(&inline) {
            push_inline(&mut out, inline);
            continue;
        }
        match open {
            Some(start) if out.len() > start && closes(out.last()) => {
                let children = out.split_off(start);
                // Drop the opening mark, which held its place.
                out.pop();
                push_inline(&mut out, Inline::Highlight(children));
                open = None;
            }
            _ if opens(items.peek()) => {
                if let Some(start) = open.take() {
                    // An earlier opener that never closed is plain text.
                    out[start - 1] = Inline::Text("==".to_owned());
                }
                // The mark stays in place, so text after it never joins the text before.
                out.push(inline);
                open = Some(out.len());
            }
            _ => push_inline(&mut out, Inline::Text("==".to_owned())),
        }
    }
    if let Some(start) = open {
        out[start - 1] = Inline::Text("==".to_owned());
    }
    merge_text(out)
}

/// Appends `inline`, joining it to a text run it continues.
fn push_inline(out: &mut Vec<Inline>, inline: Inline) {
    match (out.last_mut(), inline) {
        (Some(Inline::Text(previous)), Inline::Text(text)) => previous.push_str(&text),
        (_, inline) => out.push(inline),
    }
}

/// Joins adjacent text runs and drops empty ones.
fn merge_text(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    for inline in inlines {
        if matches!(&inline, Inline::Text(text) if text.is_empty()) {
            continue;
        }
        push_inline(&mut out, inline);
    }
    out
}

/// Whether the character at `offset` was backslash-escaped. `pulldown-cmark` leaves the backslash
/// out of the escaped character's range, so the source byte before the range is the marker.
fn escaped(source: &str, offset: usize) -> bool {
    let mut backslashes = 0;
    for byte in source[..offset].bytes().rev() {
        if byte == b'\\' {
            backslashes += 1;
        } else {
            break;
        }
    }
    backslashes % 2 == 1
}

/// Math display text without the line ending that belongs to the `$$` fences.
fn math_block(text: &str) -> String {
    let text = text
        .strip_prefix("\r\n")
        .or_else(|| text.strip_prefix('\n'))
        .unwrap_or(text);
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    text.to_string()
}

/// Drop the single line ending that closes the last line of a block. Blank lines after it are part
/// of the block's text.
fn trim_one_line_ending(mut text: String) -> String {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    text
}
