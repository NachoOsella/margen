//! Tests for the Mermaid reader: parsing, layout invariants and the headless card.

use rune::{Env, Runtime};

use super::layout::{self, GraphLayout, PlacedNode};
use super::parse::{self, Diagram, Direction, Marker, NodeShape, NotePosition};
use crate::theme::Theme;
use crate::{State, on_key, poll, view};

fn dark() -> Theme {
    Theme::obsidian_dark()
}

fn light() -> Theme {
    let config = core_config::Settings::default();
    let palette = core_config::Theme::builtin("obsidian-light").expect("the light palette");
    Theme::from_palette(&config, &palette)
}

fn graph(source: &str) -> parse::Graph {
    match parse::parse(source).expect("the block parses") {
        Diagram::Flow(graph) => graph,
        other => panic!("expected a graph, got {other:?}"),
    }
}

fn graph_layout(source: &str, theme: &Theme) -> GraphLayout {
    layout::graph(&graph(source), theme).expect("the graph lays out")
}

/// No two node boxes share area.
fn assert_no_overlap(nodes: &[PlacedNode]) {
    for (index, node) in nodes.iter().enumerate() {
        for other in &nodes[index + 1..] {
            let a = node.rect;
            let b = other.rect;
            let overlap_x = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
            let overlap_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
            assert!(
                overlap_x <= 0.01 || overlap_y <= 0.01,
                "nodes {} and {} overlap: {:?} and {:?}",
                node.index,
                other.index,
                a,
                b
            );
        }
    }
}

fn assert_finite(layout: &GraphLayout) {
    assert!(
        layout.width.is_finite() && layout.height.is_finite(),
        "bounds {:?}",
        [layout.width, layout.height]
    );
    assert!(layout.width > 0.0 && layout.height > 0.0);
    for node in &layout.nodes {
        assert!(
            node.rect.iter().all(|value| value.is_finite()),
            "node rect {:?}",
            node.rect
        );
        assert!(node.rect[0] >= -0.01 && node.rect[1] >= -0.01);
        assert!(node.rect[0] + node.rect[2] <= layout.width + 0.01);
        assert!(node.rect[1] + node.rect[3] <= layout.height + 0.01);
    }
    for cluster in &layout.clusters {
        assert!(cluster.rect.iter().all(|value| value.is_finite()));
    }
    for edge in &layout.edges {
        assert!(edge.points.len() >= 2, "an edge has a route");
        for point in &edge.points {
            assert!(point[0].is_finite() && point[1].is_finite());
        }
    }
}

#[test]
fn flowcharts_parse_every_supported_node_shape() {
    let graph = graph(
        "flowchart LR\n\
         A[Rect] --> B(Rounded)\n\
         B --> C([Stadium])\n\
         C --> D{Diamond}\n\
         D --> E((Circle))\n\
         E --> F[[Subroutine]]\n\
         F --> G[(Database)]\n",
    );
    let shapes: Vec<NodeShape> = graph.nodes.iter().map(|node| node.shape).collect();
    assert_eq!(
        shapes,
        vec![
            NodeShape::Rect,
            NodeShape::Rounded,
            NodeShape::Stadium,
            NodeShape::Diamond,
            NodeShape::Circle,
            NodeShape::Subroutine,
            NodeShape::Database,
        ]
    );
    let labels: Vec<&str> = graph.nodes.iter().map(|node| node.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Rect",
            "Rounded",
            "Stadium",
            "Diamond",
            "Circle",
            "Subroutine",
            "Database"
        ]
    );
    assert_eq!(graph.direction, Direction::LeftRight);
    assert!(graph.edges.iter().all(|edge| edge.end == Marker::Arrow));
}

#[test]
fn flowcharts_parse_edge_styles_and_labels() {
    let graph = graph(
        "flowchart TD\n\
         A --> B\n\
         A -.-> C\n\
         A ==> D\n\
         A <--> E\n\
         A --- F\n\
         A -->|pipe| G\n\
         A -- inline --> H\n",
    );
    assert_eq!(graph.edges.len(), 7);
    assert!(!graph.edges[0].dashed && !graph.edges[0].thick);
    assert!(graph.edges[1].dashed && !graph.edges[1].thick);
    assert!(graph.edges[2].thick);
    assert_eq!(graph.edges[3].start, Marker::Arrow);
    assert_eq!(graph.edges[3].end, Marker::Arrow);
    assert_eq!(graph.edges[4].start, Marker::None);
    assert_eq!(graph.edges[4].end, Marker::None);
    assert_eq!(graph.edges[5].label.as_deref(), Some("pipe"));
    assert_eq!(graph.edges[6].label.as_deref(), Some("inline"));
}

