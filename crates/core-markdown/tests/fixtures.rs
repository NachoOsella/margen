//! The sample vault is the contract with the reading view and the index: these tests parse real
//! notes and assert the shapes both consume.

use core_markdown::{
    Alignment, BlockKind, Callout, Inline, List, PropertyValue, Table, TaskState, headings,
    inlines_text, link_occurrences, outgoing_links, parse, tags, word_count,
};

const ACTIVE_PROJECTS: &str =
    include_str!("../../../fixtures/sample-vault/index/active-projects.md");
const PITCH: &str =
    include_str!("../../../fixtures/sample-vault/Pitches/Self-hosting is a design problem.md");
const THIS_WEEK: &str = include_str!("../../../fixtures/sample-vault/index/this-week.md");
const BY_AREA: &str = include_str!("../../../fixtures/sample-vault/index/by-area.md");
const KITCHEN_SINK: &str =
    include_str!("../../../fixtures/sample-vault/System & Maintenance/Markdown kitchen sink.md");
const SKILL: &str = include_str!("../../../fixtures/sample-vault/index/SKILL.md");

fn tables(document: &core_markdown::Document) -> Vec<&Table> {
    document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Table(table) => Some(table),
            _ => None,
        })
        .collect()
}

fn lists(document: &core_markdown::Document) -> Vec<&List> {
    document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::List(list) => Some(list),
            _ => None,
        })
        .collect()
}

fn callouts(document: &core_markdown::Document) -> Vec<&Callout> {
    document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Callout(callout) => Some(callout),
            _ => None,
        })
        .collect()
}

fn cell_texts(cells: &[Vec<Inline>]) -> Vec<String> {
    cells.iter().map(|cell| inlines_text(cell)).collect()
}

/// A wikilink without its span, for assertions that do not pin the source position.
fn link(inline: &Inline) -> (&str, Option<&str>, Option<&str>, bool) {
    match inline {
        Inline::WikiLink {
            target,
            heading,
            alias,
            embed,
            ..
        } => (
            target.as_str(),
            heading.as_deref(),
            alias.as_deref(),
            *embed,
        ),
        other => panic!("expected a wikilink, got {other:?}"),
    }
}

fn heading_texts(document: &core_markdown::Document) -> Vec<String> {
    headings(document)
        .into_iter()
        .map(|heading| heading.text())
        .collect()
}

#[test]
fn active_projects_has_headings_and_no_frontmatter() {
    let document = parse(ACTIVE_PROJECTS);

    assert_eq!(document.frontmatter, None);
    assert!(document.properties.is_empty());
    assert_eq!(
        heading_texts(&document),
        ["Active Projects", "Writing / Pitches", "Daily practice"]
    );
    let headings = headings(&document);
    assert_eq!(
        headings
            .iter()
            .map(|heading| heading.level)
            .collect::<Vec<_>>(),
        [1, 2, 2]
    );
    assert_eq!(headings[1].id, "writing-pitches");

    // The quoted regeneration header is a plain quote, not a callout.
    assert!(matches!(document.blocks[2].kind, BlockKind::Quote(_)));
    assert!(callouts(&document).is_empty());
}

