//! Frontmatter: split a leading YAML block off a note, read its properties and the wikilinks inside
//! its values.
//!
//! The YAML is parsed with `saphyr-parser`'s event API, which reports the source span of every
//! event. That is what lets a link inside a value point at the bytes it occupies: mapping keys,
//! comments, flow collections and block scalars are told apart by the parser, not by text
//! heuristics. A block that does not parse yields neither properties nor links.

use std::ops::Range;

use saphyr_parser::{Event, Parser, ScalarStyle, Span, SpannedEventReceiver};

use crate::model::{LinkOccurrence, PropertyValue};

/// A parsed frontmatter block.
pub(crate) struct Frontmatter {
    pub properties: Vec<(String, PropertyValue)>,
    /// Byte range of the whole block, delimiters included.
    pub span: Range<usize>,
    /// Wikilinks and embeds inside the values, in source order.
    pub links: Vec<LinkOccurrence>,
}

/// Split a note's frontmatter, when it has one.
///
/// A frontmatter block opens with a `---` line at the very start of the file, after an optional
/// UTF-8 BOM, and closes with a `---` or `...` line. An unterminated block is not frontmatter: it
/// stays in the body, as Obsidian treats it.
pub(crate) fn split(source: &str) -> Option<Frontmatter> {
    let (yaml, span, yaml_span) = locate(source)?;
    let (properties, links) = parse_yaml(source, yaml, yaml_span);
    Some(Frontmatter {
        properties,
        span,
        links,
    })
}

/// The YAML text, the span of the whole block, and the YAML text's own range in the source.
fn locate(source: &str) -> Option<(&str, Range<usize>, Range<usize>)> {
    // Editors on Windows may save a BOM. It belongs to the frontmatter span, so offsets stay
    // relative to the source the caller parsed.
    let (bom, source) = match source.strip_prefix('\u{feff}') {
        Some(rest) => (source.len() - rest.len(), rest),
        None => (0, source),
    };
    let rest = source.strip_prefix("---")?;
    let first_line_end = rest.find('\n')?;
    if !rest[..first_line_end].trim().is_empty() {
        return None;
    }
    let after_open = &rest[first_line_end + 1..];
    let content_start = bom + source.len() - after_open.len();
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            let content_end = content_start + offset;
            return Some((
                &after_open[..offset],
                0..content_end + line.len(),
                content_start..content_end,
            ));
        }
        offset += line.len();
    }
    None
}

fn parse_yaml(
    source: &str,
    yaml: &str,
    yaml_span: Range<usize>,
) -> (Vec<(String, PropertyValue)>, Vec<LinkOccurrence>) {
    let mut receiver = Receiver {
        source,
        yaml_start: yaml_span.start,
        byte_offsets: char_offsets(yaml),
        frames: Vec::new(),
        root: None,
        links: Vec::new(),
    };
    let mut parser = Parser::new_from_str(yaml);
    if parser.load(&mut receiver, false).is_err() {
        return (Vec::new(), Vec::new());
    }
    (properties(receiver.root.as_ref()), receiver.links)
}

/// Byte offset of every character index, plus the end, so parser markers map to source offsets.
fn char_offsets(text: &str) -> Vec<usize> {
    let mut offsets: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    offsets.push(text.len());
    offsets
}

/// The YAML value tree, built from parser events. It only exists to fill the property model and to
/// know which scalars are values; links are read straight from the events.
enum Yaml {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Sequence(Vec<Yaml>),
    Mapping(Vec<(Yaml, Yaml)>),
}

struct Receiver<'a> {
    source: &'a str,
    /// Offset of the YAML text in the note, so spans stay absolute.
    yaml_start: usize,
    byte_offsets: Vec<usize>,
    frames: Vec<Frame>,
    root: Option<Yaml>,
    links: Vec<LinkOccurrence>,
}

enum Frame {
    Sequence(Vec<Yaml>),
    Mapping {
        entries: Vec<(Yaml, Yaml)>,
        key: Option<Yaml>,
        expecting_key: bool,
    },
}