#[test]
fn flowcharts_parse_every_direction() {
    for (word, direction) in [
        ("TD", Direction::TopDown),
        ("TB", Direction::TopDown),
        ("BT", Direction::BottomUp),
        ("LR", Direction::LeftRight),
        ("RL", Direction::RightLeft),
    ] {
        let graph = graph(&format!("flowchart {word}\n A --> B\n"));
        assert_eq!(graph.direction, direction, "{word}");
    }
    assert!(parse::parse("flowchart DIAGONAL\n A\n").is_err());
}

#[test]
fn subgraphs_own_the_nodes_declared_inside_them() {
    let graph = graph(
        "flowchart TD\n\
         subgraph One [First group]\n\
           A --> B\n\
           subgraph Inner\n\
             C\n\
           end\n\
         end\n\
         subgraph Two\n\
           D\n\
         end\n",
    );
    assert_eq!(graph.clusters.len(), 3);
    assert_eq!(graph.clusters[0].title, "First group");
    assert_eq!(graph.clusters[1].parent, Some(0));
    assert_eq!(graph.clusters[2].parent, None);
    let owner = |id: &str| {
        graph
            .nodes
            .iter()
            .find(|node| node.id == id)
            .expect("the node")
            .cluster
    };
    assert_eq!(owner("A"), Some(0));
    assert_eq!(owner("B"), Some(0));
    assert_eq!(owner("C"), Some(1));
    assert_eq!(owner("D"), Some(2));
}

#[test]
fn sequence_diagrams_parse_messages_notes_and_frames() {
    let parsed = parse::parse(
        "sequenceDiagram\n\
         title Opening a note\n\
         participant U as Reader\n\
         actor S as Server\n\
         U->>S: hello\n\
         Note right of S: thinking\n\
         S-->>U: world\n\
         alt ok\n\
           S->>U: done\n\
         else no\n\
           S-xU: lost\n\
         end\n\
         loop poll\n\
           U->>U: wait\n\
         end\n",
    )
    .expect("the sequence parses");
    let Diagram::Sequence(sequence) = parsed else {
        panic!("expected a sequence");
    };
    assert_eq!(sequence.title.as_deref(), Some("Opening a note"));
    assert_eq!(sequence.participants.len(), 2);
    assert_eq!(sequence.participants[0].name, "Reader");
    assert!(sequence.participants[1].actor);
    assert_eq!(sequence.events.len(), 11);
    match &sequence.events[0] {
        parse::Event::Message {
            from, to, label, ..
        } => {
            assert_eq!((*from, *to, label.as_str()), (0, 1, "hello"));
        }
        other => panic!("expected a message, got {other:?}"),
    }
    match &sequence.events[1] {
        parse::Event::Note {
            over,
            position,
            text,
        } => {
            assert_eq!(over, &[1]);
            assert_eq!(*position, NotePosition::Right);
            assert_eq!(text, "thinking");
        }
        other => panic!("expected a note, got {other:?}"),
    }
    match &sequence.events[2] {
        parse::Event::Message { style, .. } => {
            assert!(style.dashed && !style.open && !style.cross);
        }
        other => panic!("expected a message, got {other:?}"),
    }
    assert_eq!(
        sequence.events[3],
        parse::Event::FrameStart {
            kind: "alt".to_owned(),
            label: "ok".to_owned(),
        }
    );
    assert_eq!(
        sequence.events[5],
        parse::Event::FrameElse {
            label: "no".to_owned(),
        }
    );
    match &sequence.events[6] {
        parse::Event::Message { style, .. } => assert!(style.cross),
        other => panic!("expected a message, got {other:?}"),
    }
    assert_eq!(sequence.events[7], parse::Event::FrameEnd);
    assert_eq!(sequence.events[10], parse::Event::FrameEnd);
}