#[test]
fn active_projects_tables_keep_their_shape_and_wikilinks() {
    let document = parse(ACTIVE_PROJECTS);
    let tables = tables(&document);
    assert_eq!(tables.len(), 2);

    let pitches = tables[0];
    assert_eq!(pitches.alignments, [Alignment::None; 5]);
    assert_eq!(
        cell_texts(&pitches.header),
        ["Note", "Status", "Publication", "Last touched", "Notes"]
    );
    assert_eq!(pitches.rows.len(), 5);
    for row in &pitches.rows {
        assert_eq!(row.len(), 5);
        assert!(matches!(row[0].as_slice(), [Inline::WikiLink { .. }]));
    }
    assert_eq!(
        link(&pitches.rows[0][0][0]),
        (
            "Local LLMs make note-taking private again",
            None,
            None,
            false,
        )
    );
    assert_eq!(
        cell_texts(&pitches.rows[0][1..4]),
        ["drafting", "", "2026-07-19"]
    );

    // A cell can hold several links around their prose.
    let links: Vec<&str> = pitches.rows[0][4]
        .iter()
        .filter_map(|inline| match inline {
            Inline::WikiLink { target, .. } => Some(target.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            "Self-hosting is a design problem",
            "The productivity workflow after infinite context"
        ]
    );

    let daily = tables[1];
    assert_eq!(cell_texts(&daily.header), ["Note", "Last touched", "Notes"]);
    assert_eq!(daily.rows.len(), 4);
    assert_eq!(
        link(&daily.rows[3][0][0]),
        ("2026-07-19", None, None, false)
    );
}

#[test]
fn active_projects_links_and_tags_come_from_the_body() {
    let document = parse(ACTIVE_PROJECTS);

    assert_eq!(
        outgoing_links(&document),
        [
            "Local LLMs make note-taking private again",
            "Self-hosting is a design problem",
            "The productivity workflow after infinite context",
            "Open source design tools grew up in 2026",
            "Why designers should ship their own tools",
            "2026-08-12",
            "2026-08-11",
            "2026-08-10",
            "2026-07-19",
        ]
    );
    assert_eq!(tags(&document), ["index"]);
}

#[test]
fn by_area_keeps_the_links_that_open_its_list_items() {
    let document = parse(BY_AREA);

    assert_eq!(
        outgoing_links(&document),
        [
            "Local LLMs make note-taking private again",
            "Self-hosting is a design problem",
            "The productivity workflow after infinite context",
            "Affordances tell users what is possible",
            "Hierarchy is a promise about what matters",
            "Accessibility is a floor not a ceiling",
            "Values I keep coming back to",
            "Weekly maintenance checklist",
            "Research replaces guessing with witnesses",
            "Sabbatical notes",
        ]
    );
    assert_eq!(tags(&document), ["index"]);
}

#[test]
fn pitch_frontmatter_keeps_key_order_and_value_types() {
    let document = parse(PITCH);

    let keys: Vec<&str> = document
        .properties
        .iter()
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "categories",
            "created",
            "status",
            "target_publication",
            "working_title"
        ]
    );
    assert_eq!(
        document.property("categories"),
        Some(&PropertyValue::List(vec!["[[Pitches]]".to_string()]))
    );
    assert_eq!(
        document.property("created"),
        Some(&PropertyValue::Date("2026-07-11".to_string()))
    );
    assert_eq!(
        document.property("status"),
        Some(&PropertyValue::Text("drafting".to_string()))
    );
    assert_eq!(
        document.property("working_title"),
        Some(&PropertyValue::Text(
            "The install screen is the product".to_string()
        ))
    );

    let span = document.frontmatter.clone().expect("frontmatter span");
    assert!(PITCH[span.clone()].starts_with("---\ncategories:"));
    assert!(PITCH[span].ends_with("---\n"));

    let body = document.body(PITCH);
    assert!(body.starts_with('\n'));
    assert!(body.trim_start().starts_with("Every self-hosting guide"));
}

#[test]
fn pitch_body_has_an_ordered_list_links_and_tags() {
    let document = parse(PITCH);

    assert!(headings(&document).is_empty());
    let lists = lists(&document);
    assert_eq!(lists.len(), 1);
    assert!(lists[0].ordered);
    assert_eq!(lists[0].start, 1);
    assert_eq!(lists[0].items.len(), 4);
    assert!(lists[0].items.iter().all(|item| item.task.is_none()));
    assert_eq!(
        inlines_text(match &lists[0].items[0].blocks[0].kind {
            BlockKind::Paragraph(inlines) => inlines,
            other => panic!("expected a paragraph, got {other:?}"),
        }),
        "Where the data lives, and what happens when the disk is full."
    );

    assert_eq!(
        outgoing_links(&document),
        [
            "Local LLMs make note-taking private again",
            "Sources on local-first software"
        ]
    );
    assert_eq!(tags(&document), ["selfhosting", "draft"]);

    // The status bar counts skip frontmatter.
    assert_eq!(document.word_count(PITCH), word_count(document.body(PITCH)));
    assert!(document.word_count(PITCH) < word_count(PITCH));
    assert!(document.char_count(PITCH) < PITCH.chars().count());
}

