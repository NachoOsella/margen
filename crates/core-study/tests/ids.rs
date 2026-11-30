//! Writing and keeping the id that gives a card its review history.

use std::collections::HashSet;

use core_study::{extract, insert_missing_ids};
use core_vault::VaultPath;

fn note(name: &str) -> VaultPath {
    VaultPath::new(name).expect("the test path is valid")
}

fn locks() -> VaultPath {
    note("Notes/Locks.md")
}

/// Check that a line's last word is a card id and return it, `^` included.
fn trailing(line: &str) -> &str {
    let id = line
        .rsplit_once(' ')
        .map(|(_, id)| id)
        .expect("the line has an id");
    assert_id(id);
    id
}

/// Check that the line holds nothing but a card id and return the id, `^` included.
fn own(line: &str) -> &str {
    let id = line.trim();
    assert_id(id);
    id
}

fn assert_id(id: &str) {
    let hex = id.strip_prefix("^c-").expect("an id starts with ^c-");
    assert!(
        (4..=6).contains(&hex.len()),
        "{id} has four to six hex digits"
    );
    assert!(
        hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{id} is hex"
    );
}

/// `source` without the ids this crate writes: inline ones are dropped from their line and id-only
/// lines disappear.
fn without_ids(source: &str) -> String {
    let lines: Vec<&str> = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("^c-"))
        .map(|line| match line.rfind(" ^c-") {
            Some(at) => &line[..at],
            None => line,
        })
        .collect();
    lines.join("\n")
}

#[test]
fn writes_an_id_where_each_format_allows_one() {
    let source = concat!(
        "#flashcards\n",
        "\n",
        "What is a mutex? :: A lock\n",
        "\n",
        "Mutex ::: A lock\n",
        "\n",
        "Why is it blue?\n",
        "because of scattering\n",
        "?\n",
        "then the sky looks blue\n",
        "\n",
        "The ==TCP== handshake\n",
    );
    let mut used = HashSet::new();
    let update = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines.len(), 12);
    assert!(lines[2].starts_with("What is a mutex? :: A lock "));
    assert!(lines[4].starts_with("Mutex ::: A lock "));
    assert_eq!(lines[7], "because of scattering");
    assert_eq!(lines[8], "?");
    assert!(lines[9].starts_with("then the sky looks blue "));
    assert!(lines[11].starts_with("The ==TCP== handshake "));
    assert_eq!(without_ids(&update.source), source.trim_end());
    assert!(update.duplicates.is_empty());
    assert_eq!(used.len(), 4);
}

#[test]
fn insertion_is_idempotent() {
    let source = "#flashcards\n\nMutex :: A lock\n\nThe ==TCP== handshake has ==two== sides\n";
    let once = insert_missing_ids(source, &locks(), &mut HashSet::new());
    let twice = insert_missing_ids(&once.source, &locks(), &mut HashSet::new());

    assert_eq!(twice.source, once.source);
    assert!(twice.duplicates.is_empty());
}

#[test]
fn keeps_the_id_when_the_card_text_changes() {
    let mut used = HashSet::new();
    let update = insert_missing_ids(
        "#flashcards\n\nWhat is a mutex? :: A lock\n",
        &locks(),
        &mut used,
    );
    let id = trailing(update.source.lines().nth(2).expect("the card line")).to_string();

    let changed = update.source.replace("A lock", "A mutual exclusion lock");
    let again = insert_missing_ids(&changed, &locks(), &mut used);

    assert_eq!(again.source, changed);
    let cards = extract(&again.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&id[1..]));
    assert_eq!(cards[0].back, "A mutual exclusion lock");
}

#[test]
fn finds_an_id_left_on_an_answer_line() {
    let source = "#flashcards\n\nWhich lock?\n?\nA mutex ^c-3f9a\nand nothing else\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    assert_eq!(update.source, source);
    let cards = extract(source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].back, "A mutex\nand nothing else");
}