#[test]
fn optional_frames_and_group_notes_parse() {
    let Diagram::Sequence(sequence) = parse::parse(
        "sequenceDiagram\n\
         participant A\n\
         participant B\n\
         opt retry\n\
           A->B: ping\n\
           Note over A,B: both lanes\n\
         end\n",
    )
    .expect("the sequence parses") else {
        panic!("expected a sequence");
    };
    assert_eq!(
        sequence.events[0],
        parse::Event::FrameStart {
            kind: "opt".to_owned(),
            label: "retry".to_owned(),
        }
    );
    match &sequence.events[1] {
        parse::Event::Message { style, label, .. } => {
            assert!(style.open, "-> draws an open arrow");
            assert_eq!(label, "ping");
        }
        other => panic!("expected a message, got {other:?}"),
    }
    match &sequence.events[2] {
        parse::Event::Note { over, position, .. } => {
            assert_eq!(over, &[0, 1]);
            assert_eq!(*position, NotePosition::Over);
        }
        other => panic!("expected a note, got {other:?}"),
    }
    assert_eq!(sequence.events[3], parse::Event::FrameEnd);
}

#[test]
fn sequence_notes_keep_participant_case() {
    let Diagram::Sequence(sequence) =
        parse::parse("sequenceDiagram\n    Note right of App: reads\n    App->>Disk: read\n")
            .expect("the sequence parses")
    else {
        panic!("expected a sequence");
    };
    let names: Vec<&str> = sequence
        .participants
        .iter()
        .map(|participant| participant.name.as_str())
        .collect();
    assert_eq!(names, vec!["App", "Disk"]);
}

#[test]
fn state_diagrams_parse_start_end_and_labelled_transitions() {
    let graph = graph(
        "stateDiagram-v2\n\
         state \"Waiting for input\" as Wait\n\
         [*] --> Wait\n\
         Wait --> Running : start\n\
         Running --> Wait : stop\n\
         Running --> [*]\n",
    );
    assert_eq!(graph.kind, parse::Kind::State);
    assert_eq!(graph.nodes.len(), 4);
    let start = graph
        .nodes
        .iter()
        .find(|node| node.shape == NodeShape::Start)
        .expect("a start marker");
    assert_eq!(start.id, "__start");
    let wait = graph
        .nodes
        .iter()
        .find(|node| node.id == "Wait")
        .expect("the waiting state");
    assert_eq!(wait.label, "Waiting for input");
    assert_eq!(wait.shape, NodeShape::Rounded);
    assert!(graph.nodes.iter().any(|node| node.shape == NodeShape::End));
    assert_eq!(graph.edges.len(), 4);
    assert_eq!(graph.edges[1].label.as_deref(), Some("start"));
    assert_eq!(graph.edges[1].end, Marker::Arrow);
}

#[test]
fn class_diagrams_parse_members_and_relationships() {
    let graph = graph(
        "classDiagram\n\
         class Animal {\n\
           +String name\n\
           +makeSound() void\n\
         }\n\
         class Dog\n\
         Animal <|-- Dog : extends\n\
         Dog *-- Collar\n\
         Dog o-- Owner\n\
         Owner --> Animal\n\
         Dog ..> Vet\n",
    );
    assert_eq!(graph.kind, parse::Kind::Class);
    assert_eq!(graph.nodes.len(), 5);
    let animal = graph
        .nodes
        .iter()
        .find(|node| node.id == "Animal")
        .expect("the class");
    assert_eq!(animal.shape, NodeShape::Class);
    assert_eq!(animal.rows, vec!["+String name", "+makeSound() void"]);
    let edge = |index: usize| &graph.edges[index];
    assert_eq!(edge(0).start, Marker::Triangle);
    assert_eq!(edge(0).label.as_deref(), Some("extends"));
    assert_eq!(edge(1).start, Marker::FilledDiamond);
    assert_eq!(edge(2).start, Marker::Diamond);
    assert_eq!(edge(3).end, Marker::Arrow);
    assert!(edge(4).dashed);
    assert_eq!(edge(4).end, Marker::Arrow);
}

#[test]
fn pie_charts_parse_title_data_and_slices() {
    let parsed = parse::parse(
        "pie showData title Where the time goes\n\
         \"Layout\" : 38\n\
         \"Parsing\" : 24\n\
         \"Painting\" : 22\n",
    )
    .expect("the pie parses");
    let Diagram::Pie(pie) = parsed else {
        panic!("expected a pie");
    };
    assert_eq!(pie.title.as_deref(), Some("Where the time goes"));
    assert!(pie.show_data);
    assert_eq!(pie.slices.len(), 3);
    assert_eq!(pie.slices[0].label, "Layout");
    assert!((pie.slices[0].value - 38.0).abs() < 0.001);
}

