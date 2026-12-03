//! Syntax the sample vault does not exercise, kept close to the rules the PRD states.

use core_markdown::{
    Alignment, BlockKind, Callout, Inline, LinkOccurrence, PropertyValue, ScalarStyle, TaskState,
    char_count, headings, link_occurrences, outgoing_links, parse, slugify, tags, word_count,
};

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

/// Where a construct sits in the test source.
fn source_span(source: &str, raw: &str) -> std::ops::Range<usize> {
    let start = source.find(raw).expect("the construct is in the source");
    start..start + raw.len()
}

fn occurrence(
    target: &str,
    heading: Option<&str>,
    alias: Option<&str>,
    embed: bool,
    span: std::ops::Range<usize>,
) -> LinkOccurrence {
    LinkOccurrence {
        target: target.to_string(),
        heading: heading.map(str::to_string),
        alias: alias.map(str::to_string),
        embed,
        span,
        style: None,
    }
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

fn paragraph(document: &core_markdown::Document, index: usize) -> &[Inline] {
    match &document.blocks[index].kind {
        BlockKind::Paragraph(inlines) => inlines,
        other => panic!("expected a paragraph, got {other:?}"),
    }
}

#[test]
fn wikilinks_carry_target_heading_alias_embed_and_span() {
    let source = "[[Target]] [[Note#Heading]] [[Note|Alias]] ![[picture.png]] [[#Local]]\n";
    let document = parse(source);
    assert_eq!(
        link_occurrences(&document),
        [
            occurrence(
                "Target",
                None,
                None,
                false,
                source_span(source, "[[Target]]")
            ),
            occurrence(
                "Note",
                Some("Heading"),
                None,
                false,
                source_span(source, "[[Note#Heading]]")
            ),
            occurrence(
                "Note",
                None,
                Some("Alias"),
                false,
                source_span(source, "[[Note|Alias]]")
            ),
            occurrence(
                "picture.png",
                None,
                None,
                true,
                source_span(source, "![[picture.png]]")
            ),
            occurrence(
                "",
                Some("Local"),
                None,
                false,
                source_span(source, "[[#Local]]")
            ),
        ]
    );
}

#[test]
fn wikilinks_survive_an_escaped_pipe_in_a_table_cell() {
    let source = "| Note |\n| --- |\n| [[Target\\|Alias]] |\n";
    let document = parse(source);
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("expected a table");
    };
    assert_eq!(
        link(&table.rows[0][0][0]),
        ("Target", None, Some("Alias"), false)
    );

    let occurrences = link_occurrences(&document);
    assert_eq!(occurrences.len(), 1);
    assert_eq!(occurrences[0].alias.as_deref(), Some("Alias"));
    assert_eq!(&source[occurrences[0].span.clone()], "[[Target\\|Alias]]");
}

#[test]
fn links_nested_in_formatting_keep_their_spans() {
    let source = "**[[Nested]]** and *[[Emphasised]]* and ~~[[Struck]]~~\n";
    let document = parse(source);
    let occurrences = link_occurrences(&document);

    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        ["Nested", "Emphasised", "Struck"]
    );
    for (occurrence, raw) in occurrences
        .iter()
        .zip(["[[Nested]]", "[[Emphasised]]", "[[Struck]]"])
    {
        assert_eq!(occurrence.span, source_span(source, raw));
    }
}

#[test]
fn code_spans_do_not_produce_link_occurrences() {
    let source = "`[[Fake]]` and *`[[AlsoFake]]`*\n\nA real [[Link]] here, then [[Link]] again.\n";
    let document = parse(source);
    let occurrences = link_occurrences(&document);

    assert_eq!(
        occurrences.len(),
        2,
        "only the two body links are occurrences"
    );
    assert_eq!(occurrences[0].target, "Link");
    let first = source_span(source, "[[Link]]");
    let second_start = first.end + source[first.end..].find("[[Link]]").expect("second link");
    assert_eq!(occurrences[0].span, first);
    assert_eq!(occurrences[1].span, second_start..second_start + 8);
    assert_eq!(&source[occurrences[1].span.clone()], "[[Link]]");
}

#[test]
fn frontmatter_values_expose_link_occurrences() {
    let source = "---\ncategories:\n  - \"[[Pitches]]\"\nstatus: drafting # see [[Comment only]]\n\"[[Key only]]\": value\nrelated: \"[[Self-hosting]]\"\ntitle: \"#1 [[Quoted]]\"\ncover: \"![[image.png]]\"\n---\nBody with [[Body link]].\n";
    let document = parse(source);
    let occurrences = link_occurrences(&document);

    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        [
            "Pitches",
            "Self-hosting",
            "Quoted",
            "image.png",
            "Body link"
        ]
    );
    assert_eq!(&source[occurrences[0].span.clone()], "[[Pitches]]");
    assert_eq!(&source[occurrences[1].span.clone()], "[[Self-hosting]]");
    assert_eq!(&source[occurrences[2].span.clone()], "[[Quoted]]");
    assert!(occurrences[3].embed);
    assert_eq!(&source[occurrences[3].span.clone()], "![[image.png]]");
    assert_eq!(&source[occurrences[4].span.clone()], "[[Body link]]");
    assert_eq!(document.frontmatter_links.len(), 4);
    assert_eq!(occurrences[0].style, Some(ScalarStyle::DoubleQuoted));
    assert_eq!(occurrences[1].style, Some(ScalarStyle::DoubleQuoted));
    assert_eq!(occurrences[4].style, None);

    let frontmatter = document.frontmatter.clone().expect("frontmatter span");
    assert!(occurrences[0].span.start > frontmatter.start);
    assert!(occurrences[2].span.end < frontmatter.end);
}

