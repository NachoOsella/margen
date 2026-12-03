//! The document model: the blocks and inlines a view draws and the index reads.
//!
//! The model owns no source text. Every block carries a byte range into the source that produced
//! it, so the editor can map a rendered block back to the Markdown it came from.

use std::ops::Range;

/// A parsed note: its frontmatter properties and its blocks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    /// Frontmatter properties in file order. Empty when the note has no frontmatter, when the
    /// block is not valid YAML, or when it is not a mapping.
    pub properties: Vec<(String, PropertyValue)>,
    /// Top-level blocks in source order.
    pub blocks: Vec<Block>,
    /// Byte range of the raw frontmatter in the source, delimiters included.
    pub frontmatter: Option<Range<usize>>,
    /// Wikilinks and embeds inside frontmatter values, in property order, with spans inside the
    /// value. Keys and YAML comments are not scanned. [`crate::link_occurrences`] adds the body.
    pub frontmatter_links: Vec<LinkOccurrence>,
    /// Byte ranges of inline code, inline formulas and display formulas, in document order, each
    /// covering its delimiters. Their content is literal: no tags, links or card syntax inside
    /// them. Inlines do not carry spans, so a caller that scans the source for its own syntax skips
    /// these ranges rather than searching the parser's normalized text.
    pub verbatim: Vec<Range<usize>>,
    /// Byte ranges of literal prose, in document order: text outside code, links (label and
    /// destination), images, HTML and frontmatter. What a mention search may read.
    pub prose: Vec<Range<usize>>,
}

impl Document {
    /// The source with the frontmatter removed. Word and character counts skip frontmatter.
    pub fn body<'a>(&self, source: &'a str) -> &'a str {
        let start = self.frontmatter.as_ref().map_or(0, |span| span.end);
        source.get(start..).unwrap_or_default()
    }

    /// A property by key. YAML keys keep their order, so `properties` stays authoritative.
    pub fn property(&self, key: &str) -> Option<&PropertyValue> {
        self.properties
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    /// Word count of the body, as the status bar reports it.
    pub fn word_count(&self, source: &str) -> usize {
        crate::text::word_count(self.body(source))
    }

    /// Character count of the body, spaces included, as the status bar reports it.
    pub fn char_count(&self, source: &str) -> usize {
        crate::text::char_count(self.body(source))
    }

    /// The note as plain text: inline formatting removed, one line per block.
    pub fn plain_text(&self) -> String {
        crate::text::blocks_text(&self.blocks)
    }
}

/// One frontmatter value, mapped from YAML onto the fields the properties panel edits.
#[derive(Clone, Debug, PartialEq)]
pub enum PropertyValue {
    /// A scalar string that is not a date.
    Text(String),
    /// A YAML sequence, flattened to its scalar items.
    List(Vec<String>),
    /// A `YYYY-MM-DD` string. Kept as written rather than parsed into a calendar type.
    Date(String),
    /// Any YAML number. Integers arrive as `3.0`, which formats as `3`.
    Number(f64),
    Bool(bool),
    /// An empty value (`key:` with nothing after it, or an explicit `null`).
    Empty,
}

impl PropertyValue {
    /// The value as one line of text, for display and search.
    pub fn text(&self) -> String {
        match self {
            PropertyValue::Text(text) | PropertyValue::Date(text) => text.clone(),
            PropertyValue::List(items) => items.join(", "),
            PropertyValue::Number(number) => format_number(*number),
            PropertyValue::Bool(boolean) => boolean.to_string(),
            PropertyValue::Empty => String::new(),
        }
    }
}

pub(crate) fn format_number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// A block of the document and the source bytes it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// Byte range in the source the caller parsed.
    pub span: Range<usize>,
    pub kind: BlockKind,
}

/// What a block is. The variants mirror what a reading view draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading(Heading),
    Paragraph(Vec<Inline>),
    List(List),
    /// A blockquote that is not a callout.
    Quote(Vec<Block>),
    Callout(Callout),
    CodeBlock(CodeBlock),
    Table(Table),
    ThematicBreak,
    /// Raw HTML kept for rendering as written.
    Html(String),
    /// `[^label]: ...` at the top level. Footnote references stay inline.
    FootnoteDefinition(FootnoteDefinition),
}

/// A heading with the anchor id derived from its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// `1` for `#`, up to `6` for `######`.
    pub level: u8,
    pub inlines: Vec<Inline>,
    /// Slug of the heading text, numbered when the note repeats a heading.
    pub id: String,
}

impl Heading {
    /// The heading text with inline formatting removed. `[[note#heading]]` matches this, not `id`.
    pub fn text(&self) -> String {
        crate::text::inlines_text(&self.inlines)
    }
}