#[test]
fn unsupported_directives_are_skipped() {
    let graph = graph(
        "flowchart TD\n\
         classDef hot fill:#f00\n\
         class A hot\n\
         style A fill:#0f0\n\
         click A callback\n\
         A --> B\n",
    );
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.edges.len(), 1);
}

#[test]
fn malformed_blocks_name_the_line_and_reason() {
    let unclosed = parse::parse("flowchart TD\n    A[Broken --> B\n").expect_err("unclosed");
    assert_eq!(unclosed.line, Some(2));
    assert!(unclosed.message.contains("never closes"), "{unclosed}");

    let targetless = parse::parse("flowchart TD\n    A -->\n").expect_err("no target");
    assert_eq!(targetless.line, Some(2));

    let unknown = parse::parse("mindmap\n  root\n").expect_err("unsupported");
    assert_eq!(unknown.line, Some(1));
    assert!(unknown.message.contains("unsupported"), "{unknown}");

    let bad_value = parse::parse("pie\n  \"A\" : nope\n").expect_err("not a number");
    assert!(bad_value.message.contains("not a number"), "{bad_value}");

    let empty = parse::parse("\n%% only a comment\n").expect_err("empty");
    assert_eq!(empty.line, Some(1));
}

#[test]
fn invalid_options_and_relationships_do_not_parse() {
    assert!(parse::parse("pie nonsense\n  \"A\" : 1\n").is_err());
    assert!(parse::parse("classDiagram\n  <|-- B\n").is_err());
    assert!(parse::parse("sequenceDiagram\n  U->>: hi\n").is_err());
}

#[test]
fn flowcharts_lay_out_without_overlapping_nodes() {
    for theme in [dark(), light()] {
        let layout = graph_layout(
            "flowchart TD\n\
             Start([Start]) --> Parse[Parse the block]\n\
             Parse --> Kind{Which diagram?}\n\
             Kind -->|flow| Layout[Lay out nodes]\n\
             Kind -->|sequence| Lanes[Lay out lanes]\n\
             subgraph Painting\n\
               Layout --> Draw[Paint shapes]\n\
               Lanes --> Draw\n\
               Draw --> Done([Done])\n\
             end\n",
            &theme,
        );
        assert_finite(&layout);
        assert_no_overlap(&layout.nodes);
        let painting = layout
            .clusters
            .iter()
            .find(|cluster| cluster.title.text == "Painting")
            .expect("the subgraph box");
        for node in &layout.nodes {
            if ["Paint shapes", "Lay out nodes", "Lay out lanes", "Done"]
                .contains(&node.label.text.as_str())
            {
                assert!(
                    node.rect[0] >= painting.rect[0]
                        && node.rect[1] >= painting.rect[1]
                        && node.rect[0] + node.rect[2] <= painting.rect[0] + painting.rect[2]
                        && node.rect[1] + node.rect[3] <= painting.rect[1] + painting.rect[3],
                    "{:?} sits inside {:?}",
                    node.rect,
                    painting.rect
                );
            }
        }
    }
}

#[test]
fn every_direction_lays_out_inside_its_bounds() {
    for direction in ["TD", "BT", "LR", "RL"] {
        let source = format!(
            "flowchart {direction}\n\
             A[One] --> B{{Two}}\n\
             B --> C((Three))\n\
             C -.-> D[(Four)]\n\
             D --> A\n"
        );
        let layout = graph_layout(&source, &dark());
        assert_finite(&layout);
        assert_no_overlap(&layout.nodes);
        assert_eq!(layout.edges.len(), 4);
        for edge in &layout.edges {
            assert!(edge.label_at[0].is_finite() && edge.label_at[1].is_finite());
        }
    }
}

