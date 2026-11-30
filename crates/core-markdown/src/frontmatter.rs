//! Frontmatter: split a leading YAML block off a note, read its properties and the wikilinks inside
//! its values.
//!
//! The YAML is parsed with `saphyr-parser`'s event API, which reports the source span of every
//! event. That is what lets a link inside a value point at the bytes it occupies: mapping keys,
//! comments, flow collections and block scalars are told apart by the parser, not by text
//! heuristics. A block that does not parse yields neither properties nor links.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use saphyr_parser::{Event, Parser, ScalarStyle, Span, SpannedEventReceiver, Tag};

use crate::model::{LinkOccurrence, PropertyValue};

/// A parsed frontmatter block.
pub(crate) struct Frontmatter {
    pub properties: Vec<(String, PropertyValue)>,
    /// Whether the block defines an anchor or uses an alias. An edit to an entry that defines
    /// one is refused, since it could change what an alias elsewhere resolves to.
    pub anchored: bool,
    /// Byte range of the whole block, delimiters included.
    pub span: Range<usize>,
    /// Wikilinks and embeds inside the values, in source order.
    pub links: Vec<LinkOccurrence>,
    /// Whether the YAML parsed and is a mapping (or empty). Only then may properties be rewritten.
    pub valid: bool,
}

/// Split a note's frontmatter, when it has one.
///
/// A frontmatter block opens with a `---` line at the very start of the file, after an optional
/// UTF-8 BOM, and closes with a `---` or `...` line. An unterminated block is not frontmatter: it
/// stays in the body, as Obsidian treats it.
pub(crate) fn split(source: &str) -> Option<Frontmatter> {
    let (yaml, span, yaml_span) = locate(source)?;
    let (properties, anchored, links, valid) = parse_yaml(source, yaml, yaml_span);
    Some(Frontmatter {
        properties,
        anchored,
        span,
        links,
        valid,
    })
}

/// The YAML text, the span of the whole block, and the YAML text's own range in the source.
pub(crate) fn locate(source: &str) -> Option<(&str, Range<usize>, Range<usize>)> {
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

type Parsed = (
    Vec<(String, PropertyValue)>,
    bool,
    Vec<LinkOccurrence>,
    bool,
);

fn parse_yaml(source: &str, yaml: &str, yaml_span: Range<usize>) -> Parsed {
    let mut receiver = Receiver {
        source,
        yaml_start: yaml_span.start,
        byte_offsets: char_offsets(yaml),
        frames: Vec::new(),
        anchors: HashMap::new(),
        root: None,
        links: Vec::new(),
        nodes: 0,
        bytes: 0,
        byte_budget: yaml.len().saturating_mul(8).max(MIN_BYTE_BUDGET),
        overflow: false,
        anchored: false,
    };
    let mut parser = Parser::new_from_str(yaml);
    if parser.load(&mut receiver, false).is_err() || receiver.overflow {
        return (Vec::new(), false, Vec::new(), false);
    }
    let valid = matches!(receiver.root, None | Some(Yaml::Null | Yaml::Mapping(_)));
    (
        properties(receiver.root.as_ref()),
        receiver.anchored,
        receiver.links,
        valid,
    )
}

/// Byte offset of every character index, plus the end, so parser markers map to source offsets.
fn char_offsets(text: &str) -> Vec<usize> {
    let mut offsets: Vec<usize> = text.char_indices().map(|(index, _)| index).collect();
    offsets.push(text.len());
    offsets
}

/// The YAML value tree, built from parser events. It exists to fill the property model and to
/// resolve aliases; links come from the raw source spans.
#[derive(Clone)]
pub(crate) enum Yaml {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Sequence(Vec<Yaml>),
    Mapping(Vec<(Yaml, Yaml)>),
}

/// Aliases expand into copies of their anchored value, so a small YAML document can describe an
/// enormous tree or repeat a large string. Two budgets bound what a block materializes: nodes and
/// text bytes. A document over either budget is treated as invalid YAML, as `serde_yaml_ng`
/// rejected such input.
const NODE_BUDGET: usize = 10_000;

/// Text may grow to eight times the block, with this floor so small notes can still carry a
/// reasonable value.
const MIN_BYTE_BUDGET: usize = 1024 * 1024;

struct Receiver<'a> {
    source: &'a str,
    /// Offset of the YAML text in the note, so spans stay absolute.
    yaml_start: usize,
    byte_offsets: Vec<usize>,
    frames: Vec<Frame>,
    /// Completed nodes by anchor id, so `*alias` can repeat a value.
    anchors: HashMap<usize, Yaml>,
    root: Option<Yaml>,
    links: Vec<LinkOccurrence>,
    /// Nodes built so far, alias copies included.
    nodes: usize,
    /// Text bytes materialized so far, alias copies included.
    bytes: usize,
    /// Ceiling for [`Receiver::bytes`], derived from the block size.
    byte_budget: usize,
    /// Set when the document asked for more nodes or bytes than the budgets allow.
    overflow: bool,
    anchored: bool,
}