/// A list. Items hold blocks, so a tight item is a single paragraph and a loose item can contain
/// anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub ordered: bool,
    /// The first number of an ordered list, `1` for an unordered one.
    pub start: u64,
    pub items: Vec<ListItem>,
}

/// One list item, with its task state when it is a GFM task item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub task: Option<TaskState>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    /// `- [ ]`
    Unchecked,
    /// `- [x]`
    Checked,
}

/// An Obsidian callout: `> [!type] title`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callout {
    /// The type as written, lowercased: `note`, `warning`, or a custom type.
    pub kind: String,
    /// The title after `[!type]`. Titles keep their inlines so a link in a title survives.
    /// When the note omits the title, this is the capitalized kind.
    pub title: Vec<Inline>,
    /// `Some(true)` for `[!note]-`, `Some(false)` for `[!note]+`, and `None` without a marker.
    pub folded: Option<bool>,
    pub blocks: Vec<Block>,
}

impl Callout {
    pub fn title_text(&self) -> String {
        crate::text::inlines_text(&self.title)
    }
}

/// A fenced or indented code block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlock {
    /// The first word of the fence info string, lowercased, when the fence had one.
    pub lang: Option<String>,
    pub text: String,
}

/// A GFM table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// One alignment per column, as declared by the delimiter row.
    pub alignments: Vec<Alignment>,
    pub header: Vec<Vec<Inline>>,
    /// Rows of cells; each cell holds its inlines.
    pub rows: Vec<Vec<Vec<Inline>>>,
}

/// Column alignment of a table cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FootnoteDefinition {
    pub label: String,
    pub blocks: Vec<Block>,
}

/// One `[[wikilink]]` or `![[embed]]` occurrence and where it sits in the source.
///
/// Unlike [`crate::outgoing_links`], occurrences keep duplicates, the alias and the source span,
/// which is what the index needs to list every mention of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkOccurrence {
    /// The note or file the link points at. Empty for a same-note link like `[[#heading]]`.
    pub target: String,
    /// The text after `#`, verbatim.
    pub heading: Option<String>,
    /// The display text after `|`.
    pub alias: Option<String>,
    /// `true` for `![[...]]`.
    pub embed: bool,
    /// Byte range of the full `[[...]]` or `![[...]]` in the source, delimiters included.
    pub span: Range<usize>,
    /// YAML scalar style of the frontmatter value that holds the link; `None` for body links.
    ///
    /// A rewriter needs this to escape the replacement for the scalar it lands in: a quote is
    /// literal in a single-quoted value but must be escaped in a double-quoted one.
    pub style: Option<ScalarStyle>,
}

/// The YAML scalar style a frontmatter value was written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarStyle {
    Plain,
    SingleQuoted,
    DoubleQuoted,
    Literal,
    Folded,
}

/// Inline content. Wikilinks and tags are first-class so views and the index do not re-parse text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    /// Inline code. Its content is literal: no tags or links inside it.
    Code(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    /// `==highlighted==` text, Obsidian's extension. Escaped `\==`, code and math keep their
    /// equals signs as text.
    Highlight(Vec<Inline>),
    /// Text between a bare `<u>` and `</u>`, Obsidian's underline. Only those two tags count: a
    /// tag with attributes or any other HTML stays [`Inline::Html`], so no raw HTML is rendered.
    Underline(Vec<Inline>),
    /// A Markdown link: `[text](url)`.
    Link {
        url: String,
        children: Vec<Inline>,
    },
    /// An Obsidian wikilink or embed: `[[target]]`, `[[target#heading]]`, `[[target|alias]]`,
    /// `![[target]]`.
    WikiLink {
        /// The note or file the link points at. Empty for a same-note link like `[[#heading]]`.
        target: String,
        /// The text after `#`, verbatim. A block reference such as `#^abc` lands here too.
        heading: Option<String>,
        /// The display text after `|`. `None` when the link has no alias.
        alias: Option<String>,
        /// `true` for `![[...]]`; `embed` links resolve against attachments too.
        embed: bool,
        /// Byte range of the full `[[...]]` or `![[...]]` in the source, delimiters included.
        span: Range<usize>,
    },
    /// `#tag` or `#tag/sub` in the body. The name excludes the leading `#`.
    Tag {
        name: String,
    },
    /// A hard line break.
    LineBreak,
    /// A line break inside a paragraph.
    SoftBreak,
    /// A Markdown image: `![alt](src)`.
    Image {
        src: String,
        alt: String,
    },
    /// TeX between `$...$` (`display: false`) or `$$...$$` (`display: true`). The content is kept
    /// verbatim: no tags or links are extracted from it. A display formula that stands on its own
    /// arrives as a paragraph holding a single `display: true` math inline.
    Math {
        text: String,
        display: bool,
    },
    /// A `[^label]` footnote reference.
    FootnoteReference {
        label: String,
    },
    /// Raw inline HTML kept as written.
    Html(String),
}