impl<'input> SpannedEventReceiver<'input> for Receiver<'_> {
    fn on_event(&mut self, event: Event<'input>, span: Span) {
        match event {
            Event::Scalar(value, style, _, _) => {
                let span = self.absolute(span);
                let resolved = resolve(&value, style);
                // Only scalars in value position are values: a mapping key never holds a link.
                if let (true, Yaml::String(text)) = (self.expecting_value(), &resolved) {
                    scalar_links(self.source, text, style, &span, &mut self.links);
                }
                self.attach(resolved);
            }
            Event::SequenceStart(..) => self.frames.push(Frame::Sequence(Vec::new())),
            Event::SequenceEnd => {
                if let Some(Frame::Sequence(items)) = self.frames.pop() {
                    self.attach(Yaml::Sequence(items));
                }
            }
            Event::MappingStart(..) => self.frames.push(Frame::Mapping {
                entries: Vec::new(),
                key: None,
                expecting_key: true,
            }),
            Event::MappingEnd => {
                if let Some(Frame::Mapping { entries, .. }) = self.frames.pop() {
                    self.attach(Yaml::Mapping(entries));
                }
            }
            // An alias cannot be resolved without the anchored node; it takes the empty value.
            Event::Alias(_) => self.attach(Yaml::Null),
            Event::Nothing
            | Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart(_)
            | Event::DocumentEnd => {}
        }
    }
}

impl Receiver<'_> {
    fn absolute(&self, span: Span) -> Range<usize> {
        self.yaml_start + self.byte(span.start.index())
            ..self.yaml_start + self.byte(span.end.index())
    }

    /// Parser markers count characters, so a note with non-ASCII text needs this lookup.
    fn byte(&self, char_index: usize) -> usize {
        self.byte_offsets
            .get(char_index)
            .copied()
            .unwrap_or_else(|| self.byte_offsets[self.byte_offsets.len() - 1])
    }

    fn expecting_value(&self) -> bool {
        match self.frames.last() {
            Some(Frame::Sequence(_)) => true,
            Some(Frame::Mapping { expecting_key, .. }) => !expecting_key,
            None => false,
        }
    }

    fn attach(&mut self, value: Yaml) {
        match self.frames.last_mut() {
            Some(Frame::Sequence(items)) => items.push(value),
            Some(Frame::Mapping {
                entries,
                key,
                expecting_key,
            }) => {
                if *expecting_key {
                    *key = Some(value);
                    *expecting_key = false;
                } else {
                    entries.push((key.take().unwrap_or(Yaml::Null), value));
                    *expecting_key = true;
                }
            }
            None => self.root = Some(value),
        }
    }
}

/// Read the storage type of a scalar the way the property panel expects it. Quoted scalars are
/// always text; plain scalars resolve to null, booleans and numbers first.
fn resolve(value: &str, style: ScalarStyle) -> Yaml {
    if style != ScalarStyle::Plain {
        return Yaml::String(value.to_string());
    }
    match value {
        "" | "~" | "null" | "Null" | "NULL" => Yaml::Null,
        "true" | "True" | "TRUE" => Yaml::Bool(true),
        "false" | "False" | "FALSE" => Yaml::Bool(false),
        _ => match number(value) {
            Some(number) => Yaml::Number(number),
            None => Yaml::String(value.to_string()),
        },
    }
}

fn number(value: &str) -> Option<f64> {
    if let Ok(integer) = value.parse::<i64>() {
        return Some(integer as f64);
    }
    // `f64` also accepts `inf` and `nan`; YAML spells those with a dot, so keep the numeric
    // characters only.
    let numeric = value.chars().all(|character| {
        character.is_ascii_digit() || matches!(character, '+' | '-' | '.' | 'e' | 'E')
    });
    if numeric {
        value.parse::<f64>().ok()
    } else {
        None
    }
}

/// Wikilinks in one scalar value.
///
/// Plain and single-line quoted scalars appear verbatim in the source, so their offsets map
/// exactly. Literal block scalars are scanned line by line. Where decoding changes the text
/// (folded blocks, escaped quotes, multi-line plain scalars), the scalar's whole source span is
/// used instead, which still points at the value the link came from.
fn scalar_links(
    source: &str,
    value: &str,
    style: ScalarStyle,
    span: &Range<usize>,
    links: &mut Vec<LinkOccurrence>,
) {
    match style {
        ScalarStyle::Plain => match trimmed(source, span) {
            Some((raw, base)) if raw == value => scan_text(value, base, links),
            _ => scan_whole(value, span, links),
        },
        ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => {
            let quote = if style == ScalarStyle::SingleQuoted {
                '\''
            } else {
                '"'
            };
            let unquoted = trimmed(source, span).and_then(|(raw, base)| {
                let inner = raw.strip_prefix(quote)?.strip_suffix(quote)?;
                Some((inner, base + quote.len_utf8()))
            });
            match unquoted {
                Some((inner, base)) if inner == value => scan_text(value, base, links),
                _ => scan_whole(value, span, links),
            }
        }
        ScalarStyle::Literal => scan_literal(source, span, links),
        ScalarStyle::Folded => scan_whole(value, span, links),
    }
}