#[test]
fn ids_are_unique_within_a_note() {
    let mut used = HashSet::new();
    let update = insert_missing_ids("#flashcards\n\nQ :: A\n\nQ :: A\n", &locks(), &mut used);

    let ids: Vec<&str> = update
        .source
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(trailing)
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn ids_are_unique_across_a_vault() {
    let source = "#flashcards\n\nQ :: A\n";
    let mut used = HashSet::new();
    let first = insert_missing_ids(source, &locks(), &mut used);
    let second = insert_missing_ids(source, &note("Notes/Threads.md"), &mut used);

    let first = trailing(first.source.lines().nth(2).expect("the card line"));
    let second = trailing(second.source.lines().nth(2).expect("the card line"));
    assert_ne!(first, second);
    assert_eq!(used.len(), 2);
}

#[test]
fn reserves_ids_written_later_in_the_note_before_choosing() {
    let mut used = HashSet::new();
    let source = "#flashcards\n\nQ :: A\n\nQ :: A ^c-3f9a\n";
    let update = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = update.source.lines().collect();
    let first = trailing(lines[2]);
    assert_ne!(first, "^c-3f9a");
    assert_eq!(lines[4], "Q :: A ^c-3f9a");
    assert!(update.duplicates.is_empty());
}

#[test]
fn never_adds_an_id_inside_a_code_block() {
    let source = "#flashcards\n\n```\nQ :: A\n==B==\n```\n\nReal :: card\n";
    let mut used = HashSet::new();
    let update = insert_missing_ids(source, &locks(), &mut used);

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[3], "Q :: A");
    assert_eq!(lines[4], "==B==");
    assert!(lines[7].starts_with("Real :: card "));
    assert_eq!(used.len(), 1);
}

#[test]
fn keeps_the_line_ending() {
    let source = "#flashcards\r\n\r\nQ :: A\r\n";
    let mut used = HashSet::new();
    let update = insert_missing_ids(source, &locks(), &mut used);

    assert!(update.source.ends_with("\r\n"));
    let id = trailing(update.source.lines().nth(2).expect("the card line"));
    assert_eq!(update.source, format!("#flashcards\r\n\r\nQ :: A {id}\r\n"));
}

#[test]
fn puts_the_id_on_its_own_line_after_a_hard_break() {
    let source = "#flashcards\n\nMutex :: A lock  \n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[2], "Mutex :: A lock  ");
    own(lines[3]);
    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&own(lines[3])[1..]));
}

#[test]
fn puts_the_id_after_a_fenced_answer() {
    let source = "#flashcards\n\nWhat does this print?\n?\n```rust\n1 + 1\n```\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[3], "?");
    assert_eq!(lines[6], "```");
    assert_eq!(
        lines[7], "",
        "a fence would absorb an id line right below it"
    );
    own(lines[8]);
    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&own(lines[8])[1..]));
    assert_eq!(cards[0].back, "```rust\n1 + 1\n```");
}

#[test]
fn puts_the_id_after_a_table_answer() {
    let source = "#flashcards\n\nRows?\n?\n| a | b |\n| --- | --- |\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[4], "| a | b |");
    assert_eq!(lines[5], "| --- | --- |");
    assert_eq!(
        lines[6], "",
        "a table row would absorb an id line right below it"
    );
    own(lines[7]);
}

#[test]
fn puts_the_id_after_a_list_answer() {
    let source = "#flashcards\n\nSteps?\n?\n- first\n- second\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[4], "- first");
    assert_eq!(lines[5], "- second");
    assert_eq!(
        lines[6], "",
        "a list item would absorb an id line right below it"
    );
    let id = own(lines[7]);

    // The id line continues the last item, so the card reads it back without taking it as answer
    // text and without writing a second one.
    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&id[1..]));
    assert_eq!(cards[0].back, "- first\n- second");
    assert_eq!(cards[0].lines, 2..6);
    let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
    assert_eq!(again.source, update.source);
}

#[test]
fn puts_the_id_after_a_heading() {
    let source = "#flashcards/headings\n\n# What is osmosis?\nWater crossing a membrane.\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[2], "# What is osmosis?");
    own(lines[3]);
    assert_eq!(lines[4], "", "the answer needs its own paragraph");
    assert_eq!(lines[5], "Water crossing a membrane.");
    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some(&own(lines[3])[1..]));
    assert_eq!(cards[0].back, "Water crossing a membrane.");
}