#[test]
fn transitions_in_both_directions_get_their_own_line_and_label() {
    let layout = graph_layout(
        "stateDiagram-v2\n\
         [*] --> Idle\n\
         Idle --> Running : start\n\
         Running --> Idle : stop\n",
        &dark(),
    );
    assert_no_overlap(&layout.nodes);
    let start = layout
        .edges
        .iter()
        .find(|edge| {
            edge.label
                .as_ref()
                .is_some_and(|label| label.text == "start")
        })
        .expect("the start transition");
    let stop = layout
        .edges
        .iter()
        .find(|edge| {
            edge.label
                .as_ref()
                .is_some_and(|label| label.text == "stop")
        })
        .expect("the stop transition");
    assert_ne!(start.points, stop.points, "the lines are side by side");
    assert!(
        (start.label_at[0] - stop.label_at[0]).abs() > 4.0
            || (start.label_at[1] - stop.label_at[1]).abs() > 10.0,
        "the labels are apart: {:?} and {:?}",
        start.label_at,
        stop.label_at
    );
}

#[test]
fn a_long_back_edge_routes_around_the_boxes() {
    let layout = graph_layout(
        "flowchart LR\n\
         A[One] --> B[Two]\n\
         B --> C[Three]\n\
         C --> D[Four]\n\
         D --> A\n",
        &dark(),
    );
    assert_finite(&layout);
    assert_no_overlap(&layout.nodes);
    let back = layout
        .edges
        .iter()
        .find(|edge| {
            let first = edge.points.first().map(|point| point[0]).unwrap_or(0.0);
            let last = edge.points.last().map(|point| point[0]).unwrap_or(0.0);
            first > last
        })
        .expect("the closing edge");
    let lowest = layout
        .nodes
        .iter()
        .map(|node| node.rect[1] + node.rect[3])
        .fold(0.0, f32::max);
    assert!(
        back.points[1][1] > lowest,
        "the return line runs below the boxes: {:?}",
        back.points
    );
    assert!(layout.height > lowest, "the bounds include the return line");
}