#[test]
fn frontmatter_links_report_their_scalar_style() {
    let source = "---\nplain: see [[Plain]]\ndouble: \"[[Double]]\"\nsingle: '[[Single]]'\nblock: |\n  [[Block]]\n---\nBody [[Body]].\n";
    let document = parse(source);
    let occurrences = link_occurrences(&document);
    let styles: Vec<(&str, Option<ScalarStyle>)> = occurrences
        .iter()
        .map(|occurrence| (occurrence.target.as_str(), occurrence.style))
        .collect();

    assert_eq!(
        styles,
        [
            ("Plain", Some(ScalarStyle::Plain)),
            ("Double", Some(ScalarStyle::DoubleQuoted)),
            ("Single", Some(ScalarStyle::SingleQuoted)),
            ("Block", Some(ScalarStyle::Literal)),
            ("Body", None),
        ]
    );
}

#[test]
fn frontmatter_flow_mappings_skip_keys() {
    let source =
        "---\nflow: { \"[[Key]]\": \"[[Value]]\" }\nnested:\n  inner: \"[[Deep]]\"\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document
            .frontmatter_links
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        ["Value", "Deep"]
    );
    assert_eq!(
        &source[document.frontmatter_links[0].span.clone()],
        "[[Value]]"
    );
    assert_eq!(
        &source[document.frontmatter_links[1].span.clone()],
        "[[Deep]]"
    );
    assert_eq!(
        document.property("nested"),
        Some(&PropertyValue::Text("{inner: \"[[Deep]]\"}".to_string()))
    );
}

#[test]
fn frontmatter_comments_are_not_values() {
    let source = "---\ndesc: Don't panic # [[Comment]]\n---\nBody\n";
    let document = parse(source);

    assert!(document.frontmatter_links.is_empty());
    assert_eq!(
        document.property("desc"),
        Some(&PropertyValue::Text("Don't panic".to_string()))
    );
}

#[test]
fn frontmatter_literal_blocks_keep_every_link() {
    let source =
        "---\nblock: |\n  [[Before]]: colon\n  value # [[Inline]]\n  # [[Hash]]\n---\nBody\n";
    let document = parse(source);

    let targets: Vec<&str> = document
        .frontmatter_links
        .iter()
        .map(|occurrence| occurrence.target.as_str())
        .collect();
    assert_eq!(targets, ["Before", "Inline", "Hash"]);
    for (occurrence, raw) in
        document
            .frontmatter_links
            .iter()
            .zip(["[[Before]]", "[[Inline]]", "[[Hash]]"])
    {
        assert_eq!(&source[occurrence.span.clone()], raw);
    }
}

#[test]
fn frontmatter_nested_sequences_are_not_links() {
    // `[[Note]]` unquoted is a YAML sequence of sequences, not a string value.
    let source = "---\nlinks: [[NotAString]]\nrelated: [[AlsoNotAString]]\n---\nBody\n";
    let document = parse(source);

    assert!(document.frontmatter_links.is_empty());
    assert_eq!(
        document.property("links"),
        Some(&PropertyValue::List(vec!["[\"NotAString\"]".to_string()]))
    );
}

#[test]
fn frontmatter_invalid_yaml_has_no_links() {
    let source = "---\nrelated: \"[[Self-hosting]]\n---\nBody with [[Body link]].\n";
    let document = parse(source);

    assert!(document.properties.is_empty());
    assert!(document.frontmatter_links.is_empty());
    assert_eq!(
        link_occurrences(&document)
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        ["Body link"]
    );
}

#[test]
fn frontmatter_scalars_that_need_decoding_get_exact_spans() {
    let source = "---\nfolded: >\n  see [[There]]\nescaped: \"say \\\"[[Quoted]]\\\"\"\nplain: first [[One]]\n  second [[Two]]\nsingle: 'it''s [[Single]]'\ncommented: \"[[Kept]]\" # [[Dropped]]\n---\nBody\n";
    let document = parse(source);

    let expected = [
        "[[There]]",
        "[[Quoted]]",
        "[[One]]",
        "[[Two]]",
        "[[Single]]",
        "[[Kept]]",
    ];
    assert_eq!(document.frontmatter_links.len(), expected.len());
    for (occurrence, raw) in document.frontmatter_links.iter().zip(expected) {
        assert_eq!(&source[occurrence.span.clone()], raw);
    }
}

#[test]
fn frontmatter_complex_keys_do_not_leak_links() {
    let source = "---\n? [\"[[KeyPart]]\", {imp: \"[[AlsoKey]]\"}]\n: \"[[Value]]\"\n---\nBody\n";
    let document = parse(source);

    let targets: Vec<&str> = document
        .frontmatter_links
        .iter()
        .map(|occurrence| occurrence.target.as_str())
        .collect();
    assert_eq!(targets, ["Value"]);
    assert_eq!(
        &source[document.frontmatter_links[0].span.clone()],
        "[[Value]]"
    );
}