#[test]
fn reports_duplicate_ids_in_a_note() {
    let source = "#flashcards\n\nQ :: A ^c-3f9a\n\nR :: B ^c-3f9a\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    assert_eq!(update.source, source);
    assert_eq!(update.duplicates, ["c-3f9a"]);

    // The first card written for the id keeps it; the second would share its history, so it is
    // reported rather than extracted.
    let cards = extract(source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Q");
}

#[test]
fn reports_an_id_another_note_already_uses() {
    let mut used = HashSet::new();
    let first = insert_missing_ids("#flashcards\n\nQ :: A ^c-3f9a\n", &locks(), &mut used);
    assert!(first.duplicates.is_empty());

    let second = insert_missing_ids(
        "#flashcards\n\nR :: B ^c-3f9a\n",
        &note("Notes/Threads.md"),
        &mut used,
    );
    assert_eq!(second.duplicates, ["c-3f9a"]);
}

#[test]
fn never_reads_an_id_from_code() {
    let source = "#flashcards\n\n```\n^c-3f9a\n```\n\nReal :: card\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[3], "^c-3f9a");
    assert!(lines[6].starts_with("Real :: card "));
    assert!(update.duplicates.is_empty());
}

#[test]
fn leaves_a_note_without_cards_alone() {
    let mut used = HashSet::new();
    for source in [
        "# Title\n\nJust prose, with a question?\n",
        "#flashcards\n\n#flashcards\n",
    ] {
        let update = insert_missing_ids(source, &locks(), &mut used);
        assert_eq!(update.source, source);
        assert!(update.duplicates.is_empty());
    }
    assert!(used.is_empty());
}

#[test]
fn an_id_inside_indented_code_is_not_an_id() {
    let source = "#flashcards\n\n    ^c-3f9a\n    Q :: A\n\nReal :: card\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    assert!(update.source.contains("    ^c-3f9a\n    Q :: A\n"));
    assert!(update.duplicates.is_empty());
    let last = update.source.lines().last().expect("the card line");
    trailing(last);
    assert_eq!(extract(&update.source, &locks()).len(), 1);
}

#[test]
fn puts_the_id_after_a_setext_heading_without_changing_it() {
    use core_markdown::{headings, parse};

    let source = "#flashcards/headings\n\nOsmosis\n=======\nWater crossing a membrane.\n";
    let before: Vec<(String, String)> = headings(&parse(source))
        .iter()
        .map(|heading| (heading.text(), heading.id.clone()))
        .collect();
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[2], "Osmosis");
    assert_eq!(lines[3], "=======");
    let id = own(lines[4]);

    let after: Vec<(String, String)> = headings(&parse(&update.source))
        .iter()
        .map(|heading| (heading.text(), heading.id.clone()))
        .collect();
    assert_eq!(before, after);

    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Osmosis");
    assert_eq!(cards[0].back, "Water crossing a membrane.");
    assert_eq!(cards[0].id.as_deref(), Some(&id[1..]));
    let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
    assert_eq!(again.source, update.source);
}

/// The note's top-level block kinds, with the paragraphs that hold only a card id removed.
fn shape(source: &str) -> Vec<String> {
    use core_markdown::{BlockKind, headings, inlines_text, parse};

    let document = parse(source);
    let kinds: Vec<String> = document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph(inlines) => {
                let text = inlines_text(inlines);
                (!is_id_paragraph(text.trim())).then(|| "paragraph".to_string())
            }
            BlockKind::Heading(heading) => {
                Some(format!("heading {} {}", heading.level, heading.text()))
            }
            BlockKind::CodeBlock(code) => Some(format!("code {:?}", code.lang)),
            BlockKind::Table(table) => {
                Some(format!("table {} {}", table.header.len(), table.rows.len()))
            }
            BlockKind::List(list) => Some(format!("list {} {}", list.ordered, list.items.len())),
            BlockKind::Quote(_) => Some("quote".to_string()),
            BlockKind::Callout(callout) => Some(format!("callout {}", callout.kind)),
            BlockKind::ThematicBreak => Some("break".to_string()),
            BlockKind::Html(_) => Some("html".to_string()),
            BlockKind::FootnoteDefinition(footnote) => Some(format!("footnote {}", footnote.label)),
        })
        .collect();
    // Anchors travel with the headings, so a setext heading that takes an id as text shows up
    // here even when its kind is unchanged.
    let anchors: Vec<String> = headings(&document)
        .iter()
        .map(|heading| format!("anchor {}", heading.id))
        .collect();
    kinds.into_iter().chain(anchors).collect()
}