#[test]
fn layout_is_deterministic() {
    let source = "flowchart TD\n A --> B\n A --> C\n B --> D\n C --> D\n";
    let first = graph_layout(source, &dark());
    let second = graph_layout(source, &dark());
    let rects = |layout: &GraphLayout| {
        layout
            .nodes
            .iter()
            .map(|node| (node.index, node.rect))
            .collect::<Vec<_>>()
    };
    assert_eq!(rects(&first), rects(&second));
    assert_eq!(
        first
            .nodes
            .iter()
            .map(|node| node.label.text.clone())
            .collect::<Vec<_>>(),
        second
            .nodes
            .iter()
            .map(|node| node.label.text.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn class_diagrams_lay_out_with_their_rows_and_markers() {
    let layout = graph_layout(
        "classDiagram\n\
         class Animal {\n\
           +String name\n\
           +makeSound() void\n\
         }\n\
         Animal <|-- Dog\n\
         Dog *-- Collar\n\
         Owner --> Animal\n",
        &dark(),
    );
    assert_finite(&layout);
    assert_no_overlap(&layout.nodes);
    assert_eq!(layout.nodes.len(), 4);
    let animal = layout
        .nodes
        .iter()
        .find(|node| node.label.text == "Animal")
        .expect("the class box");
    assert!(animal.rect[3] > 44.0, "the member rows grow the box");
    assert!(
        layout
            .edges
            .iter()
            .any(|edge| edge.start == Marker::Triangle)
    );
}

#[test]
fn state_diagrams_lay_out_with_start_and_end_markers() {
    let layout = graph_layout(
        "stateDiagram-v2\n\
         [*] --> Idle\n\
         Idle --> Running : start\n\
         Running --> Idle : stop\n\
         Running --> [*]\n",
        &dark(),
    );
    assert_finite(&layout);
    assert_no_overlap(&layout.nodes);
    assert_eq!(layout.nodes.len(), 4);
    let parsed =
        graph("stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> [*]\n");
    let start = parsed
        .nodes
        .iter()
        .position(|node| node.shape == NodeShape::Start)
        .expect("a start marker");
    let end = parsed
        .nodes
        .iter()
        .position(|node| node.shape == NodeShape::End)
        .expect("an end marker");
    assert!(layout.nodes.iter().any(|node| node.index == start));
    assert!(layout.nodes.iter().any(|node| node.index == end));
}

#[test]
fn sequence_layouts_keep_their_rows_inside_the_frame() {
    let Diagram::Sequence(sequence) = parse::parse(
        "sequenceDiagram\n\
         participant U as Reader\n\
         participant A as App\n\
         participant D as Disk\n\
         title Opening a note\n\
         U->>A: open note\n\
         Note right of A: reads the fence\n\
         A->>D: read markdown\n\
         D-->>A: text\n\
         alt cache hit\n\
           A-->>U: draw diagram\n\
         else cache miss\n\
           A->>A: parse and lay out\n\
           A-->>U: draw diagram\n\
         end\n\
         loop every edit\n\
           U->>A: change a line\n\
           A-->>U: repaint\n\
         end\n",
    )
    .expect("the sequence parses") else {
        panic!("expected a sequence");
    };
    let layout = layout::sequence(&sequence, &dark()).expect("the sequence lays out");
    assert!(layout.width.is_finite() && layout.height.is_finite());
    assert!(layout.width > 0.0 && layout.height > 0.0);
    assert_eq!(layout.participants.len(), 3);
    assert_eq!(layout.edges.len(), 8);
    assert_eq!(layout.notes.len(), 1);
    assert_eq!(layout.frames.len(), 2);
    for participant in &layout.participants {
        assert!(participant.rect[0] >= -0.01);
        assert!(participant.rect[0] + participant.rect[2] <= layout.width + 0.01);
    }
    for frame in &layout.frames {
        assert!(frame.rect[0] >= -0.01, "{:?}", frame.rect);
        assert!(frame.rect[0] + frame.rect[2] <= layout.width + 0.01);
        assert!(frame.rect[1] + frame.rect[3] <= layout.height + 0.01);
    }
    for edge in &layout.edges {
        for point in &edge.points {
            assert!(point[0] >= -0.01, "{:?}", point);
            assert!(point[0] <= layout.width + 0.01);
            assert!(point[1] <= layout.height + 0.01);
        }
    }
}

#[test]
fn pie_layouts_cover_the_whole_circle() {
    let Diagram::Pie(pie) = parse::parse(
        "pie title Where the time goes\n\
         \"Layout\" : 38\n\
         \"Parsing\" : 24\n\
         \"Painting\" : 22\n\
         \"Tests\" : 16\n",
    )
    .expect("the pie parses") else {
        panic!("expected a pie");
    };
    let layout = layout::pie(&pie, &dark()).expect("the pie lays out");
    assert!(layout.width.is_finite() && layout.height.is_finite());
    assert_eq!(layout.slices.len(), 4);
    assert_eq!(layout.legend.len(), 4);
    let span: f32 = layout.slices.iter().map(|[start, end]| end - start).sum();
    assert!(
        (span - std::f32::consts::TAU).abs() < 0.001,
        "the slices add up to a full turn: {span}"
    );
    for row in &layout.legend {
        assert!(row.swatch[0] >= 0.0 && row.swatch[0] + row.swatch[2] <= layout.width);
    }
}

#[test]
fn oversized_diagrams_fall_back_instead_of_overflowing() {
    let mut source = String::from("flowchart TD\n");
    for index in 0..60 {
        source.push_str(&format!(
            " N{index}[Node number {index} with a longer label] --> M{index}\n"
        ));
    }
    let graph = graph(&source);
    let layout = layout::graph(&graph, &dark());
    match layout {
        Ok(layout) => {
            assert_finite(&layout);
            assert_no_overlap(&layout.nodes);
        }
        Err(error) => assert!(error.to_string().contains("too large"), "{error}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Headless UI.

fn synthetic(source: &str) -> State {
    let mut state = State::open(vec![crate::fixture::root()], true);
    let document = core_markdown::parse(source);
    state.panes[0].tabs[0].note = Some(crate::vault::LoadedNote {
        path: "Synthetic.md".to_owned(),
        source: source.to_owned(),
        document,
    });
    state.panes[0].tabs[0].editor.mode = crate::editor_view::Mode::Reading;
    state.expanded.clear();
    state
}

fn runtime(source: &str) -> Runtime<State> {
    let mut rt = Runtime::new(synthetic(source), view, (900.0, 900.0), Env::new(true, 1.0));
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is visible"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .iter()
        .filter_map(|element| element.text.clone())
        .collect()
}

fn has_text(rt: &Runtime<State>, needle: &str) -> bool {
    texts(rt).iter().any(|text| text.contains(needle))
}

const FLOW: &str = "```mermaid\n\
flowchart TD\n\
    Start([Start]) --> Parse[Parse the block]\n\
    Parse --> Draw[Paint shapes]\n\
    Draw --> Done([Done])\n\
```\n";

#[test]
fn a_mermaid_block_renders_a_card_canvas_and_labels() {
    let rt = runtime(FLOW);
    assert!(rt.find("pane:0:mermaid-0").is_some(), "the card");
    assert!(rt.find("pane:0:mermaid-0:canvas").is_some(), "the canvas");
    assert!(rt.find("pane:0:mermaid-0:header").is_some());
    assert!(rt.find("pane:0:mermaid-0:diagram").is_some(), "the toggle");
    assert!(has_text(&rt, "Mermaid"));
    assert!(has_text(&rt, "Flowchart"));
    assert!(has_text(&rt, "Parse the block"), "node labels are text");
    assert!(has_text(&rt, "Paint shapes"));
    assert!(!has_text(&rt, "flowchart TD"), "the source is hidden");
}

#[test]
fn the_toggle_switches_between_the_diagram_and_its_source() {
    let mut rt = runtime(FLOW);
    click(&mut rt, "pane:0:mermaid-0:source");
    assert!(
        rt.find("pane:0:mermaid-0:canvas").is_none(),
        "the canvas is hidden"
    );
    assert!(rt.find("pane:0:mermaid-0:source-block").is_some());
    assert!(has_text(&rt, "flowchart TD"), "the raw fence is shown");
    assert_eq!(rt.state.mermaid_source.len(), 1);

    click(&mut rt, "pane:0:mermaid-0:diagram");
    assert!(rt.find("pane:0:mermaid-0:canvas").is_some());
    assert!(rt.state.mermaid_source.is_empty());
    assert!(has_text(&rt, "Parse the block"));
}

#[test]
fn malformed_mermaid_shows_the_source_and_a_hint() {
    let rt = runtime("```mermaid\nflowchart TD\n    A[Broken --> B\n```\n");
    assert!(rt.find("pane:0:mermaid-0:error").is_some(), "the hint");
    assert!(rt.find("pane:0:mermaid-0:source-block").is_some());
    assert!(rt.find("pane:0:mermaid-0:canvas").is_none());
    assert!(has_text(&rt, "Could not draw this diagram"));
    assert!(has_text(&rt, "line 2"));
    assert!(has_text(&rt, "never closes"));
}

#[test]
fn every_supported_diagram_type_renders_headless() {
    let blocks = [
        (
            "flow",
            "```mermaid\nflowchart LR\n    A[One] --> B[Two]\n```\n",
            "One",
        ),
        (
            "sequence",
            "```mermaid\nsequenceDiagram\n    participant U as Reader\n    participant A as App\n    U->>A: open\n```\n",
            "open",
        ),
        (
            "state",
            "```mermaid\nstateDiagram-v2\n    [*] --> Idle\n    Idle --> Done : finish\n```\n",
            "Idle",
        ),
        (
            "class",
            "```mermaid\nclassDiagram\n    class Animal {\n        +String name\n    }\n    Animal <|-- Dog\n```\n",
            "Animal",
        ),
        (
            "pie",
            "```mermaid\npie title Share\n    \"Layout\" : 60\n    \"Tests\" : 40\n```\n",
            "Layout",
        ),
    ];
    for (kind, source, label) in blocks {
        let rt = runtime(source);
        assert!(
            rt.find("pane:0:mermaid-0:canvas").is_some(),
            "{kind} draws a canvas"
        );
        assert!(has_text(&rt, label), "{kind} shows its labels");
        assert!(!has_text(&rt, "Could not draw"), "{kind} draws cleanly");
    }
}

#[test]
fn a_non_mermaid_fence_keeps_the_plain_code_block() {
    let rt = runtime("```rust\nlet diagram = 1;\n```\n");
    assert!(rt.find("pane:0:mermaid-0").is_none());
    assert!(rt.find("pane:0:code-0").is_some());
    assert!(has_text(&rt, "let diagram = 1;"));
}

#[test]
fn a_broken_diagram_still_opens_the_source_toggle() {
    let rt = runtime("```mermaid\nflowchart TD\n    A[Broken --> B\n```\n");
    assert!(rt.find("pane:0:mermaid-0:diagram").is_none(), "no toggle");
    assert!(rt.find("pane:0:mermaid-0:source-block").is_some());
    assert!(rt.find("pane:0:mermaid-0:error").is_some());
}