enum Frame {
    Sequence {
        items: Vec<Yaml>,
        anchor: usize,
        /// The collection is part of a mapping key, so nothing inside it is a value.
        in_key: bool,
    },
    Mapping {
        entries: Vec<(Yaml, Yaml)>,
        key: Option<Yaml>,
        expecting_key: bool,
        anchor: usize,
        in_key: bool,
    },
}

impl<'input> SpannedEventReceiver<'input> for Receiver<'_> {
    fn on_event(&mut self, event: Event<'input>, span: Span) {
        if self.overflow {
            return;
        }
        self.anchored |= match &event {
            Event::Scalar(_, _, anchor, _)
            | Event::SequenceStart(anchor, _)
            | Event::MappingStart(anchor, _) => *anchor != 0,
            Event::Alias(_) => true,
            _ => false,
        };
        match event {
            Event::Scalar(value, style, anchor, tag) => {
                let span = self.absolute(span);
                let resolved = resolve(&value, style, tag.as_deref());
                if !self.next_node_is_key() && matches!(resolved, Yaml::String(_)) {
                    scan_scalar(self.source, style, &span, &mut self.links);
                }
                let bytes = match &resolved {
                    Yaml::String(text) => text.len(),
                    _ => 0,
                };
                if !self.charge(1, bytes) {
                    return;
                }
                if anchor != 0 && !self.define_anchor(anchor, &resolved) {
                    return;
                }
                self.attach(resolved);
            }
            Event::SequenceStart(anchor, _) => {
                let in_key = self.next_node_is_key();
                self.frames.push(Frame::Sequence {
                    items: Vec::new(),
                    anchor,
                    in_key,
                });
            }
            Event::SequenceEnd => {
                if let Some(Frame::Sequence { items, anchor, .. }) = self.frames.pop() {
                    let value = Yaml::Sequence(items);
                    if !self.charge(1, 0) {
                        return;
                    }
                    if anchor != 0 && !self.define_anchor(anchor, &value) {
                        return;
                    }
                    self.attach(value);
                }
            }
            Event::MappingStart(anchor, _) => {
                let in_key = self.next_node_is_key();
                self.frames.push(Frame::Mapping {
                    entries: Vec::new(),
                    key: None,
                    expecting_key: true,
                    anchor,
                    in_key,
                });
            }
            Event::MappingEnd => {
                if let Some(Frame::Mapping {
                    entries, anchor, ..
                }) = self.frames.pop()
                {
                    let value = Yaml::Mapping(entries);
                    if !self.charge(1, 0) {
                        return;
                    }
                    if anchor != 0 && !self.define_anchor(anchor, &value) {
                        return;
                    }
                    self.attach(value);
                }
            }
            // YAML only allows backward references, so the anchored node is already known. Charge
            // the copy, nodes and text bytes, before making it: this is what stops `*a` chains and
            // large aliased strings from multiplying what the block materializes.
            Event::Alias(anchor) => {
                let (nodes, bytes) = self.anchors.get(&anchor).map_or((1, 0), measure);
                if !self.charge(nodes, bytes) {
                    return;
                }
                let value = self.anchors.get(&anchor).cloned().unwrap_or(Yaml::Null);
                self.attach(value);
            }
            Event::Nothing
            | Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart(_)
            | Event::DocumentEnd => {}
        }
    }
}

