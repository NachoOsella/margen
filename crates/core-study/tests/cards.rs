//! Every card format, the tags that enable it, and the places a card must not come from.

use core_study::{Card, CardKind, extract};
use core_vault::VaultPath;

fn note() -> VaultPath {
    VaultPath::new("Notes/Locks.md").expect("the test path is valid")
}

fn cards(source: &str) -> Vec<Card> {
    extract(source, &note())
}

#[test]
fn a_note_without_the_tag_has_no_cards() {
    let source = concat!(
        "# Locks\n",
        "\n",
        "What is a mutex? :: A mutual exclusion lock\n",
        "\n",
        "The TCP handshake has ==3== steps\n",
        "\n",
        "Why is it blue?\n",
        "?\n",
        "Because of scattering.\n",
    );
    assert!(cards(source).is_empty());
}

#[test]
fn the_flashcards_tag_turns_on_the_line_formats() {
    let source = concat!(
        "#flashcards\n",
        "\n",
        "Mutex :: A lock\n",
        "\n",
        "The TCP handshake has ==3== steps\n",
    );
    assert_eq!(cards(source).len(), 2);
}

#[test]
fn a_nested_flashcards_tag_turns_on_cards() {
    let sourced = "#flashcards/biology\n\nOsmosis :: Water crossing a membrane\n";
    assert_eq!(cards(sourced).len(), 1);
}

#[test]
fn reads_a_single_line_card() {
    let source = "#flashcards\n\n# Locks\n\nWhat is a mutex? :: A mutual exclusion lock\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.kind, CardKind::Line);
    assert_eq!(card.front, "What is a mutex?");
    assert_eq!(card.back, "A mutual exclusion lock");
    assert_eq!(card.lines, 4..5);
    assert_eq!(card.cloze, None);
    assert_eq!(card.cloze_hash, None);
    assert!(!card.reversed);
    assert_eq!(card.id, None);
    assert_eq!(card.note, note());
    assert_eq!(card.key(), None);
}

#[test]
fn reads_a_card_that_already_has_an_id() {
    let cards = cards("#flashcards\n\nMutex :: A mutual exclusion lock ^c-3f9a\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].front, "Mutex");
    assert_eq!(cards[0].back, "A mutual exclusion lock");
    assert_eq!(cards[0].key().as_deref(), Some("Notes/Locks.md#^c-3f9a"));
}

#[test]
fn reads_an_id_that_sits_on_its_own_line() {
    let cards = cards("#flashcards\n\nMutex :: A mutual exclusion lock\n^c-3f9a\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    assert_eq!(cards[0].back, "A mutual exclusion lock");
    assert_eq!(cards[0].lines, 2..3);
}

#[test]
fn reversed_line_produces_both_directions() {
    let cards = cards("#flashcards\n\nMutex ::: A mutual exclusion lock ^c-3f9a\n");

    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.kind == CardKind::Reversed));
    assert_eq!(cards[0].front, "Mutex");
    assert_eq!(cards[0].back, "A mutual exclusion lock");
    assert!(!cards[0].reversed);
    assert_eq!(cards[1].front, "A mutual exclusion lock");
    assert_eq!(cards[1].back, "Mutex");
    assert!(cards[1].reversed);
    assert_eq!(cards[0].key().as_deref(), Some("Notes/Locks.md#^c-3f9a"));
    assert_eq!(
        cards[1].key().as_deref(),
        Some("Notes/Locks.md#^c-3f9a#rev")
    );
    assert_eq!(cards[0].lines, 2..3);
}

#[test]
fn reads_a_multiline_card_up_to_the_next_blank_line() {
    let source = concat!(
        "#flashcards\n",
        "\n",
        "Why is the sky blue?\n",
        "Think about wavelengths.\n",
        "?\n",
        "Because short wavelengths scatter\n",
        "more than long ones.\n",
        "\n",
        "Not part of the answer.\n",
    );
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.kind, CardKind::Multiline);
    assert_eq!(card.front, "Why is the sky blue?\nThink about wavelengths.");
    assert_eq!(
        card.back,
        "Because short wavelengths scatter\nmore than long ones."
    );
    assert_eq!(card.lines, 2..7);
}