/// The text a scalar event covers, without the whitespace its token span may include, and where
/// that text starts.
fn trimmed<'a>(source: &'a str, span: &Range<usize>) -> Option<(&'a str, usize)> {
    let raw = source.get(span.clone())?;
    let leading = raw.len() - raw.trim_start().len();
    Some((raw.trim(), span.start + leading))
}

/// A literal block keeps its content lines verbatim; only the style header line is not content.
fn scan_literal(source: &str, span: &Range<usize>, links: &mut Vec<LinkOccurrence>) {
    let Some(block) = source.get(span.clone()) else {
        return;
    };
    let mut offset = 0;
    for (index, line) in block.split_inclusive('\n').enumerate() {
        let line_start = span.start + offset;
        offset += line.len();
        if index == 0 {
            continue;
        }
        scan_text(line, line_start, links);
    }
}

fn scan_text(text: &str, base: usize, links: &mut Vec<LinkOccurrence>) {
    let mut index = 0;
    while let Some(found) = text[index..].find("[[") {
        let open = index + found;
        let Some(close) = text[open + 2..].find("]]") else {
            break;
        };
        let inner_end = open + 2 + close;
        let end = inner_end + 2;
        let embed = text[..open].ends_with('!');
        let start = if embed { open - 1 } else { open };
        push_link(
            &text[open + 2..inner_end],
            embed,
            base + start..base + end,
            links,
        );
        index = end;
    }
}

/// Scan a decoded scalar and point every link at the scalar's whole source span.
fn scan_whole(value: &str, span: &Range<usize>, links: &mut Vec<LinkOccurrence>) {
    let first = links.len();
    scan_text(value, 0, links);
    for link in &mut links[first..] {
        link.span = span.clone();
    }
}

fn push_link(inner: &str, embed: bool, span: Range<usize>, links: &mut Vec<LinkOccurrence>) {
    let (target, heading, alias) = crate::wikilink::split_inner(inner);
    if !target.is_empty() || heading.is_some() {
        links.push(LinkOccurrence {
            target,
            heading,
            alias,
            embed,
            span,
        });
    }
}

fn properties(root: Option<&Yaml>) -> Vec<(String, PropertyValue)> {
    let Some(Yaml::Mapping(entries)) = root else {
        return Vec::new();
    };
    entries
        .iter()
        .map(|(key, value)| (scalar_text(key), property_value(value)))
        .collect()
}

fn property_value(value: &Yaml) -> PropertyValue {
    match value {
        Yaml::Null => PropertyValue::Empty,
        Yaml::Bool(boolean) => PropertyValue::Bool(*boolean),
        Yaml::Number(number) => PropertyValue::Number(*number),
        Yaml::String(text) if is_iso_date(text) => PropertyValue::Date(text.clone()),
        Yaml::String(text) => PropertyValue::Text(text.clone()),
        Yaml::Sequence(items) => PropertyValue::List(items.iter().map(scalar_text).collect()),
        // The model has no nested property type; keep the structure readable instead of dropping
        // it, so the panel can show what the file holds.
        Yaml::Mapping(_) => PropertyValue::Text(flow(value)),
    }
}

fn scalar_text(value: &Yaml) -> String {
    match value {
        Yaml::Null => String::new(),
        Yaml::Bool(boolean) => boolean.to_string(),
        Yaml::Number(number) => crate::model::format_number(*number),
        Yaml::String(text) => text.clone(),
        Yaml::Sequence(_) | Yaml::Mapping(_) => flow(value),
    }
}

/// A one-line rendering of a nested value, for the property panel.
fn flow(value: &Yaml) -> String {
    match value {
        Yaml::Null => "null".to_string(),
        Yaml::Bool(boolean) => boolean.to_string(),
        Yaml::Number(number) => crate::model::format_number(*number),
        Yaml::String(text) => format!("{text:?}"),
        Yaml::Sequence(items) => {
            let items: Vec<String> = items.iter().map(flow).collect();
            format!("[{}]", items.join(", "))
        }
        Yaml::Mapping(entries) => {
            let entries: Vec<String> = entries
                .iter()
                .map(|(key, value)| format!("{}: {}", scalar_text(key), flow(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
    }
}

/// `YYYY-MM-DD`. A timestamp with a time part stays text, since the panel edits dates.
fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
}