#[test]
fn this_week_has_a_callout_and_task_items() {
    let document = parse(THIS_WEEK);

    let callouts = callouts(&document);
    assert_eq!(callouts.len(), 1);
    let callout = callouts[0];
    assert_eq!(callout.kind, "note");
    assert_eq!(callout.title_text(), "Review frame");
    assert_eq!(callout.folded, None);
    assert_eq!(callout.blocks.len(), 1);
    let BlockKind::Paragraph(inlines) = &callout.blocks[0].kind else {
        panic!("expected a paragraph in the callout");
    };
    assert!(matches!(
        inlines.last(),
        Some(Inline::Text(text)) if text.ends_with(" instead.")
    ));
    assert_eq!(
        link(&inlines[inlines.len() - 2]),
        ("active-projects", None, None, false)
    );

    // The task list and the "Parked" list are separate blocks.
    let lists = lists(&document);
    assert_eq!(lists.len(), 2);
    let tasks: Vec<Option<TaskState>> = lists[0].items.iter().map(|item| item.task).collect();
    assert_eq!(
        tasks,
        [
            Some(TaskState::Checked),
            Some(TaskState::Unchecked),
            Some(TaskState::Unchecked)
        ]
    );
    assert_eq!(tags(&document), ["index"]);
}

#[test]
fn kitchen_sink_covers_every_construct() {
    let document = parse(KITCHEN_SINK);

    assert_eq!(
        heading_texts(&document),
        [
            "Lists",
            "Text and links",
            "Math",
            "Diagram",
            "Why keep this page"
        ]
    );
    let ids: Vec<&str> = headings(&document)
        .iter()
        .map(|heading| heading.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "lists",
            "text-and-links",
            "math",
            "diagram",
            "why-keep-this-page"
        ]
    );

    // Nested lists: ordered inside ordered inside unordered.
    let outer = lists(&document)[0];
    assert!(outer.ordered);
    assert_eq!(outer.items.len(), 2);
    let BlockKind::List(second_level) = &outer.items[0].blocks[1].kind else {
        panic!("expected a nested list");
    };
    assert!(second_level.ordered);
    assert_eq!(second_level.items.len(), 2);
    let BlockKind::List(third_level) = &second_level.items[0].blocks[1].kind else {
        panic!("expected a third list level");
    };
    assert!(!third_level.ordered);
    assert_eq!(third_level.items.len(), 2);

    // A heading link keeps its target, heading, alias and span.
    let occurrences = link_occurrences(&document);
    let welcome = occurrences
        .iter()
        .find(|occurrence| occurrence.target == "Welcome")
        .expect("the heading link");
    assert_eq!(
        (
            welcome.heading.as_deref(),
            welcome.alias.as_deref(),
            welcome.embed
        ),
        (Some("Folders"), Some("the vault folders"), false)
    );
    assert_eq!(
        &KITCHEN_SINK[welcome.span.clone()],
        "[[Welcome#Folders|the vault folders]]"
    );

    // The diagram is an embed, and embeds count as outgoing links.
    assert!(outgoing_links(&document).contains(&"margen-diagram.png"));

    let callout = callouts(&document)[0];
    assert_eq!(callout.kind, "warning");
    assert_eq!(callout.folded, Some(true));
    assert_eq!(callout.title_text(), "Collapsed by default");
    assert_eq!(callout.blocks.len(), 2);

    // Footnote reference and definition stay separate.
    assert!(document.blocks.iter().any(|block| matches!(
        &block.kind,
        BlockKind::FootnoteDefinition(footnote) if footnote.label == "why"
    )));
    assert!(document.blocks.iter().any(|block| match &block.kind {
        BlockKind::Paragraph(inlines) => inlines.contains(&Inline::FootnoteReference {
            label: "why".to_string()
        }),
        _ => false,
    }));

    assert_eq!(tags(&document), ["index", "format"]);
}

