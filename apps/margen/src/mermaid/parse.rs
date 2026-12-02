//! Parses the Mermaid subset the reading view draws.
//!
//! The parser is line-oriented and tolerant of directives real notes carry (`classDef`, `style`,
//! `click`, `autonumber`, ...): it skips what it cannot draw instead of failing the block.
//! Structural damage (an unclosed shape, an edge with no target, an unsupported diagram type)
//! is reported with the 1-based line inside the block, so the reader can find it.

use std::collections::HashMap;
use std::fmt;

/// A parsed Mermaid block.
#[derive(Clone, Debug, PartialEq)]
pub enum Diagram {
    Flow(Graph),
    Sequence(Sequence),
    Pie(Pie),
}

impl Diagram {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Flow(graph) => graph.kind,
            Self::Sequence(_) => Kind::Sequence,
            Self::Pie(_) => Kind::Pie,
        }
    }
}

/// The diagram types this renderer draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flowchart,
    State,
    Class,
    Sequence,
    Pie,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flowchart => "Flowchart",
            Self::State => "State diagram",
            Self::Class => "Class diagram",
            Self::Sequence => "Sequence diagram",
            Self::Pie => "Pie chart",
        }
    }
}

/// A parse or layout failure, with the line inside the block when the parser knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: Option<usize>,
    pub message: String,
}

impl Error {
    pub fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line: Some(line),
            message: message.into(),
        }
    }

    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            line: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    TopDown,
    BottomUp,
    LeftRight,
    RightLeft,
}