fn is_id_paragraph(text: &str) -> bool {
    text.strip_prefix("^c-").is_some_and(|hex| {
        (4..=6).contains(&hex.len()) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// Insert ids into a corpus of tricky notes and check that the note keeps its structure.
#[test]
fn inserting_ids_preserves_the_note_structure() {
    let notes = [
        // A heading card whose section starts with indented code.
        "#flashcards/headings\n\n# Heading\n    Q :: A\n",
        // A heading card whose section starts with a paragraph.
        "#flashcards/headings\n\n# Heading\nParagraph answer.\n",
        // A heading card whose section starts with a fenced block.
        "#flashcards/headings\n\n# Heading\n```rust\nlet x = 1;\n```\n",
        // A heading card whose section starts with a table.
        "#flashcards/headings\n\n# Heading\n| a | b |\n| --- | --- |\n",
        // A heading card whose section starts with a list.
        "#flashcards/headings\n\n# Heading\n- one\n- two\n",
        // A setext heading card.
        "#flashcards/headings\n\nOsmosis\n=======\nWater crossing a membrane.\n",
        // A multiline answer that contains display math.
        "#flashcards\n\nQ\n?\n$$\nx = 1\n$$\n",
        // A multiline answer with a fence that holds blank lines.
        "#flashcards\n\nQ\n?\n```rust\nfn main() {}\n\nfn other() {}\n```\n",
        // A multiline answer that is a table.
        "#flashcards\n\nQ\n?\n| a | b |\n| --- | --- |\n",
        // A multiline answer that is a list.
        "#flashcards\n\nQ\n?\n- one\n- two\n",
        // A hard break card with the paragraph continuing below it.
        "#flashcards\n\nCard :: answer  \ncontinuation of the paragraph\n",
        // A hard break card followed by an indented code block.
        "#flashcards\n\nCard :: answer  \n\n    indented code\n",
        // A line card followed by an ATX heading.
        "#flashcards\n\nCard :: answer\n# Heading\n\nBody\n",
        // Cloze and reversed cards.
        "#flashcards\n\nA ==blank== line\n\nMutex ::: A lock\n",
        // A frontmatter tag with an id line after a list.
        "---\ntags: [flashcards]\n---\n\nQ\n?\n- one\n\nNext :: card\n",
        // A multiline answer right before a heading card that holds the next id line.
        "#flashcards/headings\n\nQ\n?\nA\n# Heading\n^c-1234\nHeading answer\n",
        // A list answer right before a heading card that holds the next id line.
        "#flashcards/headings\n\nQ\n?\n- one\n- two\n# Heading\n^c-1234\nHeading answer\n",
        // Two cards packed into the paragraph the `?` started.
        "#flashcards\n\nQ1\n?\nA1\nQ2::A2\n",
        // A closed ATX heading card.
        "#flashcards/headings\n\n## Question ##\nAnswer\n",
        // An explicit card right above the question of a multiline card.
        "#flashcards\n\nQ2::A2\nQ1\n?\nA1\n",
    ];

    for source in notes {
        let before = shape(source);
        let update = insert_missing_ids(source, &locks(), &mut HashSet::new());
        assert_ne!(update.source, source, "no id was written in {source:?}");
        assert!(update.duplicates.is_empty(), "duplicate id in {source:?}");
        assert_eq!(
            shape(&update.source),
            before,
            "the structure changed in {source:?}:\n{}",
            update.source
        );

        let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
        assert_eq!(again.source, update.source, "a second pass in {source:?}");
        assert!(again.duplicates.is_empty(), "duplicate id in {source:?}");
    }

    // A note whose cards all carry an id is left alone, including one id on its own line.
    let complete = "#flashcards\n\nQ :: A ^c-1a2b\n\nR :: B\n^c-3c4d\n";
    let update = insert_missing_ids(complete, &locks(), &mut HashSet::new());
    assert_eq!(update.source, complete);
    assert_eq!(shape(&update.source), shape(complete));
}

#[test]
fn a_heading_card_keeps_the_id_line_right_after_its_heading() {
    let source = "#flashcards/headings\n\nQ\n?\nA\n# Heading\n^c-1234\nHeading answer\n";
    let cards = extract(source, &locks());

    let heading = cards
        .iter()
        .find(|card| card.kind == core_study::CardKind::Heading)
        .expect("the heading card");
    assert_eq!(heading.front, "Heading");
    assert_eq!(heading.back, "Heading answer");
    assert_eq!(heading.id.as_deref(), Some("c-1234"));

    let multiline = cards
        .iter()
        .find(|card| card.kind == core_study::CardKind::Multiline)
        .expect("the multiline card");
    assert_eq!(multiline.front, "Q");
    assert_eq!(multiline.back, "A");
    assert_eq!(multiline.id, None, "the id belongs to the heading card");
}

#[test]
fn an_id_line_does_not_turn_indented_code_into_a_paragraph() {
    let source = "#flashcards/headings\n\n# Heading\n    Q :: A\n";
    let before = shape(source);
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert_eq!(lines[2], "# Heading");
    own(lines[3]);
    assert_eq!(lines[4], "", "the code block needs the blank line");
    assert_eq!(lines[5], "    Q :: A");
    assert_eq!(shape(&update.source), before);
    let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
    assert_eq!(again.source, update.source);
}

/// The math inlines of a note's paragraphs, in document order.
fn math_texts(source: &str) -> Vec<String> {
    use core_markdown::{BlockKind, Inline, parse};

    let mut texts = Vec::new();
    for block in &parse(source).blocks {
        let inlines = match &block.kind {
            BlockKind::Paragraph(inlines)
            | BlockKind::Heading(core_markdown::Heading { inlines, .. }) => inlines,
            _ => continue,
        };
        for inline in inlines {
            if let Inline::Math { text, .. } = inline {
                texts.push(text.clone());
            }
        }
    }
    texts
}

#[test]
fn an_id_written_into_the_answer_keeps_display_math_intact() {
    let source = "#flashcards\n\nQ\n?\n$$\nx = 1\n$$\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    assert_eq!(math_texts(source), ["x = 1"]);
    assert_eq!(math_texts(&update.source), ["x = 1"]);
    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "$$\nx = 1\n$$");
}

#[test]
fn a_list_answer_does_not_take_the_id_line_after_the_next_heading() {
    let source = concat!(
        "#flashcards/headings\n",
        "\n",
        "Q\n",
        "?\n",
        "- one\n",
        "- two\n",
        "# Heading\n",
        "^c-1234\n",
        "Heading answer\n",
    );
    let cards = extract(source, &locks());

    let heading = cards
        .iter()
        .find(|card| card.kind == core_study::CardKind::Heading)
        .expect("the heading card");
    assert_eq!(heading.id.as_deref(), Some("c-1234"));

    let multiline = cards
        .iter()
        .find(|card| card.kind == core_study::CardKind::Multiline)
        .expect("the multiline card");
    assert_eq!(multiline.back, "- one\n- two");
    assert_eq!(
        multiline.id, None,
        "the id line belongs to the heading card"
    );

    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());
    assert!(update.duplicates.is_empty());
    let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
    assert_eq!(again.source, update.source);
}

#[test]
fn two_cards_in_one_paragraph_both_get_an_id() {
    let source = "#flashcards\n\nQ1\n?\nA1\nQ2::A2\n";
    let update = insert_missing_ids(source, &locks(), &mut HashSet::new());

    let lines: Vec<&str> = update.source.lines().collect();
    assert!(lines[4].starts_with("A1 "));
    trailing(lines[4]);
    assert!(lines[5].starts_with("Q2::A2 "));
    trailing(lines[5]);

    let cards = extract(&update.source, &locks());
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.id.is_some()));
    let again = insert_missing_ids(&update.source, &locks(), &mut HashSet::new());
    assert_eq!(again.source, update.source);
}