#[test]
fn frontmatter_quoted_links_decode_their_escapes() {
    let source = "---\nlist: ['[[Jane''s note]]']\nescaped: \"[[Jane\\u0027s note]]\"\nquoted: \"[[a \\\"quoted\\\" note]]\"\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document
            .frontmatter_links
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        ["Jane's note", "Jane's note", "a \"quoted\" note"]
    );
    let spans: Vec<&str> = document
        .frontmatter_links
        .iter()
        .map(|occurrence| &source[occurrence.span.clone()])
        .collect();
    assert_eq!(
        spans,
        [
            "[[Jane''s note]]",
            "[[Jane\\u0027s note]]",
            "[[a \\\"quoted\\\" note]]"
        ]
    );
}

#[test]
fn frontmatter_alias_bombs_are_rejected() {
    let mut source = String::from("---\na0: &a0 [x]\n");
    for level in 1..=16 {
        source.push_str(&format!(
            "a{level}: &a{level} [*a{}, *a{}]\n",
            level - 1,
            level - 1
        ));
    }
    source.push_str("---\nBody with [[Body link]].\n");
    let document = parse(&source);

    assert!(
        document.properties.is_empty(),
        "an alias bomb is not valid frontmatter"
    );
    assert!(document.frontmatter_links.is_empty());
    assert!(document.frontmatter.is_some());
    assert_eq!(outgoing_links(&document), ["Body link"]);

    // A short chain stays under the budget, so aliases still resolve.
    let mut short = String::from("---\na0: &a0 [x]\n");
    for level in 1..=5 {
        short.push_str(&format!(
            "a{level}: &a{level} [*a{}, *a{}]\n",
            level - 1,
            level - 1
        ));
    }
    short.push_str("---\nBody\n");
    assert_eq!(parse(&short).properties.len(), 6);
}

#[test]
fn frontmatter_large_aliased_strings_are_rejected() {
    let payload = "x".repeat(64 * 1024);
    let mut source = format!("---\nbig: &big \"{payload}\"\n");
    for copy in 0..20 {
        source.push_str(&format!("copy{copy}: *big\n"));
    }
    source.push_str("---\nBody with [[Body link]].\n");
    let document = parse(&source);

    assert!(
        document.properties.is_empty(),
        "a copied string bomb is not valid frontmatter"
    );
    assert!(document.frontmatter_links.is_empty());
    assert!(document.frontmatter.is_some());
    assert_eq!(outgoing_links(&document), ["Body link"]);

    // Two copies stay under the byte budget, so a large value still resolves.
    let source = format!("---\nbig: &big \"{payload}\"\ncopy: *big\n---\nBody\n");
    assert_eq!(parse(&source).properties.len(), 2);
}

#[test]
fn frontmatter_retained_anchor_copies_count_against_the_budget() {
    // Each level keeps a copy of its expanded value for later aliases. Those retained copies are
    // materialized memory too, so they count: the attached tree alone (600 KiB) fits the 1 MiB
    // floor, but the anchors push the total over it.
    let payload = "x".repeat(40 * 1024);
    let mut source = format!("---\ns0: &s0 [\"{payload}\"]\n");
    for level in 1..=3 {
        source.push_str(&format!(
            "s{level}: &s{level} [*s{}, *s{}]\n",
            level - 1,
            level - 1
        ));
    }
    source.push_str("---\nBody with [[Body link]].\n");
    let document = parse(&source);

    assert!(
        document.properties.is_empty(),
        "retained anchor copies are charged"
    );
    assert!(document.frontmatter_links.is_empty());
    assert!(document.frontmatter.is_some());
    assert_eq!(outgoing_links(&document), ["Body link"]);
}

#[test]
fn frontmatter_aliases_resolve_to_the_anchored_value() {
    let source = "---\nitems: &items [\"[[One]]\", \"[[Two]]\"]\ntags: *items\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document.property("tags"),
        Some(&PropertyValue::List(vec![
            "[[One]]".to_string(),
            "[[Two]]".to_string()
        ]))
    );
    assert_eq!(
        document
            .frontmatter_links
            .iter()
            .map(|occurrence| occurrence.target.as_str())
            .collect::<Vec<_>>(),
        ["One", "Two"]
    );
}

#[test]
fn frontmatter_explicit_tags_win_over_the_scalar_text() {
    let source = "---\ntext: !!str true\nnumber: !!int \"42\"\nflag: !!bool \"false\"\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document.property("text"),
        Some(&PropertyValue::Text("true".to_string()))
    );
    assert_eq!(
        document.property("number"),
        Some(&PropertyValue::Number(42.0))
    );
    assert_eq!(document.property("flag"), Some(&PropertyValue::Bool(false)));
}