#[test]
fn a_multiline_card_needs_a_question_and_an_answer() {
    assert!(cards("#flashcards\n\n?\nAn answer\n").is_empty());
    assert!(cards("#flashcards\n\nA question\n?\n").is_empty());
    assert!(cards("#flashcards\n\nA question\n?\n\nAn answer\n").is_empty());
}

#[test]
fn a_multiline_card_keeps_the_indentation_of_its_answer() {
    let cards = cards("#flashcards\n\nA list?\n?\n- first\n  - nested\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "- first\n  - nested");
}

#[test]
fn a_fenced_answer_keeps_its_blank_lines() {
    let source = concat!(
        "#flashcards\n",
        "\n",
        "What does this print?\n",
        "?\n",
        "```rust\n",
        "fn main() {\n",
        "\n",
        "    println!(\"a\");\n",
        "}\n",
        "```\n",
    );
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(
        cards[0].back,
        "```rust\nfn main() {\n\n    println!(\"a\");\n}\n```"
    );
    assert_eq!(cards[0].lines, 2..10);
}

#[test]
fn a_multiline_question_stops_at_a_heading() {
    let source = "#flashcards\n\n## Locks\nIs a mutex a lock?\n?\nIt is.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Is a mutex a lock?");
    assert_eq!(cards[0].back, "It is.");
    assert_eq!(cards[0].lines, 3..6);
}

#[test]
fn a_double_question_mark_is_not_a_marker() {
    assert!(cards("#flashcards\n\nQuestion\n??\nAnswer\n").is_empty());
}

#[test]
fn a_question_mark_inside_a_fence_is_not_a_marker() {
    let source = "#flashcards\n\nQuestion\n?\n```rust\n?\n```\nNothing.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "```rust\n?\n```\nNothing.");
}

#[test]
fn cloze_line_produces_one_card_per_blank() {
    let cards = cards("#flashcards\n\nThe ==TCP== handshake has ==three== steps\n");

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].kind, CardKind::Cloze);
    assert_eq!(cards[0].cloze, Some(0));
    assert_eq!(cards[0].front, "The [...] handshake has three steps");
    assert_eq!(cards[0].back, "The TCP handshake has three steps");
    assert_eq!(cards[1].cloze, Some(1));
    assert_eq!(cards[1].front, "The TCP handshake has [...] steps");
    assert_eq!(cards[1].back, cards[0].back);
    assert_eq!(cards[0].lines, 2..3);
}

#[test]
fn clozes_on_one_line_keep_separate_keys() {
    let cards = cards("#flashcards\n\n==One== and ==two== ^c-3f9a\n");

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].id.as_deref(), Some("c-3f9a"));
    let first = cards[0].key().expect("the card has an id");
    let second = cards[1].key().expect("the card has an id");
    assert!(first.starts_with("Notes/Locks.md#^c-3f9a#"));
    assert!(second.starts_with("Notes/Locks.md#^c-3f9a#"));
    assert_ne!(first, second);
}

#[test]
fn inserting_a_blank_keeps_the_other_keys() {
    let before = cards("#flashcards\n\nThe ==TCP== handshake ^c-3f9a\n");
    let after = cards("#flashcards\n\nThe ==TCP== and ==UDP== handshake ^c-3f9a\n");

    assert_eq!(before.len(), 1);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].back, "The TCP and UDP handshake");
    assert_eq!(before[0].key(), after[0].key());
    assert_ne!(after[0].key(), after[1].key());
}

#[test]
fn editing_a_blank_gives_it_a_new_key() {
    let before = cards("#flashcards\n\nThe ==TCP== handshake ^c-3f9a\n");
    let after = cards("#flashcards\n\nThe ==UDP== handshake ^c-3f9a\n");

    assert_ne!(before[0].key(), after[0].key());
    assert_eq!(before[0].id, after[0].id);
}

#[test]
fn repeated_blanks_on_a_line_do_not_share_a_key() {
    let cards = cards("#flashcards\n\n==TCP== and ==TCP== ^c-3f9a\n");

    assert_eq!(cards.len(), 2);
    assert_ne!(cards[0].key(), cards[1].key());
}