impl Receiver<'_> {
    /// Keep an anchored value for later `*alias` references. The retained copy is charged like any
    /// other materialized value, so anchors cannot multiply memory outside the budgets.
    fn define_anchor(&mut self, anchor: usize, value: &Yaml) -> bool {
        let (nodes, bytes) = measure(value);
        if !self.charge(nodes, bytes) {
            return false;
        }
        self.anchors.insert(anchor, value.clone());
        true
    }

    /// Account for `nodes` more nodes and `bytes` more text. Returns `false` once the document is
    /// over budget, which makes the whole block invalid.
    fn charge(&mut self, nodes: usize, bytes: usize) -> bool {
        self.nodes = self.nodes.saturating_add(nodes);
        self.bytes = self.bytes.saturating_add(bytes);
        if self.nodes > NODE_BUDGET || self.bytes > self.byte_budget {
            self.overflow = true;
        }
        !self.overflow
    }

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

    /// Whether the next node is a mapping key, including when it sits inside a collection that is
    /// itself a key (`? [a, {b: c}]`).
    fn next_node_is_key(&self) -> bool {
        match self.frames.last() {
            Some(Frame::Sequence { in_key, .. }) => *in_key,
            Some(Frame::Mapping {
                expecting_key,
                in_key,
                ..
            }) => *in_key || *expecting_key,
            None => false,
        }
    }

    fn attach(&mut self, value: Yaml) {
        match self.frames.last_mut() {
            Some(Frame::Sequence { items, .. }) => items.push(value),
            Some(Frame::Mapping {
                entries,
                key,
                expecting_key,
                ..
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

/// Nodes and text bytes in a subtree, measured without recursion so a deep tree cannot overflow
/// the stack.
fn measure(value: &Yaml) -> (usize, usize) {
    let mut nodes = 0;
    let mut bytes = 0;
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        nodes += 1;
        match value {
            Yaml::String(text) => bytes += text.len(),
            Yaml::Sequence(items) => pending.extend(items.iter()),
            Yaml::Mapping(entries) => {
                for (key, value) in entries {
                    pending.push(key);
                    pending.push(value);
                }
            }
            Yaml::Null | Yaml::Bool(_) | Yaml::Number(_) => {}
        }
    }
    (nodes, bytes)
}

/// Resolve a scalar the way `serde_yaml_ng` did, so notes keep the property types they had: an
/// explicit core-schema tag wins, then plain scalars resolve null, booleans, integers and floats,
/// and everything else is text. Integers accept the `0x`/`0o`/`0b` prefixes and a decimal with
/// leading zeros stays text (`0012`), as before.
pub(crate) fn resolve(value: &str, style: ScalarStyle, tag: Option<&Tag>) -> Yaml {
    if let Some(suffix) = tag
        .filter(|tag| tag.is_yaml_core_schema())
        .map(|tag| tag.suffix.as_str())
    {
        match suffix {
            "null" => return Yaml::Null,
            "bool" => {
                return parse_bool(value)
                    .map_or_else(|| Yaml::String(value.to_string()), Yaml::Bool);
            }
            "int" => {
                return parse_int(value).map_or_else(
                    || Yaml::String(value.to_string()),
                    |integer| Yaml::Number(integer as f64),
                );
            }
            "float" => {
                return parse_float(value)
                    .map_or_else(|| Yaml::String(value.to_string()), Yaml::Number);
            }
            "str" => return Yaml::String(value.to_string()),
            _ => {}
        }
    }
    if style != ScalarStyle::Plain {
        return Yaml::String(value.to_string());
    }
    if value.is_empty() || parse_null(value) {
        return Yaml::Null;
    }
    if let Some(boolean) = parse_bool(value) {
        return Yaml::Bool(boolean);
    }
    if let Some(integer) = parse_int(value) {
        return Yaml::Number(integer as f64);
    }
    if !digits_but_not_number(value)
        && let Some(float) = parse_float(value)
    {
        return Yaml::Number(float);
    }
    Yaml::String(value.to_string())
}

fn parse_null(value: &str) -> bool {
    matches!(value, "" | "null" | "Null" | "NULL" | "~")
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

/// Leading zeros followed by digits stay text, as they did before: `0012` is not an integer.
fn digits_but_not_number(value: &str) -> bool {
    let value = value.strip_prefix(['-', '+']).unwrap_or(value);
    value.len() > 1
        && value.starts_with('0')
        && value[1..].bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_int(value: &str) -> Option<i64> {
    let unsigned = value.strip_prefix('+').unwrap_or(value);
    let (negative, digits) = match unsigned.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, unsigned),
    };
    let (radix, digits) = if let Some(digits) = digits.strip_prefix("0x") {
        (16, digits)
    } else if let Some(digits) = digits.strip_prefix("0o") {
        (8, digits)
    } else if let Some(digits) = digits.strip_prefix("0b") {
        (2, digits)
    } else {
        (10, digits)
    };
    if digits.starts_with(['+', '-']) {
        return None;
    }
    if radix == 10 && digits_but_not_number(digits) {
        return None;
    }
    let parsed = i64::from_str_radix(digits, radix).ok()?;
    Some(if negative { -parsed } else { parsed })
}

fn parse_float(value: &str) -> Option<f64> {
    let unsigned = match value.strip_prefix('+') {
        Some(unsigned) if unsigned.starts_with(['+', '-']) => return None,
        Some(unsigned) => unsigned,
        None => value,
    };
    match unsigned {
        ".inf" | ".Inf" | ".INF" => Some(f64::INFINITY),
        _ => match value {
            "-.inf" | "-.Inf" | "-.INF" => Some(f64::NEG_INFINITY),
            ".nan" | ".NaN" | ".NAN" => Some(f64::NAN),
            _ => {
                let float = unsigned.parse::<f64>().ok()?;
                float.is_finite().then_some(float)
            }
        },
    }
}

/// Maps saphyr's scalar style to the public style a rewriter can inspect.
fn public_style(style: ScalarStyle) -> crate::ScalarStyle {
    match style {
        ScalarStyle::Plain => crate::ScalarStyle::Plain,
        ScalarStyle::SingleQuoted => crate::ScalarStyle::SingleQuoted,
        ScalarStyle::DoubleQuoted => crate::ScalarStyle::DoubleQuoted,
        ScalarStyle::Literal => crate::ScalarStyle::Literal,
        ScalarStyle::Folded => crate::ScalarStyle::Folded,
    }
}

/// Wikilinks in the source text of a string scalar.
///
/// A wikilink needs no YAML escaping, so the raw source is the authority: quotes, tags and anchors
/// around the value do not matter, and a block style only puts its header on the first line (a
/// comment there is not content). YAML comments after a scalar stay outside the scalar's span. A
/// link cannot span a line break, so matches that cross one are ignored.
fn scan_scalar(
    source: &str,
    style: ScalarStyle,
    span: &Range<usize>,
    links: &mut Vec<LinkOccurrence>,
) {
    let Some(raw) = source.get(span.clone()) else {
        return;
    };
    match style {
        ScalarStyle::Plain => scan_text(raw, span.start, style, links),
        ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => {
            let quote = if style == ScalarStyle::SingleQuoted {
                '\''
            } else {
                '"'
            };
            if let Some(content) = quoted_content(raw, quote) {
                scan_text(
                    &raw[content.clone()],
                    span.start + content.start,
                    style,
                    links,
                );
            }
        }
        ScalarStyle::Literal | ScalarStyle::Folded => {
            if let Some(newline) = raw.find('\n') {
                let content = newline + 1;
                scan_text(&raw[content..], span.start + content, style, links);
            }
        }
    }
}

/// The content between the quotes of a quoted scalar, relative to the scalar's source text. The
/// span the parser reports also covers a tag or anchor before the opening quote and any comment
/// after the closing quote, so the quotes are matched here instead of trusting the span.
fn quoted_content(text: &str, quote: char) -> Option<Range<usize>> {
    let open = text.find(quote)?;
    let mut characters = text[open + 1..].char_indices();
    let mut escaped = false;
    while let Some((offset, character)) = characters.next() {
        let position = open + 1 + offset;
        if quote == '"' {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Some(open + 1..position);
            }
        } else if character == '\'' {
            // A doubled quote is the single-quote escape; otherwise this closes the scalar.
            if matches!(characters.clone().next(), Some((_, '\''))) {
                characters.next();
            } else {
                return Some(open + 1..position);
            }
        }
    }
    None
}

fn scan_text(text: &str, base: usize, style: ScalarStyle, links: &mut Vec<LinkOccurrence>) {
    let mut index = 0;
    while let Some(found) = text[index..].find("[[") {
        let open = index + found;
        let Some(close) = text[open + 2..].find("]]") else {
            break;
        };
        let inner_end = open + 2 + close;
        let end = inner_end + 2;
        if text[open..end].contains(['\n', '\r']) {
            index = open + 2;
            continue;
        }
        let embed = text[..open].ends_with('!');
        let start = if embed { open - 1 } else { open };
        // The span is the raw construct; the link text is the decoded one, so `''` and `\u0027`
        // in a quoted scalar reach the index as the characters they stand for.
        let inner = decoded(&text[open + 2..inner_end], style);
        push_link(
            &inner,
            embed,
            base + start..base + end,
            Some(public_style(style)),
            links,
        );
        index = end;
    }
}

/// Decode a quoted scalar's escape sequences inside a link. A wikilink's span stays raw, but its
/// target, heading and alias are what the author saw.
fn decoded(text: &str, style: ScalarStyle) -> Cow<'_, str> {
    match style {
        ScalarStyle::SingleQuoted if text.contains("''") => Cow::Owned(text.replace("''", "'")),
        ScalarStyle::DoubleQuoted if text.contains('\\') => Cow::Owned(decode_double_quoted(text)),
        _ => Cow::Borrowed(text),
    }
}

/// YAML's double-quoted escapes. The parser has already validated them, so an unknown sequence is
/// kept as written rather than failing here.
pub(crate) fn decode_double_quoted(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            decoded.push(character);
            continue;
        }
        let Some(escape) = characters.next() else {
            decoded.push('\\');
            break;
        };
        match escape {
            '0' => decoded.push('\0'),
            'a' => decoded.push('\u{7}'),
            'b' => decoded.push('\u{8}'),
            't' => decoded.push('\t'),
            'n' => decoded.push('\n'),
            'v' => decoded.push('\u{b}'),
            'f' => decoded.push('\u{c}'),
            'r' => decoded.push('\r'),
            'e' => decoded.push('\u{1b}'),
            ' ' => decoded.push(' '),
            '"' => decoded.push('"'),
            '/' => decoded.push('/'),
            '\\' => decoded.push('\\'),
            'N' => decoded.push('\u{85}'),
            '_' => decoded.push('\u{a0}'),
            'L' => decoded.push('\u{2028}'),
            'P' => decoded.push('\u{2029}'),
            'x' => decoded.push(hex_escape(&mut characters, 2)),
            'u' => decoded.push(hex_escape(&mut characters, 4)),
            'U' => decoded.push(hex_escape(&mut characters, 8)),
            other => {
                decoded.push('\\');
                decoded.push(other);
            }
        }
    }
    decoded
}

fn hex_escape(characters: &mut impl Iterator<Item = char>, digits: usize) -> char {
    let mut value = 0;
    for _ in 0..digits {
        let Some(digit) = characters.next().and_then(|digit| digit.to_digit(16)) else {
            return char::REPLACEMENT_CHARACTER;
        };
        value = value * 16 + digit;
    }
    char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER)
}

fn push_link(
    inner: &str,
    embed: bool,
    span: Range<usize>,
    style: Option<crate::ScalarStyle>,
    links: &mut Vec<LinkOccurrence>,
) {
    let (target, heading, alias) = crate::wikilink::split_inner(inner);
    if !target.is_empty() || heading.is_some() {
        links.push(LinkOccurrence {
            target,
            heading,
            alias,
            embed,
            span,
            style,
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
pub(crate) fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
}