#[test]
fn frontmatter_scalar_typing_matches_the_previous_parser() {
    let source = "---\npadded: 0012\nhex: 0x2a\noctal: 0o17\nbinary: 0b101\nfloat: 1.5\nzero: 0\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document.property("padded"),
        Some(&PropertyValue::Text("0012".to_string()))
    );
    assert_eq!(document.property("hex"), Some(&PropertyValue::Number(42.0)));
    assert_eq!(
        document.property("octal"),
        Some(&PropertyValue::Number(15.0))
    );
    assert_eq!(
        document.property("binary"),
        Some(&PropertyValue::Number(5.0))
    );
    assert_eq!(
        document.property("float"),
        Some(&PropertyValue::Number(1.5))
    );
    assert_eq!(document.property("zero"), Some(&PropertyValue::Number(0.0)));
}

#[test]
fn frontmatter_link_spans_are_byte_offsets() {
    let source = "---\ndesc: café [[Link]]\n---\nBody\n";
    let document = parse(source);

    assert_eq!(document.frontmatter_links.len(), 1);
    assert_eq!(
        &source[document.frontmatter_links[0].span.clone()],
        "[[Link]]"
    );
}

#[test]
fn tags_need_a_word_boundary_and_a_non_numeric_name() {
    let document =
        parse("#draft #area/work #release-2026 (#paren) #2026 foo#bar ##double #tag/sub/\n");
    assert_eq!(
        tags(&document),
        ["draft", "area/work", "release-2026", "paren"]
    );
}

#[test]
fn code_and_math_stay_out_of_the_tag_and_link_index() {
    let source = "# Heading with #headingtag\n\nText with `#code` and #realtag.\n\n$#notatag [[not/a/link]]$\n\n```sh\n#nottag and [[another/link]]\n```\n";
    let document = parse(source);

    assert_eq!(tags(&document), ["headingtag", "realtag"]);
    assert!(outgoing_links(&document).is_empty());
    let BlockKind::CodeBlock(code) = &document.blocks[3].kind else {
        panic!("expected a code block");
    };
    assert_eq!(code.lang.as_deref(), Some("sh"));
    assert_eq!(code.text, "#nottag and [[another/link]]");
}

#[test]
fn tight_list_items_keep_inline_openers() {
    let source = "- [[Note]]\n- ![[image.png]]\n- **bold**\n- *emphasis* text\n";
    let document = parse(source);

    let BlockKind::List(list) = &document.blocks[0].kind else {
        panic!("expected a list");
    };
    assert_eq!(list.items.len(), 4);
    let item = |index: usize| match &list.items[index].blocks[0].kind {
        BlockKind::Paragraph(inlines) => inlines.clone(),
        other => panic!("expected a paragraph, got {other:?}"),
    };

    assert_eq!(link(&item(0)[0]), ("Note", None, None, false));
    assert_eq!(link(&item(1)[0]), ("image.png", None, None, true));
    let occurrences = link_occurrences(&document);
    assert_eq!(occurrences[0].span, source_span(source, "[[Note]]"));
    assert_eq!(occurrences[1].span, source_span(source, "![[image.png]]"));
    assert_eq!(
        item(2),
        [Inline::Strong(vec![Inline::Text("bold".to_string())])]
    );
    assert_eq!(
        item(3),
        [
            Inline::Emphasis(vec![Inline::Text("emphasis".to_string())]),
            Inline::Text(" text".to_string()),
        ]
    );
    assert_eq!(outgoing_links(&document), ["Note", "image.png"]);
}

#[test]
fn tight_list_items_keep_math_openers() {
    let document = parse("- $x$\n- $$y$$\n- $z$ and #tag\n");

    let BlockKind::List(list) = &document.blocks[0].kind else {
        panic!("expected a list");
    };
    assert_eq!(list.items.len(), 3);
    let item = |index: usize| match &list.items[index].blocks[0].kind {
        BlockKind::Paragraph(inlines) => inlines.clone(),
        other => panic!("expected a paragraph, got {other:?}"),
    };

    assert_eq!(
        item(0),
        [Inline::Math {
            text: "x".to_string(),
            display: false,
        }]
    );
    assert_eq!(
        item(1),
        [Inline::Math {
            text: "y".to_string(),
            display: true,
        }]
    );
    assert_eq!(
        item(2),
        [
            Inline::Math {
                text: "z".to_string(),
                display: false,
            },
            Inline::Text(" and ".to_string()),
            Inline::Tag {
                name: "tag".to_string(),
            },
        ]
    );
    assert_eq!(tags(&document), ["tag"]);
}

#[test]
fn callout_titles_keep_escaped_and_entity_hashes_literal() {
    let document = parse(
        "> [!note] \\#escaped\n> body\n\n> [!note] &#35;entity\n> body\n\n> [!note] #tag\n> body\n",
    );
    let callouts = callouts(&document);
    assert_eq!(callouts.len(), 3);

    assert_eq!(callouts[0].title_text(), "#escaped");
    assert_eq!(
        callouts[0].title,
        [Inline::Text("#escaped".to_string())],
        "the title keeps the text the inline pass produced"
    );

    assert_eq!(callouts[1].title_text(), "#entity");
    assert_eq!(
        callouts[1].title,
        [Inline::Text("#entity".to_string())],
        "an entity-encoded hash does not become a tag"
    );

    assert_eq!(callouts[2].title_text(), "#tag");
    assert_eq!(
        callouts[2].title,
        [Inline::Tag {
            name: "tag".to_string(),
        }]
    );
    assert_eq!(tags(&document), ["tag"]);
}