#[test]
fn skill_note_code_block_stays_literal() {
    let document = parse(SKILL);

    let code = document
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            BlockKind::CodeBlock(code) => Some(code),
            _ => None,
        })
        .expect("a fenced code block");
    assert_eq!(code.lang, Some("sh".to_string()));
    assert_eq!(
        code.text,
        "rg -l '^status: (drafting|outlining|pitched)$' Pitches | wc -l"
    );

    assert_eq!(tags(&document), ["index", "meta"]);
    assert!(!outgoing_links(&document).is_empty());
}

#[test]
fn every_note_in_the_sample_vault_parses_with_valid_spans() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sample-vault");
    let mut directories = vec![root];
    let mut notes = 0;
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).expect("sample vault directory") {
            let path = entry.expect("directory entry").path();
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with('.'))
            {
                continue;
            }
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|extension| extension == "md") {
                let source = std::fs::read_to_string(&path).expect("readable note");
                let document = parse(&source);
                assert!(
                    document
                        .frontmatter
                        .as_ref()
                        .is_none_or(|span| source.get(span.clone()).is_some())
                );
                check_spans(&document.blocks, &source);
                let _ = document.plain_text();
                let _ = outgoing_links(&document);
                let _ = tags(&document);
                let _ = headings(&document);
                for occurrence in link_occurrences(&document) {
                    assert!(
                        source.get(occurrence.span.clone()).is_some(),
                        "link span {:?} is not a slice of {}",
                        occurrence.span,
                        path.display()
                    );
                }
                notes += 1;
            }
        }
    }
    assert!(notes > 30, "only {notes} notes were parsed");
}

/// Spans are slices into the source the caller parsed, so every one must land on char boundaries.
fn check_spans(blocks: &[core_markdown::Block], source: &str) {
    for block in blocks {
        assert!(
            source.get(block.span.clone()).is_some(),
            "span {:?} is not a slice of the source",
            block.span
        );
        match &block.kind {
            BlockKind::List(list) => {
                for item in &list.items {
                    check_spans(&item.blocks, source);
                }
            }
            BlockKind::Quote(inner) => check_spans(inner, source),
            BlockKind::Callout(callout) => check_spans(&callout.blocks, source),
            BlockKind::FootnoteDefinition(footnote) => check_spans(&footnote.blocks, source),
            _ => {}
        }
    }
}

#[test]
fn pitch_frontmatter_links_keep_their_spans() {
    let document = parse(PITCH);
    let occurrences = link_occurrences(&document);
    let frontmatter = document.frontmatter.clone().expect("frontmatter span");

    let categories = &occurrences[0];
    assert_eq!(categories.target, "Pitches");
    assert_eq!(categories.heading, None);
    assert_eq!(categories.alias, None);
    assert!(!categories.embed);
    assert_eq!(&PITCH[categories.span.clone()], "[[Pitches]]");
    assert!(frontmatter.start <= categories.span.start && categories.span.end <= frontmatter.end);
    assert_eq!(
        document.frontmatter_links,
        occurrences[..document.frontmatter_links.len()]
    );

    // The body links follow the frontmatter ones.
    assert_eq!(
        occurrences[1..]
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        [
            "Local LLMs make note-taking private again",
            "Sources on local-first software"
        ]
    );
}

#[test]
fn spans_point_at_the_markdown_that_produced_each_block() {
    let document = parse(THIS_WEEK);

    assert_eq!(&THIS_WEEK[document.blocks[0].span.clone()], "# This Week\n");
    assert_eq!(
        &THIS_WEEK[document.blocks[2].span.clone()],
        "> [!note] Review frame\n> Each item has to be finishable inside one sitting. If it needs preparation, it belongs in [[active-projects]] instead.\n"
    );
}