#[test]
fn unfinished_and_empty_blanks_are_not_cards() {
    assert!(cards("#flashcards\n\nA ==blank line\n\nA ==== pair\n").is_empty());
}

#[test]
fn heading_cards_need_the_headings_tag() {
    let source = "#flashcards\n\n# What is osmosis?\nWater crossing a membrane.\n";
    assert!(cards(source).is_empty());

    let source = "#flashcards/headings\n\n# What is osmosis?\nWater crossing a membrane.\n";
    let cards = cards(source);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].kind, CardKind::Heading);
    assert_eq!(cards[0].front, "What is osmosis?");
    assert_eq!(cards[0].back, "Water crossing a membrane.");
    assert_eq!(cards[0].lines, 2..4);
}

#[test]
fn heading_cards_add_to_explicit_cards() {
    let source = "#flashcards/headings\n\n## Locks\nMutex :: A lock\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].kind, CardKind::Heading);
    assert_eq!(cards[0].front, "Locks");
    assert_eq!(cards[0].back, "Mutex :: A lock");
    assert_eq!(cards[1].kind, CardKind::Line);
    assert_eq!(cards[1].front, "Mutex");
    assert_eq!(cards[1].back, "A lock");
}

#[test]
fn the_flashcards_tag_is_not_an_answer() {
    let source = "#flashcards/headings\n\n# Biology\n#flashcards\n\n## What is osmosis?\nWater crossing a membrane.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "What is osmosis?");
    assert_eq!(cards[0].back, "Water crossing a membrane.");
}

#[test]
fn a_heading_without_a_section_is_not_a_card() {
    let cards = cards("#flashcards/headings\n\n# Empty\n\n# Filled\nAnswer\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Filled");
}

#[test]
fn a_setext_heading_above_the_marker_is_not_the_question() {
    let source = "#flashcards\n\nLocks\n=====\n\nIs a mutex a lock?\n?\nIt is.\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Is a mutex a lock?");
    assert_eq!(cards[0].back, "It is.");
    assert_eq!(cards[0].lines, 5..8);
}

#[test]
fn a_setext_underline_is_not_answer_text() {
    let source = "#flashcards\n\nQuestion\n?\n- More\n  ====\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Question");
    assert_eq!(cards[0].back, "- More");
}

#[test]
fn code_formulas_tables_and_frontmatter_do_not_produce_cards() {
    let source = concat!(
        "---\n",
        "title: A :: B\n",
        "---\n",
        "\n",
        "#flashcards\n",
        "\n",
        "```\n",
        "Fenced :: line\n",
        "```\n",
        "\n",
        "    Indented :: line\n",
        "\n",
        "$$\n",
        "a :: b\n",
        "$$\n",
        "\n",
        "| Table :: cell |\n",
        "| --- |\n",
        "\n",
        "`Inline :: code`\n",
        "\n",
        "Real :: card\n",
    );
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "Real");
    assert_eq!(cards[0].back, "card");
}

#[test]
fn a_code_span_does_not_split_the_front() {
    let cards = cards("#flashcards\n\nWhat does `std::mem::swap` do? :: It swaps two values\n");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].front, "What does `std::mem::swap` do?");
    assert_eq!(cards[0].back, "It swaps two values");
}

#[test]
fn a_card_inside_a_multiline_code_span_is_skipped() {
    // The card's line is inside a code span that wraps lines. Reading it would risk writing an id
    // into the code, so the whole card is dropped instead.
    assert!(cards("#flashcards\n\n`a\n:: b` is code :: real\n").is_empty());
}

#[test]
fn a_cloze_inside_inline_code_is_not_a_blank() {
    assert!(cards("#flashcards\n\nRun `a == b == c` to compare\n").is_empty());
}

#[test]
fn a_code_span_holding_a_lone_question_mark_is_not_a_marker() {
    assert!(cards("#flashcards\n\n`\n?\n`\n").is_empty());
}

#[test]
fn an_empty_half_is_not_a_card() {
    assert!(cards("#flashcards\n\n:: answer\n").is_empty());
    assert!(cards("#flashcards\n\nquestion ::\n").is_empty());
    assert!(cards("#flashcards\n\n::: answer\n").is_empty());
}