#[test]
fn escaped_and_entity_hashes_are_not_tags() {
    let document = parse("\\#escaped &#35;entity \\#tag #real\n\n\\#start\n");
    assert_eq!(tags(&document), ["real"]);
}

#[test]
fn url_fragments_are_not_tags() {
    let source = "See https://x.org/?x=#frag and www.example.com/#anchor and #real\n\n<https://example.com/page#also>\n";
    let document = parse(source);
    assert_eq!(tags(&document), ["real"]);
}

#[test]
fn tags_deduplicate_ignoring_case() {
    let document = parse("#Draft #draft #DRAFT #other/Path #other/path\n");
    assert_eq!(tags(&document), ["Draft", "other/Path"]);
}

#[test]
fn numeric_only_tags_are_rejected_in_any_script() {
    let document = parse("#2026 #\u{662} #2026-08\n");
    assert_eq!(tags(&document), ["2026-08"]);
}

#[test]
fn math_is_kept_literal() {
    let document =
        parse("Inline $E = mc^2$ and $#notatag [[nolink]]$.\n\n$$\n\\int_0^1 x^2 dx\n$$\n");

    let inline = paragraph(&document, 0);
    assert_eq!(
        inline[1],
        Inline::Math {
            text: "E = mc^2".to_string(),
            display: false,
        }
    );
    assert_eq!(
        inline[3],
        Inline::Math {
            text: "#notatag [[nolink]]".to_string(),
            display: false,
        }
    );
    assert_eq!(
        paragraph(&document, 1),
        [Inline::Math {
            text: "\\int_0^1 x^2 dx".to_string(),
            display: true,
        }]
    );
    assert!(tags(&document).is_empty());
    assert!(outgoing_links(&document).is_empty());
}

#[test]
fn callout_titles_end_at_hard_breaks_and_escaped_markers_stay_quotes() {
    let document = parse("> [!note] Title  \n> body\n\n> \\[!note] Escaped\n> body\n");
    let callouts = callouts(&document);

    assert_eq!(callouts.len(), 1);
    assert_eq!(callouts[0].title_text(), "Title");
    assert_eq!(callouts[0].blocks.len(), 1);
    assert!(
        matches!(document.blocks[1].kind, BlockKind::Quote(_)),
        "an escaped bracket does not open a callout"
    );
}

#[test]
fn callouts_read_type_fold_marker_and_title() {
    let source = "> [!note] Review frame\n> Body\n\n> [!warning]-\n> Body\n\n> [!TIP]+ Extra\n> Body\n\n> [!custom-type] Custom\n> Body\n\n> regular quote\n\n> [!not a type]\n> Body\n";
    let document = parse(source);
    let callouts = callouts(&document);

    assert_eq!(callouts.len(), 4);
    assert_eq!(callouts[0].kind, "note");
    assert_eq!(callouts[0].title_text(), "Review frame");
    assert_eq!(callouts[0].folded, None);
    assert_eq!(callouts[0].blocks.len(), 1);

    assert_eq!(callouts[1].kind, "warning");
    assert_eq!(callouts[1].title_text(), "Warning");
    assert_eq!(callouts[1].folded, Some(true));

    assert_eq!(callouts[2].kind, "tip");
    assert_eq!(callouts[2].title_text(), "Extra");
    assert_eq!(callouts[2].folded, Some(false));

    assert_eq!(callouts[3].kind, "custom-type");
    assert_eq!(callouts[3].title_text(), "Custom");

    let quotes = document
        .blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Quote(_)))
        .count();
    assert_eq!(quotes, 2);
}

#[test]
fn a_callout_title_keeps_its_links_and_spacing() {
    let source = "> [!note] See [[Other note]] now\n> Body\n";
    let document = parse(source);
    let callout = callouts(&document)[0];

    assert_eq!(
        callout.title,
        [
            Inline::Text("See ".to_string()),
            Inline::WikiLink {
                target: "Other note".to_string(),
                heading: None,
                alias: None,
                embed: false,
                span: source_span(source, "[[Other note]]"),
            },
            Inline::Text(" now".to_string()),
        ]
    );
    assert_eq!(callout.title_text(), "See Other note now");
    assert_eq!(outgoing_links(&document), ["Other note"]);
}

#[test]
fn frontmatter_maps_yaml_values() {
    let source = "---\ntitle: Note\ncount: 3\nratio: 0.5\ndone: true\nempty:\nnothing: null\nday: 2026-07-11\nstamp: 2026-07-11T10:00:00Z\ntags:\n  - one\n  - 2\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document.property("title"),
        Some(&PropertyValue::Text("Note".to_string()))
    );
    assert_eq!(
        document.property("count"),
        Some(&PropertyValue::Number(3.0))
    );
    assert_eq!(document.property("count").unwrap().text(), "3");
    assert_eq!(
        document.property("ratio"),
        Some(&PropertyValue::Number(0.5))
    );
    assert_eq!(document.property("done"), Some(&PropertyValue::Bool(true)));
    assert_eq!(document.property("empty"), Some(&PropertyValue::Empty));
    assert_eq!(document.property("nothing"), Some(&PropertyValue::Empty));
    assert_eq!(
        document.property("day"),
        Some(&PropertyValue::Date("2026-07-11".to_string()))
    );
    assert_eq!(
        document.property("stamp"),
        Some(&PropertyValue::Text("2026-07-11T10:00:00Z".to_string()))
    );
    assert_eq!(
        document.property("tags"),
        Some(&PropertyValue::List(vec![
            "one".to_string(),
            "2".to_string()
        ]))
    );
    assert_eq!(document.body(source), "Body\n");
}