impl Direction {
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_uppercase().as_str() {
            "TD" | "TB" => Some(Self::TopDown),
            "BT" => Some(Self::BottomUp),
            "LR" => Some(Self::LeftRight),
            "RL" => Some(Self::RightLeft),
            _ => None,
        }
    }

    /// Whether layers run down the page.
    pub fn vertical(self) -> bool {
        matches!(self, Self::TopDown | Self::BottomUp)
    }

    /// Whether the layer order is mirrored.
    pub fn reversed(self) -> bool {
        matches!(self, Self::BottomUp | Self::RightLeft)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeShape {
    Rect,
    Rounded,
    Stadium,
    Diamond,
    Circle,
    Subroutine,
    Database,
    /// The filled `[*]` start marker of a state diagram.
    Start,
    /// The ringed `[*]` end marker of a state diagram.
    End,
    /// A class box: a title rule and member rows.
    Class,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    /// The wrapped text; embedded newlines separate label lines.
    pub label: String,
    pub shape: NodeShape,
    /// Class attributes and methods, one per line.
    pub rows: Vec<String>,
    /// The innermost subgraph that declared the node.
    pub cluster: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    None,
    /// A filled triangle: a directed flowchart edge or a class association.
    Arrow,
    /// A V-shaped line end, as an asynchronous sequence message.
    OpenArrow,
    /// A hollow triangle: class inheritance.
    Triangle,
    /// A hollow diamond: class aggregation.
    Diamond,
    /// A filled diamond: class composition.
    FilledDiamond,
    /// A small cross, as a lost sequence message.
    Cross,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub start: Marker,
    pub end: Marker,
    pub dashed: bool,
    pub thick: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cluster {
    pub id: String,
    pub title: String,
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub kind: Kind,
    pub direction: Direction,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub clusters: Vec<Cluster>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub actor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotePosition {
    Left,
    Right,
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageStyle {
    pub dashed: bool,
    pub cross: bool,
    /// A V-shaped end instead of a filled one: an asynchronous message.
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Message {
        from: usize,
        to: usize,
        label: String,
        style: MessageStyle,
    },
    Note {
        over: Vec<usize>,
        position: NotePosition,
        text: String,
    },
    FrameStart {
        kind: String,
        label: String,
    },
    FrameElse {
        label: String,
    },
    FrameEnd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sequence {
    pub title: Option<String>,
    pub participants: Vec<Participant>,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PieSlice {
    pub label: String,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pie {
    pub title: Option<String>,
    pub show_data: bool,
    pub slices: Vec<PieSlice>,
}

/// A block larger than this is not worth laying out on the reading path; the source stays.
const MAX_NODES: usize = 220;
const MAX_EDGES: usize = 400;
const MAX_LABEL_CHARS: usize = 320;

pub fn parse(source: &str) -> Result<Diagram, Error> {
    let lines: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| !ignorable(line))
        .collect();
    let Some(&(line, header)) = lines.first() else {
        return Err(Error::at(1, "the block is empty"));
    };
    let rest = &lines[1..];
    let keyword = header.split_whitespace().next().unwrap_or("");
    match keyword {
        "flowchart" | "graph" => Ok(Diagram::Flow(flowchart(line, header, rest)?)),
        "sequenceDiagram" => Ok(Diagram::Sequence(sequence(rest)?)),
        "stateDiagram" | "stateDiagram-v2" => Ok(Diagram::Flow(state_diagram(rest)?)),
        "classDiagram" | "classDiagram-v2" => Ok(Diagram::Flow(class_diagram(rest)?)),
        "pie" => Ok(Diagram::Pie(pie(header, rest)?)),
        _ => Err(Error::at(
            line,
            format!("unsupported diagram type \"{keyword}\""),
        )),
    }
}

/// Blank lines, comments and the `%%{init: ...}%%` directives carry no shapes.
fn ignorable(line: &str) -> bool {
    line.is_empty() || line.starts_with("%%")
}

fn budget_nodes(count: usize, line: usize) -> Result<(), Error> {
    if count > MAX_NODES {
        return Err(Error::at(
            line,
            format!("the diagram has more than {MAX_NODES} nodes"),
        ));
    }
    Ok(())
}

fn budget_edges(count: usize, line: usize) -> Result<(), Error> {
    if count > MAX_EDGES {
        return Err(Error::at(
            line,
            format!("the diagram has more than {MAX_EDGES} edges"),
        ));
    }
    Ok(())
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// A node label with quotes, markup and HTML line breaks reduced to plain text.
fn clean_label(raw: &str) -> String {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(raw);
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(offset) = rest[start..].find('>') else {
            text.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let tag = rest[start + 1..start + offset].trim();
        if tag.trim_end_matches('/').trim().eq_ignore_ascii_case("br") {
            text.push('\n');
        }
        rest = &rest[start + offset + 1..];
    }
    text.push_str(rest);
    let lines: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    truncate(&lines.join("\n"), MAX_LABEL_CHARS)
}

// ---------------------------------------------------------------------------------------------
// Flowchart, state and class diagrams: one graph type.

struct GraphBuilder {
    graph: Graph,
    index: HashMap<String, usize>,
}

impl GraphBuilder {
    fn new(kind: Kind, direction: Direction) -> Self {
        Self {
            graph: Graph {
                kind,
                direction,
                nodes: Vec::new(),
                edges: Vec::new(),
                clusters: Vec::new(),
            },
            index: HashMap::new(),
        }
    }

    fn node(&mut self, id: &str, line: usize) -> Result<usize, Error> {
        let id = id.trim();
        if id.is_empty() {
            return Err(Error::at(line, "expected a node name"));
        }
        if let Some(&index) = self.index.get(id) {
            return Ok(index);
        }
        budget_nodes(self.graph.nodes.len() + 1, line)?;
        let index = self.graph.nodes.len();
        self.graph.nodes.push(Node {
            id: id.to_owned(),
            label: truncate(id, MAX_LABEL_CHARS),
            shape: NodeShape::Rect,
            rows: Vec::new(),
            cluster: None,
        });
        self.index.insert(id.to_owned(), index);
        Ok(index)
    }

    fn declare(
        &mut self,
        id: &str,
        declaration: Option<Declaration>,
        cluster: Option<usize>,
        line: usize,
    ) -> Result<usize, Error> {
        let index = self.node(id, line)?;
        let node = &mut self.graph.nodes[index];
        if node.cluster.is_none() {
            node.cluster = cluster;
        }
        if let Some(declaration) = declaration {
            node.shape = declaration.shape;
            if !declaration.label.is_empty() {
                node.label = declaration.label;
            }
        }
        Ok(index)
    }

    fn cluster(&mut self, id: &str, title: &str, parent: Option<usize>) -> usize {
        if let Some(existing) = self
            .graph
            .clusters
            .iter()
            .position(|cluster| cluster.parent == parent && cluster.id == id)
        {
            return existing;
        }
        let index = self.graph.clusters.len();
        self.graph.clusters.push(Cluster {
            id: id.to_owned(),
            title: truncate(title, MAX_LABEL_CHARS),
            parent,
        });
        index
    }

    fn edge(&mut self, from: usize, to: usize, link: Link, line: usize) -> Result<(), Error> {
        budget_edges(self.graph.edges.len() + 1, line)?;
        self.graph.edges.push(Edge {
            from,
            to,
            label: link.label,
            start: link.start,
            end: link.end,
            dashed: link.dashed,
            thick: link.thick,
        });
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Declaration {
    shape: NodeShape,
    label: String,
}

fn flowchart(line: usize, header: &str, lines: &[(usize, &str)]) -> Result<Graph, Error> {
    let direction = header_direction(line, header)?;
    let mut builder = GraphBuilder::new(Kind::Flowchart, direction);
    let mut stack: Vec<usize> = Vec::new();
    for &(number, text) in lines {
        if keyword(text, "subgraph") {
            let rest = text["subgraph".len()..].trim();
            let (id, title) = subgraph_name(rest);
            let parent = stack.last().copied();
            let cluster = builder.cluster(&id, &title, parent);
            stack.push(cluster);
            continue;
        }
        if text == "end" {
            stack.pop();
            continue;
        }
        if skipped_statement(text) {
            continue;
        }
        statement(&mut builder, number, text, stack.last().copied())?;
    }
    Ok(builder.graph)
}

fn header_direction(line: usize, header: &str) -> Result<Direction, Error> {
    let mut words = header.split_whitespace();
    let _keyword = words.next();
    match words.next() {
        Some(word) => Direction::parse(word)
            .ok_or_else(|| Error::at(line, format!("unknown direction \"{word}\""))),
        None => Ok(Direction::TopDown),
    }
}

fn subgraph_name(rest: &str) -> (String, String) {
    let rest = rest.trim();
    if let Some(open) = rest.find('[') {
        let id = rest[..open].trim().trim_matches('"');
        let title = rest[open + 1..]
            .trim_end_matches(']')
            .trim()
            .trim_matches('"');
        let title = clean_label(title);
        let id = if id.is_empty() {
            title.clone()
        } else {
            id.to_owned()
        };
        return (id, title);
    }
    let id = rest.trim_matches('"').trim();
    (id.to_owned(), clean_label(id))
}

/// Directives that only colour or annotate shapes the renderer draws its own way.
fn skipped_statement(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "classDef ",
        "class ",
        "style ",
        "linkStyle ",
        "click ",
        "accTitle",
        "accDescr",
        "direction ",
    ];
    PREFIXES.iter().any(|prefix| text.starts_with(prefix))
}

fn keyword(text: &str, word: &str) -> bool {
    text.strip_prefix(word)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

fn has_keyword(text: &str, word: &str) -> bool {
    text.get(..word.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(word))
        && text
            .get(word.len()..)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// One statement: a node declaration, or a chain of nodes joined by edges.
fn statement(
    builder: &mut GraphBuilder,
    line: usize,
    text: &str,
    cluster: Option<usize>,
) -> Result<(), Error> {
    let mut cursor = Cursor::new(text);
    let mut token = parse_node(&mut cursor, line)?;
    let mut from = builder.declare(&token.id, token.declaration.take(), cluster, line)?;
    loop {
        cursor.skip_space();
        if cursor.done() {
            return Ok(());
        }
        if cursor.peek() == Some(';') {
            cursor.bump(1);
            continue;
        }
        let link = parse_link(&mut cursor, line)?;
        cursor.skip_space();
        token = parse_node(&mut cursor, line)?;
        let to = builder.declare(&token.id, token.declaration, cluster, line)?;
        builder.edge(from, to, link, line)?;
        from = to;
    }
}

struct NodeToken {
    id: String,
    declaration: Option<Declaration>,
}

fn parse_node(cursor: &mut Cursor<'_>, line: usize) -> Result<NodeToken, Error> {
    cursor.skip_space();
    let id = cursor.take_id();
    if id.is_empty() {
        return Err(Error::at(
            line,
            format!(
                "expected a node where \"{}\" starts",
                excerpt(cursor.rest())
            ),
        ));
    }
    // `A:::class` and `A@{ shape: rect }` suffixes name classes and shapes we do not draw.
    if cursor.starts_with(":::") {
        cursor.bump(3);
        cursor.take_while(|c| c.is_alphanumeric() || c == '_' || c == '-');
    }
    if cursor.starts_with("@{") {
        cursor.take_until('}');
    }
    let declaration = match cursor.peek() {
        Some('[') | Some('(') | Some('{') | Some('>') => Some(cursor.take_shape(line)?),
        _ => None,
    };
    Ok(NodeToken {
        id: id.to_owned(),
        declaration,
    })
}

fn excerpt(text: &str) -> String {
    text.chars().take(24).collect()
}

impl Cursor<'_> {
    fn take_shape(&mut self, line: usize) -> Result<Declaration, Error> {
        let rest = self.rest();
        let (open, close, shape) = if rest.starts_with("[[") {
            ("[[", "]]", NodeShape::Subroutine)
        } else if rest.starts_with("[(") {
            ("[(", ")]", NodeShape::Database)
        } else if rest.starts_with("((") {
            ("((", "))", NodeShape::Circle)
        } else if rest.starts_with("([") {
            ("([", "])", NodeShape::Stadium)
        } else if rest.starts_with('[') {
            ("[", "]", NodeShape::Rect)
        } else if rest.starts_with('(') {
            ("(", ")", NodeShape::Rounded)
        } else if rest.starts_with("{{") {
            ("{{", "}}", NodeShape::Diamond)
        } else if rest.starts_with('{') {
            ("{", "}", NodeShape::Diamond)
        } else if rest.starts_with('>') {
            (">", "]", NodeShape::Rect)
        } else {
            return Err(Error::at(line, "expected a node shape"));
        };
        let start = open.len();
        let body = self.rest();
        let Some(end) = body[start..].find(close) else {
            return Err(Error::at(
                line,
                format!("the label opened with \"{open}\" never closes with \"{close}\""),
            ));
        };
        let label = clean_label(&body[start..start + end]);
        self.bump(start + end + close.len());
        Ok(Declaration { shape, label })
    }
}

#[derive(Clone, Debug)]
struct Link {
    label: Option<String>,
    start: Marker,
    end: Marker,
    dashed: bool,
    thick: bool,
}

fn parse_link(cursor: &mut Cursor<'_>, line: usize) -> Result<Link, Error> {
    let rest = cursor.rest();
    let mut i = 0;
    let mut start = Marker::None;
    if rest.starts_with('<') {
        start = Marker::Arrow;
        i += 1;
    } else if rest.starts_with("o-") || rest.starts_with("o.") {
        start = Marker::Diamond;
        i += 1;
    } else if rest.starts_with("x-") || rest.starts_with("x.") {
        start = Marker::Cross;
        i += 1;
    }
    let run_start = i;
    while rest[i..]
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '-' | '.' | '='))
    {
        i += 1;
    }
    let run = &rest[run_start..i];
    if run.len() < 2 {
        return Err(Error::at(
            line,
            format!("expected an edge where \"{}\" starts", excerpt(rest)),
        ));
    }
    let dashed = run.contains('.');
    let thick = run.contains('=');
    let mut label = None;
    let mut scan = i;
    while rest[scan..].starts_with(' ') {
        scan += 1;
    }
    let (end, after) = if rest[scan..].starts_with('|') {
        // A pipe label follows the first run: `A -->|yes| B`.
        let body = &rest[scan + 1..];
        let Some(close) = body.find('|') else {
            return Err(Error::at(line, "the edge label is missing its closing |"));
        };
        label = Some(clean_label(&body[..close]));
        let head = scan + 1 + close + 1;
        let tail = rest[head..].trim_start();
        let at = rest.len() - tail.len();
        let (marker, consumed) = end_marker(tail);
        (marker, at + consumed)
    } else {
        let (marker, consumed) = end_marker(&rest[i..]);
        if consumed > 0 {
            // The label may follow the arrow instead of preceding it: `A -->|yes| B`.
            let mut at = i + consumed;
            let tail = rest[at..].trim_start();
            at = rest.len() - tail.len();
            if let Some(body) = tail.strip_prefix('|') {
                let Some(close) = body.find('|') else {
                    return Err(Error::at(line, "the edge label is missing its closing |"));
                };
                label = Some(clean_label(&body[..close]));
                at += 1 + close + 1;
            }
            (marker, at)
        } else if let Some((text, consumed, marker)) = trailing_arrow(&rest[i..]) {
            // The long form writes the label between two runs: `A -- text --> B`.
            label = Some(clean_label(text));
            (marker, i + consumed)
        } else {
            (Marker::None, i)
        }
    };
    cursor.bump(after);
    Ok(Link {
        label: label.filter(|label| !label.is_empty()),
        start,
        end,
        dashed,
        thick,
    })
}

/// The character that ends an edge run, and how many bytes it takes.
fn end_marker(rest: &str) -> (Marker, usize) {
    match rest.chars().next() {
        Some('>') => (Marker::Arrow, 1),
        Some('o') => (Marker::Diamond, 1),
        Some('x') => (Marker::Cross, 1),
        _ => (Marker::None, 0),
    }
}

/// The `-- text -->` tail of an edge: the label before a second run and its arrow.
fn trailing_arrow(rest: &str) -> Option<(&str, usize, Marker)> {
    let mut index = 0;
    while index < rest.len() {
        let current = rest[index..].chars().next()?;
        let boundary = index == 0 || rest[..index].ends_with(char::is_whitespace);
        if boundary && matches!(current, '-' | '.' | '=') {
            let mut end = index;
            while let Some(next) = rest[end..].chars().next() {
                if !matches!(next, '-' | '.' | '=') {
                    break;
                }
                end += next.len_utf8();
            }
            if end - index >= 2 {
                let (marker, consumed) = end_marker(&rest[end..]);
                let label = rest[..index].trim();
                if !label.is_empty() {
                    return Some((label, end + consumed, marker));
                }
                index = end + consumed;
                continue;
            }
            index = end;
            continue;
        }
        index += current.len_utf8();
    }
    None
}

/// A tiny scanner over one statement so the node and edge parsers share a position.
struct Cursor<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn done(&self) -> bool {
        self.pos >= self.text.len()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn bump(&mut self, bytes: usize) {
        self.pos = (self.pos + bytes).min(self.text.len());
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        let trimmed = rest.trim_start();
        self.pos += rest.len() - trimmed.len();
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest
            .char_indices()
            .find(|(_, c)| !accept(*c))
            .map_or(rest.len(), |(index, _)| index);
        self.pos += end;
        &rest[..end]
    }

    fn take_until(&mut self, close: char) {
        let rest = self.rest();
        let end = rest
            .find(close)
            .map_or(rest.len(), |index| index + close.len_utf8());
        self.pos += end;
    }

    fn take_id(&mut self) -> &'a str {
        self.take_while(is_id_char)
    }
}

fn is_id_char(c: char) -> bool {
    !c.is_whitespace()
        && !matches!(
            c,
            '[' | ']'
                | '('
                | ')'
                | '{'
                | '}'
                | '|'
                | ';'
                | '&'
                | ','
                | '*'
                | '%'
                | '@'
                | '-'
                | '.'
                | '='
                | '<'
                | '>'
                | ':'
                | '~'
        )
}

// ---------------------------------------------------------------------------------------------
// State diagrams.

fn state_diagram(lines: &[(usize, &str)]) -> Result<Graph, Error> {
    let mut builder = GraphBuilder::new(Kind::State, Direction::TopDown);
    for &(number, text) in lines {
        if text == "end" || text == "}" {
            continue;
        }
        if let Some(rest) = text.strip_prefix("state ") {
            state_declaration(&mut builder, number, rest.trim())?;
            continue;
        }
        if skipped_statement(text) || has_keyword(text, "note") || has_keyword(text, "direction") {
            continue;
        }
        if let Some((description, state)) = description_line(text) {
            let index = builder.node(state, number)?;
            builder.graph.nodes[index].shape = NodeShape::Rounded;
            let description = clean_label(description);
            if !description.is_empty() {
                let label = &mut builder.graph.nodes[index].label;
                if !label.is_empty() {
                    label.push('\n');
                }
                label.push_str(&description);
            }
            continue;
        }
        let Some((left, right, label)) = transition(text) else {
            // A bare state name is a valid declaration.
            if single_token(text) {
                let index = builder.node(text, number)?;
                builder.graph.nodes[index].shape = NodeShape::Rounded;
                continue;
            }
            return Err(Error::at(
                number,
                format!("unexpected state statement \"{}\"", excerpt(text)),
            ));
        };
        let (from, from_shape) = state_endpoint(&mut builder, left, number, true)?;
        let (to, to_shape) = state_endpoint(&mut builder, right, number, false)?;
        builder.graph.nodes[from].shape = from_shape;
        builder.graph.nodes[to].shape = to_shape;
        builder.edge(
            from,
            to,
            Link {
                label: label.map(clean_label).filter(|label| !label.is_empty()),
                start: Marker::None,
                end: Marker::Arrow,
                dashed: false,
                thick: false,
            },
            number,
        )?;
    }
    Ok(builder.graph)
}

fn state_declaration(builder: &mut GraphBuilder, line: usize, rest: &str) -> Result<(), Error> {
    // `state "Long name" as s1`, `state s1 {` and `state s1`.
    let rest = rest.trim_end_matches('{').trim();
    if let Some((name, id)) = rest.split_once(" as ") {
        let index = builder.node(id.trim(), line)?;
        builder.graph.nodes[index].shape = NodeShape::Rounded;
        builder.graph.nodes[index].label = clean_label(name);
        return Ok(());
    }
    if rest.is_empty() || rest.starts_with("<<") {
        return Ok(());
    }
    let index = builder.node(rest, line)?;
    builder.graph.nodes[index].shape = NodeShape::Rounded;
    Ok(())
}

/// `S1 : a longer description` sets the state's second line.
fn description_line(text: &str) -> Option<(&str, &str)> {
    let (left, right) = text.split_once(':')?;
    let left = left.trim();
    if left.is_empty() || left.contains(char::is_whitespace) {
        return None;
    }
    Some((right, left))
}

fn single_token(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let Some(word) = words.next() else {
        return false;
    };
    words.next().is_none() && word.chars().all(|c| is_id_char(c) || c == '"')
}

fn transition(text: &str) -> Option<(&str, &str, Option<&str>)> {
    let (left, rest) = text.split_once("-->")?;
    let (right, label) = rest
        .split_once(':')
        .map_or((rest, None), |(right, label)| (right, Some(label)));
    let left = left.trim();
    let right = right.trim();
    (!left.is_empty() && !right.is_empty()).then_some((left, right, label))
}

fn state_endpoint(
    builder: &mut GraphBuilder,
    text: &str,
    line: usize,
    start: bool,
) -> Result<(usize, NodeShape), Error> {
    if text == "[*]" {
        let id = if start { "__start" } else { "__end" };
        let index = builder.node(id, line)?;
        let shape = if start {
            NodeShape::Start
        } else {
            NodeShape::End
        };
        return Ok((index, shape));
    }
    Ok((
        builder.node(text.trim_matches('"'), line)?,
        NodeShape::Rounded,
    ))
}

// ---------------------------------------------------------------------------------------------
// Class diagrams.

fn class_diagram(lines: &[(usize, &str)]) -> Result<Graph, Error> {
    let mut builder = GraphBuilder::new(Kind::Class, Direction::TopDown);
    let mut members: Option<usize> = None;
    for &(number, text) in lines {
        if text == "}" {
            members = None;
            continue;
        }
        if let Some(index) = members {
            builder.graph.nodes[index]
                .rows
                .push(truncate(text, MAX_LABEL_CHARS));
            continue;
        }
        if has_keyword(text, "direction") {
            let word = text["direction".len()..].trim();
            if let Some(direction) = Direction::parse(word) {
                builder.graph.direction = direction;
            }
            continue;
        }
        if has_keyword(text, "note")
            || has_keyword(text, "namespace")
            || has_keyword(text, "cssClass")
            || [
                "style ",
                "click ",
                "link ",
                "linkStyle ",
                "accTitle",
                "accDescr",
            ]
            .iter()
            .any(|prefix| text.starts_with(prefix))
        {
            continue;
        }
        if let Some(rest) = text.strip_prefix("class ") {
            let rest = rest.trim();
            let (name, opens) = rest
                .strip_suffix('{')
                .map_or((rest, false), |name| (name, true));
            let name = class_token(name);
            let index = builder.node(&name, number)?;
            builder.graph.nodes[index].shape = NodeShape::Class;
            if opens {
                members = Some(index);
            }
            continue;
        }
        if let Some(rest) = text.strip_prefix("<<") {
            // `<<interface>> Shape` annotates the class; keep the name.
            if let Some((_, name)) = rest.split_once(">>") {
                let name = class_token(name);
                if !name.is_empty() {
                    let index = builder.node(&name, number)?;
                    builder.graph.nodes[index].shape = NodeShape::Class;
                }
            }
            continue;
        }
        if let Some((relation, left, op, right)) = class_relationship(text) {
            let colon = text.find(':');
            if colon.is_none_or(|colon| relation < colon) {
                let label = right
                    .split_once(':')
                    .map(|(_, label)| clean_label(label))
                    .filter(|label| !label.is_empty());
                let right = right.split_once(':').map_or(right, |(right, _)| right);
                let from_name = class_token(left);
                let to_name = class_token(right);
                if from_name.is_empty() || to_name.is_empty() {
                    return Err(Error::at(
                        number,
                        "a relationship needs a class on each side",
                    ));
                }
                let from = builder.node(&from_name, number)?;
                let to = builder.node(&to_name, number)?;
                for index in [from, to] {
                    builder.graph.nodes[index].shape = NodeShape::Class;
                }
                let (start, end) = class_markers(op);
                builder.edge(
                    from,
                    to,
                    Link {
                        label,
                        start,
                        end,
                        dashed: op.contains(".."),
                        thick: false,
                    },
                    number,
                )?;
                continue;
            }
        }
        if let Some((name, member)) = text.split_once(':') {
            let name = class_token(name);
            if name.is_empty() {
                return Err(Error::at(
                    number,
                    format!("unexpected class statement \"{}\"", excerpt(text)),
                ));
            }
            let index = builder.node(&name, number)?;
            builder.graph.nodes[index].shape = NodeShape::Class;
            let member = member.trim();
            if !member.is_empty() {
                builder.graph.nodes[index]
                    .rows
                    .push(truncate(member, MAX_LABEL_CHARS));
            }
            continue;
        }
        if single_token(text) {
            let name = class_token(text);
            if !name.is_empty() {
                let index = builder.node(&name, number)?;
                builder.graph.nodes[index].shape = NodeShape::Class;
                continue;
            }
        }
        return Err(Error::at(
            number,
            format!("unexpected class statement \"{}\"", excerpt(text)),
        ));
    }
    Ok(builder.graph)
}

/// Relationship operators, longest first so `<|--` is not read as `--`.
const CLASS_OPS: &[&str] = &[
    "<|--", "--|>", "<|..", "..|>", "*--", "--*", "o--", "--o", "<--", "-->", "<..", "..>", "--",
    "..",
];

/// The earliest relationship operator, its byte offset, and the fields around it.
fn class_relationship(text: &str) -> Option<(usize, &str, &str, &str)> {
    let mut best: Option<(usize, &str)> = None;
    for op in CLASS_OPS {
        let Some(index) = text.find(op) else {
            continue;
        };
        match best {
            Some((at, found)) if at < index || (at == index && found.len() >= op.len()) => {}
            _ => best = Some((index, op)),
        }
    }
    let (index, op) = best?;
    let left = text[..index].trim();
    let right = text[index + op.len()..].trim();
    (!left.is_empty() && !right.is_empty()).then_some((index, left, op, right))
}

fn class_markers(op: &str) -> (Marker, Marker) {
    match op {
        "<|--" | "<|.." => (Marker::Triangle, Marker::None),
        "--|>" | "..|>" => (Marker::None, Marker::Triangle),
        "*--" => (Marker::FilledDiamond, Marker::None),
        "--*" => (Marker::None, Marker::FilledDiamond),
        "o--" => (Marker::Diamond, Marker::None),
        "--o" => (Marker::None, Marker::Diamond),
        "<--" | "<.." => (Marker::Arrow, Marker::None),
        "-->" | "..>" => (Marker::None, Marker::Arrow),
        _ => (Marker::None, Marker::None),
    }
}

/// The class name in a field that may also hold a quoted cardinality (`"1" Order`).
fn class_token(text: &str) -> String {
    text.split_whitespace()
        .find(|part| !(part.starts_with('"') && part.ends_with('"')))
        .unwrap_or("")
        .trim_matches('"')
        .trim_end_matches('{')
        .trim()
        .to_owned()
}

// ---------------------------------------------------------------------------------------------
// Sequence diagrams.

fn sequence(lines: &[(usize, &str)]) -> Result<Sequence, Error> {
    let mut sequence = Sequence {
        title: None,
        participants: Vec::new(),
        events: Vec::new(),
    };
    let mut index: HashMap<String, usize> = HashMap::new();
    for &(number, text) in lines {
        if text == "end" {
            sequence.events.push(Event::FrameEnd);
            continue;
        }
        if let Some(rest) = text.strip_prefix("title ") {
            sequence.title = Some(clean_label(rest));
            continue;
        }
        if let Some(rest) = text
            .strip_prefix("participant ")
            .or_else(|| text.strip_prefix("actor "))
        {
            let actor = text.starts_with("actor");
            let (id, name) = match rest.split_once(" as ") {
                Some((id, name)) => (id.trim(), clean_label(name)),
                None => (rest.trim(), clean_label(rest)),
            };
            if !id.is_empty() && !index.contains_key(id) {
                let slot = sequence.participants.len();
                sequence.participants.push(Participant {
                    id: id.to_owned(),
                    name,
                    actor,
                });
                index.insert(id.to_owned(), slot);
            }
            continue;
        }
        if has_keyword(text, "note") {
            if let Some(event) = note_event(text, &mut sequence, &mut index) {
                sequence.events.push(event);
            }
            continue;
        }
        if let Some(frame) = frame_keyword(text) {
            sequence.events.push(frame);
            continue;
        }
        if ignored_sequence_line(text) {
            continue;
        }
        let Some(token) = message(text) else {
            return Err(Error::at(
                number,
                format!("unexpected sequence statement \"{}\"", excerpt(text)),
            ));
        };
        let from = participant(&mut sequence, &mut index, &token.from);
        let to = participant(&mut sequence, &mut index, &token.to);
        sequence.events.push(Event::Message {
            from,
            to,
            label: clean_label(&token.label),
            style: token.style,
        });
    }
    Ok(sequence)
}

/// `text` without an ASCII-insensitive prefix, keeping the rest's own case.
fn strip_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

fn participant(sequence: &mut Sequence, index: &mut HashMap<String, usize>, id: &str) -> usize {
    if let Some(&slot) = index.get(id) {
        return slot;
    }
    let slot = sequence.participants.len();
    sequence.participants.push(Participant {
        id: id.to_owned(),
        name: id.to_owned(),
        actor: false,
    });
    index.insert(id.to_owned(), slot);
    slot
}

fn note_event(
    text: &str,
    sequence: &mut Sequence,
    index: &mut HashMap<String, usize>,
) -> Option<Event> {
    let rest = text["note".len()..].trim_start();
    let (placement, body) = rest.split_once(':')?;
    let placement = placement.trim();
    let (position, names) = if let Some(names) = strip_ci(placement, "left of ") {
        (NotePosition::Left, names)
    } else if let Some(names) = strip_ci(placement, "right of ") {
        (NotePosition::Right, names)
    } else {
        (NotePosition::Over, strip_ci(placement, "over ")?)
    };
    let names = names.trim();
    let over: Vec<usize> = names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| participant(sequence, index, name))
        .collect();
    if over.is_empty() {
        return None;
    }
    Some(Event::Note {
        over,
        position,
        text: clean_label(body),
    })
}

fn frame_keyword(text: &str) -> Option<Event> {
    const KINDS: &[&str] = &["alt", "else", "loop", "opt", "par", "critical", "break"];
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    let kind = KINDS.iter().find(|kind| kind.eq_ignore_ascii_case(word))?;
    if *kind == "else" {
        return Some(Event::FrameElse {
            label: clean_label(rest),
        });
    }
    Some(Event::FrameStart {
        kind: (*kind).to_owned(),
        label: clean_label(rest),
    })
}

/// Sequence directives that carry activation, grouping or numbering the renderer omits.
fn ignored_sequence_line(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "autonumber",
        "activate ",
        "deactivate ",
        "destroy ",
        "create ",
        "box",
        "rect ",
        "properties",
        "details ",
        "link ",
        "links ",
        "accTitle",
        "accDescr",
        "style ",
        "classDef ",
        "class ",
    ];
    PREFIXES.iter().any(|prefix| text.starts_with(prefix))
}

struct MessageToken {
    from: String,
    to: String,
    style: MessageStyle,
    label: String,
}

fn message(text: &str) -> Option<MessageToken> {
    const ARROWS: &[&str] = &["-->>", "->>", "--x", "-->", "-x", "->", "<<--", "<--"];
    let mut best: Option<(usize, &str)> = None;
    for arrow in ARROWS {
        let Some(index) = text.find(arrow) else {
            continue;
        };
        match best {
            Some((at, found)) if at < index || (at == index && found.len() >= arrow.len()) => {}
            _ => best = Some((index, arrow)),
        }
    }
    let (index, arrow) = best?;
    let from = activation(text[..index].trim());
    let rest = &text[index + arrow.len()..];
    let (right, label) = rest
        .split_once(':')
        .map_or((rest, ""), |(right, label)| (right, label));
    let to = activation(right);
    if from.is_empty() || to.is_empty() {
        return None;
    }
    let style = MessageStyle {
        dashed: arrow.starts_with("--") || arrow.starts_with("<<") || arrow.starts_with('<'),
        cross: arrow.ends_with('x'),
        open: arrow == "->" || arrow == "-->",
    };
    Some(MessageToken {
        from,
        to,
        style,
        label: label.to_owned(),
    })
}

fn activation(name: &str) -> String {
    name.trim()
        .trim_start_matches('+')
        .trim_end_matches('-')
        .trim()
        .to_owned()
}

// ---------------------------------------------------------------------------------------------
// Pie charts.

fn pie(header: &str, lines: &[(usize, &str)]) -> Result<Pie, Error> {
    let mut pie = Pie {
        title: None,
        show_data: false,
        slices: Vec::new(),
    };
    let mut options = header["pie".len()..].trim();
    if let Some(rest) = options.strip_prefix("showData") {
        pie.show_data = true;
        options = rest.trim();
    }
    if let Some(title) = options.strip_prefix("title ") {
        pie.title = Some(clean_label(title));
    } else if !options.is_empty() {
        return Err(Error::at(1, format!("unexpected pie option \"{options}\"")));
    }
    for &(number, text) in lines {
        if let Some(rest) = text.strip_prefix("title ") {
            pie.title = Some(clean_label(rest));
            continue;
        }
        if text == "showData" {
            pie.show_data = true;
            continue;
        }
        if text.starts_with("accTitle") || text.starts_with("accDescr") {
            continue;
        }
        let (label, value) = text
            .rsplit_once(':')
            .ok_or_else(|| Error::at(number, "expected a slice as \"Name\" : value"))?;
        let label = clean_label(label.trim());
        let value: f32 = value
            .trim()
            .trim_end_matches('%')
            .parse()
            .map_err(|_| Error::at(number, format!("\"{}\" is not a number", value.trim())))?;
        if !(value.is_finite() && value >= 0.0) {
            return Err(Error::at(number, "a slice needs a positive value"));
        }
        if label.is_empty() {
            return Err(Error::at(number, "a slice needs a name"));
        }
        if value > 0.0 {
            pie.slices.push(PieSlice { label, value });
        }
    }
    if pie.slices.is_empty() {
        return Err(Error::at(1, "the pie chart has no slices"));
    }
    let total: f32 = pie.slices.iter().map(|slice| slice.value).sum();
    if !(total.is_finite() && total > 0.0) {
        return Err(Error::at(1, "the pie chart adds up to zero"));
    }
    Ok(pie)
}