#[test]
fn cards_inside_quotes_and_lists_are_read() {
    let source = "#flashcards\n\n> Mutex :: A lock\n\n- Thread :: A unit of work\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].front, "> Mutex");
    assert_eq!(cards[0].back, "A lock");
    assert_eq!(cards[1].front, "- Thread");
    assert_eq!(cards[1].back, "A unit of work");
}

#[test]
fn a_heading_line_is_not_a_line_card() {
    assert!(cards("#flashcards\n\n## Mutex :: A lock\n").is_empty());
}

#[test]
fn the_note_path_travels_with_every_card() {
    let note = VaultPath::new("Study/Networks/TCP.md").expect("the test path is valid");
    let cards = extract(
        "#flashcards\n\nThree-way handshake :: SYN, SYN-ACK, ACK\n",
        &note,
    );

    assert_eq!(cards[0].note, note);
    assert_eq!(cards[0].note.as_str(), "Study/Networks/TCP.md");
}

#[test]
fn an_answer_that_contains_a_multiline_code_span_is_read() {
    let source = "#flashcards\n\nQuestion\n?\n`a\nb`\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "`a\nb`");
}

#[test]
fn a_card_that_contains_display_math_is_read() {
    let source = "#flashcards\n\nQ\n?\n$$\nx = 1\n$$\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].back, "$$\nx = 1\n$$");
}

#[test]
fn frontmatter_tags_turn_on_cards() {
    for source in [
        "---\ntags:\n  - flashcards\n---\n\nMutex :: A lock\n",
        "---\ntags: \"#flashcards/biology\"\n---\n\nOsmosis :: Water crossing a membrane\n",
        "---\ntags: flashcards\n---\n\nMutex :: A lock\n",
        "---\ntags: [biology, flashcards]\n---\n\nMutex :: A lock\n",
    ] {
        assert_eq!(cards(source).len(), 1, "{source:?} should hold one card");
    }

    let headings = "---\ntags: [flashcards/headings]\n---\n\n# Locks\nA mutex is a lock.\n";
    let found = cards(headings);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, CardKind::Heading);

    let unrelated = "---\ntags: [biology]\n---\n\nMutex :: A lock\n";
    assert!(cards(unrelated).is_empty());
}

#[test]
fn a_multiline_answer_stops_at_an_explicit_card_in_the_same_paragraph() {
    let source = "#flashcards\n\nQ1\n?\nA1 ^c-1111\nQ2::A2 ^c-2222\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    let multiline = cards
        .iter()
        .find(|card| card.kind == CardKind::Multiline)
        .expect("the multiline card");
    assert_eq!(multiline.front, "Q1");
    assert_eq!(multiline.back, "A1");
    assert_eq!(multiline.id.as_deref(), Some("c-1111"));

    let line = cards
        .iter()
        .find(|card| card.kind == CardKind::Line)
        .expect("the line card");
    assert_eq!(line.front, "Q2");
    assert_eq!(line.back, "A2");
    assert_eq!(line.id.as_deref(), Some("c-2222"));
}

#[test]
fn an_explicit_card_above_the_question_is_kept() {
    let source = "#flashcards\n\nQ2::A2\nQ1\n?\nA1\n";
    let cards = cards(source);

    assert_eq!(cards.len(), 2);
    assert!(cards.iter().any(|card| card.front == "Q2"));
    assert!(
        cards
            .iter()
            .any(|card| card.front == "Q1" && card.back == "A1")
    );
}

#[test]
fn a_closed_atx_heading_keeps_its_prompt() {
    let closed = cards("#flashcards/headings\n\n## Question ##\nAnswer\n");
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].front, "Question");

    let sharp = cards("#flashcards/headings\n\n## C#\nA language.\n");
    assert_eq!(sharp[0].front, "C#");

    // A setext heading has no closing run, so a trailing `#` is text.
    let setext = cards("#flashcards/headings\n\nQuestion #\n==========\nAnswer\n");
    assert_eq!(setext[0].front, "Question #");
}