#[test]
fn frontmatter_accepts_a_utf8_bom() {
    let source = "\u{feff}---\ntitle: Note\n---\nBody\n";
    let document = parse(source);

    assert_eq!(
        document.property("title"),
        Some(&PropertyValue::Text("Note".to_string()))
    );
    let span = document.frontmatter.clone().expect("frontmatter span");
    assert_eq!(&source[span], "\u{feff}---\ntitle: Note\n---\n");
    assert_eq!(document.body(source), "Body\n");
}

#[test]
fn frontmatter_needs_a_closing_delimiter_and_valid_yaml() {
    let unterminated = parse("---\ntitle: Note\n\nBody\n");
    assert_eq!(unterminated.frontmatter, None);
    assert!(unterminated.properties.is_empty());

    let source = "---\ntitle: [unclosed\n---\nBody\n";
    let invalid = parse(source);
    assert!(invalid.properties.is_empty());
    let span = invalid.frontmatter.clone().expect("span");
    assert_eq!(&source[span], "---\ntitle: [unclosed\n---\n");
    assert_eq!(invalid.body(source), "Body\n");

    let empty = parse("---\n---\nBody\n");
    assert!(empty.properties.is_empty());
    assert_eq!(empty.frontmatter.clone().unwrap(), 0..8);
}

#[test]
fn task_markers_work_in_tight_and_loose_lists() {
    let document = parse(
        "- [x] tight\n- [ ] also tight\n\nBetween the lists.\n\n- [ ] loose\n\n- [x] also loose\n",
    );
    let lists: Vec<&core_markdown::List> = document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::List(list) => Some(list),
            _ => None,
        })
        .collect();

    assert_eq!(lists.len(), 2);
    assert_eq!(
        lists[0]
            .items
            .iter()
            .map(|item| item.task)
            .collect::<Vec<_>>(),
        [Some(TaskState::Checked), Some(TaskState::Unchecked)]
    );
    assert_eq!(
        lists[1]
            .items
            .iter()
            .map(|item| item.task)
            .collect::<Vec<_>>(),
        [Some(TaskState::Unchecked), Some(TaskState::Checked)]
    );
    // The marker never leaks into the item text.
    for item in &lists[0].items {
        let BlockKind::Paragraph(inlines) = &item.blocks[0].kind else {
            panic!("expected a paragraph");
        };
        assert!(matches!(inlines[0], Inline::Text(_)));
    }
}

#[test]
fn tables_keep_their_column_alignment() {
    let document = parse("| a | b | c | d |\n| :-- | :-: | --: | --- |\n| 1 | 2 | 3 | 4 |\n");
    let BlockKind::Table(table) = &document.blocks[0].kind else {
        panic!("expected a table");
    };
    assert_eq!(
        table.alignments,
        [
            Alignment::Left,
            Alignment::Center,
            Alignment::Right,
            Alignment::None
        ]
    );
}

#[test]
fn repeated_headings_get_distinct_ids() {
    let document = parse("# Same\n\n# Same\n\n## Same\n");
    let ids: Vec<&str> = headings(&document)
        .iter()
        .map(|heading| heading.id.as_str())
        .collect();
    assert_eq!(ids, ["same", "same-1", "same-2"]);
    assert_eq!(slugify("Writing / Pitches"), "writing-pitches");
}

#[test]
fn heading_ids_stay_unique_for_punctuation_and_colliding_suffixes() {
    let document = parse("# ???\n\n# !!!\n\n# Same\n\n# Same\n\n# Same 1\n");
    let ids: Vec<&str> = headings(&document)
        .iter()
        .map(|heading| heading.id.as_str())
        .collect();
    assert_eq!(ids, ["_", "_-1", "same", "same-1", "same-1-1"]);
}

#[test]
fn prose_ranges_skip_code_links_html_and_frontmatter() {
    let source = "---\ntitle: hidden\n---\nSee `code` and [label](dest) or <b>bold</b>, then [[Wiki|alias]] end.\n\n```\nfenced\n```\n";
    let document = parse(source);
    let prose: Vec<&str> = document
        .prose
        .iter()
        .map(|range| &source[range.clone()])
        .collect();
    let joined = prose.concat();
    for hidden in [
        "hidden", "code", "label", "dest", "bold", "Wiki", "alias", "fenced",
    ] {
        assert!(!joined.contains(hidden), "{hidden} leaked into {prose:?}");
    }
    assert!(
        joined.contains("See ") && joined.contains(" end."),
        "{prose:?}"
    );
}

#[test]
fn block_spans_cover_the_source_text() {
    let source = "# Title\n\nParagraph *emphasised* text.\n\n- one\n- two\n";
    let document = parse(source);

    assert_eq!(&source[document.blocks[0].span.clone()], "# Title\n");
    assert_eq!(
        &source[document.blocks[1].span.clone()],
        "Paragraph *emphasised* text.\n"
    );
    assert_eq!(&source[document.blocks[2].span.clone()], "- one\n- two\n");
}

#[test]
fn code_blocks_keep_blank_lines_at_the_end() {
    let document = parse("```\nline\n\n\n```\n\n```\nonly\n```\n");
    let codes: Vec<&str> = document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::CodeBlock(code) => Some(code.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(codes, ["line\n\n", "only"]);
}

#[test]
fn inline_formatting_nests_and_links_keep_their_url() {
    let document = parse(
        "**bold *and italic* text** and ~~gone~~ and `code` and [link](https://example.com)\n",
    );
    let inlines = paragraph(&document, 0);

    let Inline::Strong(strong) = &inlines[0] else {
        panic!("expected strong emphasis");
    };
    assert!(matches!(strong[1], Inline::Emphasis(_)));
    assert!(inlines.contains(&Inline::Strike(vec![Inline::Text("gone".to_string())])));
    assert!(inlines.contains(&Inline::Code("code".to_string())));
    assert_eq!(
        inlines.last(),
        Some(&Inline::Link {
            url: "https://example.com".to_string(),
            children: vec![Inline::Text("link".to_string())],
        })
    );
}

#[test]
fn breaks_images_and_html_keep_their_kind() {
    let document = parse("one\ntwo\n\nthree  \nfour\n\n![alt text](image.png)\n\n<div>raw</div>\n");
    assert_eq!(
        paragraph(&document, 0),
        [
            Inline::Text("one".to_string()),
            Inline::SoftBreak,
            Inline::Text("two".to_string()),
        ]
    );
    assert_eq!(
        paragraph(&document, 1),
        [
            Inline::Text("three".to_string()),
            Inline::LineBreak,
            Inline::Text("four".to_string()),
        ]
    );
    assert_eq!(
        paragraph(&document, 2),
        [Inline::Image {
            src: "image.png".to_string(),
            alt: "alt text".to_string(),
        }]
    );
    assert_eq!(
        document.blocks[3].kind,
        BlockKind::Html("<div>raw</div>".to_string())
    );

    let inline_html = parse("Inline <b>markup</b> here.\n");
    assert!(
        paragraph(&inline_html, 0).contains(&Inline::Html("<b>".to_string())),
        "inline HTML stays in the paragraph"
    );
}

#[test]
fn counts_match_the_status_bar() {
    assert_eq!(word_count(""), 0);
    assert_eq!(word_count("one two\n three"), 3);
    assert_eq!(word_count("日本語のノート"), 7);
    assert_eq!(char_count("a b\nc"), 5);
}

#[test]
fn malformed_markdown_parses_without_panicking() {
    for source in [
        "[[",
        "[[|]]",
        "[[a|b|c]]",
        "> [!note]",
        "> [!note]-",
        "**bold",
        "| a |",
        "| --- |",
        "```",
        "---\n",
        "---\r\ntitle: Note\r\n---\r\nBody",
        "#",
        "> \n> \n",
        "\u{0}\u{1}",
        "[^]",
        "![]()",
    ] {
        let document = parse(source);
        let _ = outgoing_links(&document);
        let _ = tags(&document);
        let _ = headings(&document);
        let _ = document.plain_text();
    }
}

#[test]
fn empty_source_parses_to_an_empty_document() {
    let document = parse("");
    assert_eq!(document.frontmatter, None);
    assert!(document.properties.is_empty());
    assert!(document.blocks.is_empty());
    assert_eq!(document.plain_text(), "");
}

#[test]
fn reports_code_and_formula_spans_in_document_order() {
    let source = "Use `a::b` with $x$ and `c`.\n";
    let document = parse(source);
    let slices: Vec<&str> = document
        .verbatim
        .iter()
        .map(|span| &source[span.clone()])
        .collect();

    assert_eq!(slices, ["`a::b`", "$x$", "`c`"]);
    assert!(document.verbatim.is_empty() || document.verbatim[0].start == 4);
}

#[test]
fn a_code_span_that_wraps_lines_is_one_span() {
    let source = "Before\n\n`a\nb`\n\nAfter\n";
    let document = parse(source);
    let slices: Vec<&str> = document
        .verbatim
        .iter()
        .map(|span| &source[span.clone()])
        .collect();

    assert_eq!(slices, ["`a\nb`"]);
}

#[test]
fn a_display_formula_span_covers_its_fences() {
    let source = "$$\na::b\n$$\n";
    let document = parse(source);
    let slices: Vec<&str> = document
        .verbatim
        .iter()
        .map(|span| &source[span.clone()])
        .collect();

    assert_eq!(slices, ["$$\na::b\n$$"]);
}

#[test]
fn highlights_pair_their_delimiters_and_leave_code_and_escapes_alone() {
    let inlines = |source: &str| match core_markdown::parse(source).blocks.into_iter().next() {
        Some(block) => match block.kind {
            core_markdown::BlockKind::Paragraph(inlines) => inlines,
            other => panic!("not a paragraph: {other:?}"),
        },
        None => panic!("no block"),
    };
    let text = |value: &str| Inline::Text(value.to_owned());
    assert_eq!(
        inlines("a ==marked== b"),
        vec![
            text("a "),
            Inline::Highlight(vec![text("marked")]),
            text(" b")
        ]
    );
    assert_eq!(
        inlines("==a **b** c=="),
        vec![Inline::Highlight(vec![
            text("a "),
            Inline::Strong(vec![text("b")]),
            text(" c")
        ])]
    );
    // Code, escapes, a lone delimiter, longer runs and spaced delimiters stay text.
    assert_eq!(
        inlines("`==code==` x"),
        vec![Inline::Code("==code==".into()), text(" x")]
    );
    assert_eq!(inlines("\\==not== a"), vec![text("==not== a")]);
    assert_eq!(inlines("a == b"), vec![text("a == b")]);
    assert_eq!(inlines("x === y ==="), vec![text("x === y ===")]);
    assert_eq!(inlines("== spaced =="), vec![text("== spaced ==")]);
    assert_eq!(inlines("==open only"), vec![text("==open only")]);
    // A tag inside a highlight is still a tag.
    assert_eq!(
        inlines("==see #topic=="),
        vec![Inline::Highlight(vec![
            text("see "),
            Inline::Tag {
                name: "topic".into()
            }
        ])]
    );
}

#[test]
fn underline_is_only_a_bare_u_pair_and_other_html_stays_raw() {
    let inlines = |source: &str| match core_markdown::parse(source).blocks.into_iter().next() {
        Some(block) => match block.kind {
            core_markdown::BlockKind::Paragraph(inlines) => inlines,
            other => panic!("not a paragraph: {other:?}"),
        },
        None => panic!("no block"),
    };
    let text = |value: &str| Inline::Text(value.to_owned());
    assert_eq!(
        inlines("a <u>under *it*</u> b"),
        vec![
            text("a "),
            Inline::Underline(vec![text("under "), Inline::Emphasis(vec![text("it")])]),
            text(" b")
        ]
    );
    // Attributes, other tags, a lone tag, an escape and code are not underline.
    for source in [
        "a <u class=\"x\">b</u>",
        "a <b>b</b>",
        "a <u>open",
        "a \\<u>b</u>",
        "`<u>b</u>`",
    ] {
        let parsed = inlines(source);
        assert!(
            !parsed
                .iter()
                .any(|inline| matches!(inline, Inline::Underline(_))),
            "{source}: {parsed:?}"
        );
    }
    assert!(
        inlines("a <u class=\"x\">b</u>").contains(&Inline::Html("<u class=\"x\">".into())),
        "raw HTML is kept as written"
    );
    // A pair that spans an emphasis boundary is not a pair.
    assert!(
        !inlines("*a <u>b* c</u>")
            .iter()
            .any(|inline| matches!(inline, Inline::Underline(_)))
    );
    assert_eq!(
        inlines("a <u>outer <u>inner</u> end</u>"),
        vec![
            text("a "),
            Inline::Html("<u>".to_owned()),
            text("outer "),
            Inline::Underline(vec![text("inner")]),
            text(" end"),
            Inline::Html("</u>".to_owned()),
        ],
    );
    assert_eq!(
        core_markdown::inlines_text(&inlines("x <u>y</u> ==z==")),
        "x y z"
    );
}

#[test]
fn highlights_pair_inside_every_inline_container_and_leave_no_mark() {
    // A list item, a table cell and a quote are separate inline containers: each pairs its
    // own `==` and none keeps the parser's internal delimiter.
    let source = "- ==item==\n\n| a | b |\n|---|---|\n| ==cell== | plain |\n\n> ==quoted==\n";
    let document = core_markdown::parse(source);
    let text = document.plain_text();
    assert_eq!(text.matches("==").count(), 0, "{text:?}");
    for expected in ["item", "cell", "quoted"] {
        assert!(text.contains(expected), "{expected} survives: {text:?}");
    }
    assert!(!text.contains('\u{0}'), "no delimiter mark leaks: {text:?}");
    let highlighted = |inlines: &[Inline]| {
        inlines
            .iter()
            .filter(|inline| matches!(inline, Inline::Highlight(_)))
            .count()
    };
    let core_markdown::BlockKind::List(list) = &document.blocks[0].kind else {
        panic!("not a list");
    };
    let core_markdown::BlockKind::Paragraph(item) = &list.items[0].blocks[0].kind else {
        panic!("not an item");
    };
    assert_eq!(highlighted(item), 1);
    let core_markdown::BlockKind::Table(table) = &document.blocks[1].kind else {
        panic!("not a table");
    };
    assert_eq!(highlighted(&table.rows[0][0]), 1);
    let core_markdown::BlockKind::Quote(quote) = &document.blocks[2].kind else {
        panic!("not a quote");
    };
    let core_markdown::BlockKind::Paragraph(quoted) = &quote[0].kind else {
        panic!("not a paragraph");
    };
    assert_eq!(highlighted(quoted), 1);
}
